# Licenses

This directory holds the full license texts referenced by the workspace. It
does **not** hold the project license file itself; the project license lives in
[`LICENSE`](../LICENSE) at the repository root.

## Project license

Arcana is licensed under the **Apache License, Version 2.0** (SPDX:
`Apache-2.0`). The full text is [`Apache-2.0.txt`](./Apache-2.0.txt), and the
canonical copy that governs the whole repository is [`LICENSE`](../LICENSE).

## BlenderRAG dataset

The local [BlenderRAG snapshot](../third_party/BlenderRAG/UPSTREAM.md) is
third-party material, not covered by Arcana's Apache-2.0 license. The pinned
upstream revision contains no license grant. Keep the snapshot out of release
artifacts and public redistribution unless those rights are established.

## Per-crate SPDX metadata

Every Rust crate in this workspace declares a Cargo `license` field, and that
field is **`Apache-2.0`** for all first-party crates. This is checked by the
release gate (`cargo xtask release`), so a crate that drifts from the project
license fails the release requirements.

A crate that needs to depend on a differently licensed *external* dependency
does not change its own license; the dependency's license is recorded in the
per-export third-party notices (see `crates/export`), not in the crate metadata.

## The MAGE MIT notice (retained)

Arcana embeds a derived build of **MAGE**, whose upstream source is MIT
licensed. The **MAGE MIT notice is retained** in the distributed artifact: the
`LICENSE`/notices bundle keeps the upstream MIT attribution alongside the
project's Apache-2.0 license. The retained notice is the standard MIT text
([`MIT.txt`](./MIT.txt)) applied to the MAGE-derived portions.

## Bevy `MIT OR Apache-2.0` — selection terms

Bevy (and several of its transitive dependencies, e.g. `wgpu`, `winit`,
`glam`, ...) publish a dual license:

```
MIT OR Apache-2.0
```

This is an *option* the downstream user must resolve. **Arcana selects
Apache-2.0** as the single license under which it treats those dependencies.
Concretely:

- The workspace's own crates are `Apache-2.0`-only; where a dependency is dual
  licensed, Arcana relies on the **Apache-2.0** branch.
- This keeps one license story across the project and the third-party notices
  generated per export (`THIRD-PARTY-NOTICES` lists Bevy as
  `MIT OR Apache-2.0`, **Apache-2.0 selected**).
- Choosing Apache-2.0 over MIT is a deliberate compatibility decision: it pairs
  with the project's own Apache-2.0 license and gives the explicit patent grant
  that the MIT branch does not provide.

Both texts are vendored here (`Apache-2.0.txt`, `MIT.txt`) so the selection is
auditable without a network fetch.

## Adding a new crate

A new crate should:

1. declare `license = "Apache-2.0"` in its `Cargo.toml` (matching the project),
2. carry a short license header only if the crate already uses one — do not
   add a header just to satisfy this policy, and
3. rely on the root `LICENSE` and this directory; per-crate `LICENSE` files are
   not required.

The contribution rules and DCO sign-off requirement live in
[`CONTRIBUTING.md`](../CONTRIBUTING.md).