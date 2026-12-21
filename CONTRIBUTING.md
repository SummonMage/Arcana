# Contributing to MAGE

Thanks for your interest in improving the Mage Engine (MAGE)! This document
covers the rules every contribution must follow. The license texts live in
[`LICENSES/`](LICENSES/README.md); read that first if you are unsure about a
particular term.

## Before you contribute

1. **Read `LICENSES/README.md`.** It records the license selection for this
   repository and for every dependency whose terms differ.
2. **Check the crate you are changing.** Each crate declares its own SPDX
   license metadata in its `Cargo.toml` (see the *SPDX metadata* section
   below).
3. **Search open issues and the design notes in `docs/`** so your change does
   not duplicate work already in flight.

## Inbound-equals-outbound licensing

MAGE uses **inbound-equals-outbound** licensing: anything you submit is
accepted under the same terms as the rest of the project.

- The default license for contributions is **Apache-2.0** (see
  `LICENSES/Apache-2.0.txt`).
- MAGE's own **MIT notice is preserved** and is *not* replaced by the
  Apache-2.0 selection. Bevy and several dependencies are dual-licensed
  `MIT OR Apache-2.0`; for those, **Apache-2.0 is the selected term** for
  MAGE's exports. The selection and its rationale are recorded in
  `LICENSES/README.md`.
- If you cannot accept your contribution under Apache-2.0, say so in the pull
  request before opening it; do not assume a different default applies.

## Developer Certificate of Origin (DCO) sign-off

Every commit you contribute must carry a **DCO sign-off** trailer:

```
Signed-off-by: Random J Developer <random@developer.example>
```

The simplest way to add it is:

```bash
git commit -s
```

which appends your `Signed-off-by:` line (taken from your `git config
user.name` / `user.email`) to the commit message. Sign-offs are required on
**every** commit in a pull request, not just the final one — rebase or amend
before requesting review if a commit is missing its trailer.

By signing off you certify the Developer Certificate of Origin: you have the
right to submit the contribution under the project's license, either because
it is based on code you wrote or because it is based on code previously
submitted to MAGE and/or its upstream providers.

## SPDX metadata per crate

Every crate in the workspace must declare its SPDX license in its
`Cargo.toml`:

```toml
[package]
license = "Apache-2.0"
```

- The default for new MAGE crates is `Apache-2.0`.
- Use the SPDX expression form (`"Apache-2.0"`, `"MIT OR Apache-2.0"`,
  `"Apache-2.0 WITH LLVM-exception"`). Do not leave the field empty and do
  not point at a file path unless the license text itself must ship with the
  published crate.
- If a crate is deliberately dual-licensed or carries an exception, record
  the exact SPDX expression and add a one-line note to `LICENSES/README.md`
  explaining the selection.

## Contribution rules

- **Code style:** run `cargo fmt` before committing. Keep `cargo clippy`
  warnings at zero for the crates you touch.
- **Tests:** add or update tests for behaviour you change. New crates ship
  with at least one test covering their public surface.
- **Docs:** every public item gets a doc comment. Record design decisions
  that future readers cannot infer from the code.
- **Licensing of new crates:** a new crate inherits Apache-2.0 unless you
  state otherwise in the pull request. Add the crate to the SPDX review in
  `LICENSES/README.md` if its terms differ from the default.
- **Notices:** if your change pulls in a new dependency, or changes the terms
  of an existing one, update the third-party notices table in
  `crates/export/src/notices.rs` so generated bundles stay accurate.

## Exceptions: templates, documentation and assets

Not everything in the repository is Apache-2.0 code. These categories are
marked explicitly and follow different terms:

- **Documentation** (`docs/`, `README.md`, this file, doc comments) is
  offered under **CC-BY-4.0** unless a file states otherwise. Documentation
  may be shared and adapted with attribution.
- **Templates** (project templates, scaffolded files, example projects under
  `examples/`) are **Apache-2.0** like the code, but a template that embeds
  a third-party asset inherits that asset's terms — check the asset's rights
  record before reusing a template downstream.
- **Assets** (models, textures, audio, fonts) are governed by their per-asset
  rights record in the storage layer, not by the crate license. An asset may
  ship inside a game while its **editable source** is redistribution-
  restricted, or vice versa (see `RightsScope` in `crates/storage`). Mark
  exceptions — vendor terms, CC licenses, OFL fonts — in the asset's `rights`
  string and, where the scope differs from the shipped bytes, in its
  `source_scope`.
- **Generated output** (export bundles, `THIRD-PARTY-NOTICES`) is a derived
  artifact; its terms follow the inputs it packages, and it always carries
  the notices below.

## Notice-retention expectations for new crates

When you add a crate or a new dependency, keep the notice chain intact:

1. **MAGE's MIT notice is retained.** Do not remove or overwrite it; the
   Apache-2.0 selection sits alongside it.
2. **Per-crate SPDX metadata** must be present and correct (above).
3. **Third-party notices** for every export bundle are generated from
   `crates/export/src/notices.rs`. That file lists each dependency, its
   license, the selected term for dual-licensed crates, and a review section
   for dependencies with unknown or conflicting terms. Update it whenever the
   dependency set or a license changes.
4. **Applicable license texts** ship with the bundle: the full MIT text is
   embedded, and Apache-2.0 is referenced from `LICENSES/Apache-2.0.txt`.
5. **Attribution and modification notices** must name the original author,
   the modification made, and the date where the change is substantive.
6. **NOTICE content** (attribution + copyright) is included in the generated
   `THIRD-PARTY-NOTICES` file. If you add a NOTICE-style file to a crate,
   keep it consistent with that generated output.

If any of the above cannot be satisfied for a particular contribution, note
the exception in the pull request and in `LICENSES/README.md` so the next
reviewer does not have to reconstruct it.

## Quick checklist for a new contribution

- [ ] `git commit -s` on every commit (DCO sign-off present).
- [ ] Contribution accepted under Apache-2.0 (inbound = outbound), or an
      exception stated up front.
- [ ] `license = "Apache-2.0"` (or the correct SPDX expression) in the
      crate's `Cargo.toml`.
- [ ] `cargo fmt` clean; `cargo clippy` warnings addressed.
- [ ] Tests added/updated and green.
- [ ] New dependencies reflected in `crates/export/src/notices.rs`.
- [ ] MAGE MIT notice and NOTICE content retained in any export.
