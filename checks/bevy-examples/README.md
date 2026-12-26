# Bevy examples: Studio chat queue

`queue.jsonl` is a manual test plan, **not a test report**. All 460 cases are unverified:
373 visual and 87 runtime. The verifier checks inventory and queue consistency only. It does
not run Bevy, submit Studio prompts, validate the hand-written criteria against the source,
or establish that Arcana supports the behavior.

## Verify or refresh

From the Arcana repository root, with Python 3, Cargo and a local Bevy checkout:

```sh
python3 -B checks/bevy-examples/test_check.py -v
python3 -B checks/bevy-examples/check.py --bevy "$HOME/workspace/bevy"
```

The first command tests drift handling with synthetic metadata. The second runs
`cargo metadata --format-version=1 --no-deps --offline --locked` in the checkout and
compares the generated records by ID with the queue. Use `--queue PATH` to check a
different JSONL file. Missing, unexpected or duplicate IDs, missing sources and stale
fields (including a changed status) are errors.

The snapshot uses Bevy `e715d2d183c4a01b0d105338288f6facd53ae6e8`. Cargo lists 449 root
examples and 13 targets in workspace packages under `examples/`. Two libraries
(`auto_register_static` and `no_std_library`) also appear as root examples, so the 462
records represent 460 distinct source paths. Shared rows retain root metadata and the
nested `package_manifest`. Nested examples and secondary binaries use qualified IDs.
Helpers and modules without a Cargo example, binary or library target aren't separate cases.

To update the snapshot, first check against the new checkout. Review new or changed sources
and update `cases.txt`, one line per ID: `ID visual|runtime[,capability...] Criterion.`
The criterion becomes both `expected` and the final instruction in `prompt`. Capability
tags become `requires`; `required_features` comes from Cargo. Changes to Rust code alone
do not change Cargo metadata, so review behavior even when the inventory matches. Then run:

```sh
python3 -B checks/bevy-examples/check.py --bevy "$HOME/workspace/bevy" --generate
```

This replaces and rechecks `queue.jsonl`. Review the diff and update the snapshot details
above. Don't store execution results in the generated file.

## Run a case in Studio

1. Pick a row by `id`. Read `reference` relative to the Bevy checkout, check the input
   controls and prerequisites, and note the Arcana and Bevy revisions. Treat `requires`
   as setup hints, not a guarantee that the environment is suitable.
2. Start a fresh Arcana Studio project and paste only the row's `prompt` into chat. Record
   any follow-up prompts, manual edits or setup steps. Run the resulting scene or test.
3. Exercise the actions in `expected`. For `visual`, capture screenshots or a recording
   showing the relevant states. For `runtime`, capture the actual output, logs, exit
   status or device observations. A chat response or successful build alone is not proof.
4. Record the observation separately, for example in a per-run log outside this directory.
   Mark `pass` only when the observed behavior meets the criterion, `fail` for a demonstrated
   mismatch, or `blocked` when a prerequisite prevents evaluation. Include the reason.

```text
Case ID / date:
Arcana revision / Bevy revision:
Platform, devices, assets and setup:
Studio transcript or prompt, follow-ups and manual edits:
Steps and inputs:
Expected:
Observed:
Evidence paths (recording, screenshots, logs):
Result (pass / fail / blocked) and reason:
```
