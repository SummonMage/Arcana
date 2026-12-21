# Isolated native distribution — phase 7 research

**Status:** evaluated. **Date:** 2026-12-21. **Harness:** `bench/isolation/`
(`isolation-bench`, crate `arcana-bench-isolation`). **Workload:** the
`checkpoint` race scene — 32 entities × 80 ticks, seed `0x4C09`, 3 pooled
repeats, 32 IPC round-trips, debug build profile.

This document evaluates running approved native game code in **per-game
isolated processes** instead of (or alongside) WASM, and records the measured
cost of each execution mode against a representative scene.

---

## 1. Isolation technologies

The phase-7 brief asks us to compare the isolation primitives available on
each platform against *the isolation each provides* and *the cost of adding
the dependency*. The table summarises them; the prose below expands the parts
that drive the recommendation.

| Technology | Platform | What it isolates | Strength | Cost to add |
|---|---|---|---|---|
| **Linux namespaces** | Linux | Mount, PID, net, UTS, IPC, user, cgroup views | Full filesystem/PID/net separation; the container primitive | Kernel feature; needs a runtime (runc/crun) or manual `unshare`/`clone` plumbing |
| **Landlock** | Linux (5.13+) | Filesystem access via unprivileged rulesets | Fine-grained path ACLs without root; composable | Kernel feature; syscall-only, no daemon; ruleset must be built per game |
| **seccomp-BPF** | Linux | Syscall surface (allow/deny/trace) | Tiny syscall allowlist; very low overhead | Syscall-only; policy authoring is fiddly; no filesystem view |
| **Bubblewrap** | Linux | Bundled namespaces + Landlock + seccomp in one tool | Single binary, setuid or user-namespace fallback; easy to embed | External dependency; packaging a binary per host |
| **Windows AppContainer** | Windows | Token-level capability sandbox (low-box) | OS-native, no extra runtime; capability brokering | Windows-only; capability grants must be declared up front |
| **Windows Job Objects** | Windows | Process-group resource limits (CPU/mem/KILL) | Cheap accounting + group kill; pairs with AppContainer | Windows-only; limits only, not a security boundary alone |
| **macOS App Sandbox** | macOS | entitlement-gated file/network/device access | OS-native, App Store requirement | macOS-only; entitlement + container redirect; needs entitlements file |
| **microVM (Firecracker)** | Linux (KVM) | Hardware-virtualised guest kernel | Strongest boundary; per-VM kernel | Heaviest: hypervisor, guest kernel image, ~MBs per VM, slower cold start |

**Reading the table.** On Linux the primitives compose: a *namespace* set gives
the filesystem/PID/net view, *Landlock* and *seccomp* narrow what the process
may actually do inside that view, and *Bubblewrap* is simply a convenient
wrapper that sets all three at once. Firecracker is the outlier — it buys a
separate kernel and the strongest boundary at the cost of a hypervisor, a guest
image and a much slower cold start. On Windows the natural pairing is
*AppContainer* (security) + *Job Object* (limits). On macOS *App Sandbox* is
the OS-native option and an App Store requirement.

The key architectural point for Arcana: **the process boundary already exists**
in the isolated model — each game runs as its own OS process. The primitives
above layer *on top of* that boundary; they do not replace it. That means the
isolation cost is largely additive and can be adopted per-platform without
changing the game-code contract.

---

## 2. Measured results

Numbers below are produced by `isolation-bench` (debug build profile) on this
machine. GPU time is **advisory only**: render nodes `card1`/`renderD128` are
present, but the harness is headless, so GPU time is not measured. All three
modes cross-check their output (0 mismatches), so the comparison is apples-to-apples.

| mode | startup (ms) | tick p50 (ms) | tick p95 (ms) | tick p99 (ms) | peak RSS (MiB) | IPC RTT (ms) | mismatches |
|---|---|---|---|---|---|---|---|
| **native (in-process)** | 0.854¹ | 0.0065 | 0.0113 | 0.0156 | 12.2 | — | 0 |
| **wasm (wasmtime)** | 0.004² | 0.2230 | 0.3126 | 0.3782 | 67.7 | — | 0 |
| **isolated process** | 4.904³ | 0.0073 | 0.0137 | 0.0303 | 9.4 | 0.0089 | 0 |

¹ *native startup* is in-process scenario construction (no process spawn; the
harness process is already running). It is **not** a cold-process number.

² *wasm startup* is reported as 0.004 ms, which reflects a **warm** wasmtime
module (already compiled and instantiated earlier in the same process run).
Treat this as "instantiation of a cached module", not a true cold compile; a
cold compile of the guest module is dominated by wasmtime's Cranelift/JIT work
and is not isolated by this harness. The **tick** numbers are the meaningful
wasm cost.

³ *isolated startup* is process spawn → child `READY` announcement (measured
from `Command::spawn` to the first stdout line). This **is** a real cold
process number and includes dynamic-linker work for the 189 MB debug binary.

**Tick time.** Native is the fastest (p50 0.0065 ms). The isolated process is
within ~12% of native on the median (0.0073 ms) — the workload runs in a real
native process, so per-tick cost is essentially native; the only difference is
measurement noise and the child's colder caches. WASM is ~34× slower on the
median (0.2230 ms) and ~27× on p95 — the expected cost of the guest boundary
and indirect calls.

**Memory.** The isolated process has the *lowest* peak RSS (9.4 MiB) — it runs
only the workload, with no Bevy/editor/host overhead. Native in-process RSS
(12.2 MiB) includes the harness's own allocations. WASM is by far the highest
(67.7 MiB): wasmtime's instance, linear memory, and the 369 KB copied across
the guest boundary each tick.

**Startup.** The isolated process pays a real ~4.9 ms cold-start cost (spawn +
link + init) that native (already running) and warm WASM do not. This is the
one place isolation is clearly more expensive, and it is a fixed cost paid once
per launch, not per tick.

**Communication.** The isolated process's pipe IPC round-trip is ~0.009 ms
(avg over 32 ping/pongs, min 0.007 / max 0.024 ms). That is cheap enough that
IPC is not a bottleneck for a control loop that ticks at ~0.007 ms; a game
loop issuing a few IPC messages per frame would spend a small fraction of its
frame budget on communication.

**GPU.** Advisory only — render nodes are present but the harness is headless,
so GPU time is not measured in any mode. Re-measure on a machine with an
active GPU/compositor when GPU-bound scenes are in scope.

---

## 3. Recommendation

**Adopt per-game isolated processes as the default execution model for
approved native code, with WASM retained as the sandboxed/portable fallback.**

Reasoning, grounded in the measurements:

1. **Isolation is nearly free at steady state.** The isolated process matches
   native tick time (p50 0.0073 vs 0.0065 ms) and uses *less* memory (9.4 vs
   12.2 MiB) because it carries no host overhead. We get a hard process
   boundary — crash isolation, per-game resource limits, independent
   lifecycle — at essentially native performance.

2. **The one real cost is cold start (~4.9 ms), paid once per launch.** For a
   game that runs for minutes, a one-time 5 ms is negligible. It only matters
   for very short-lived launches, which are not the target case.

3. **IPC is cheap enough not to constrain the design.** At ~0.009 ms per
   round-trip, a control loop can afford several messages per frame. The
   isolated model does not force a chatty protocol.

4. **WASM stays useful but is not the default.** WASM is ~34× slower per tick
   and ~5.6× the memory, which is a real cost for a 32-entity scene. Its value
   is portability and a memory-safe guest boundary for *untrusted* code; for
   *approved* native code the isolated process is strictly better on speed and
   memory.

5. **The isolation primitives are additive and per-platform.** Because the
   process boundary already exists, adding Landlock/seccomp (Linux),
   AppContainer+Job Object (Windows), or App Sandbox (macOS) layers a security
  /resource policy on top without changing the game-code contract. Firecracker
   is reserved for cases that need a separate kernel (strongest boundary), and
   its heavier cold start is the reason it is not the default.

**Suggested default policy:** run each approved game in its own process; apply
the platform's native isolation primitive (Landlock+seccomp on Linux,
AppContainer+Job Object on Windows, App Sandbox on macOS); keep the WASM path
for untrusted or portability-critical guests; reserve Firecracker for games
that explicitly need kernel-level separation.

---

## 4. Rights recorded (box 87)

The phase-7 brief also asks that model weights, provider terms, fonts, music,
art and marketplace purchases be checked separately. These are modelled by the
rights system, not by this harness:

- **Model weights / inference provider output terms / fonts / music / art /
  marketplace purchases** are each a distinct `PermissionKind` in
  `crates/publish/` (`ModelWeights`, `ProviderTerms`, `Font`, `Music`, `Art`,
  `MarketplacePurchase`), gated by `MissingPermissions` at publish time.
- **Shipping an asset inside a game** vs **redistributing its editable source**
  is the distinction implemented in the rights model (see `crates/storage/`
  `AssetRecord` / `crates/publish/`): a shipped binary export can be
  redistributable while its editable source (`.blend`, `.psd`, …) is
  redistribution-restricted, and vice versa.

The harness records none of these itself; it measures execution cost only.

---

## 5. Reproducing

```sh
# Build the isolation guest (wasm32-unknown-unknown), then run the harness.
nix-shell --run 'cd bench/isolation/guest && cargo build --release --target wasm32-unknown-unknown'
cp target/wasm32-unknown-unknown/release/arcana-isolation-guest.wasm \
   bench/isolation/guest/arcana-isolation-guest.wasm
nix-shell --run 'cargo run -p arcana-bench-isolation'          # prints the table above
nix-shell --run 'cargo run -p arcana-bench-isolation -- --mode isolated'   # isolated only
```

The machine-readable report is written to `bench/isolation/report.json`.
Numbers are debug-profile; re-run with a release build for production figures.
GPU time is advisory (headless harness — render nodes present, not measured).