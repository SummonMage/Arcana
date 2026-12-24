# Arcana CodeBench

`arcana-codebench` is an Apache-2.0 Rust CLI built from the public
[3DCodeBench dataset card][dataset]. It does not use or execute upstream implementation
code, Python, Blender, model services, or a renderer.

Build with `cargo build --locked -p arcana-codebench`. The examples below use the binary at
`target/debug/arcana-codebench`. Every download command takes `hf` for the pinned public
Hugging Face revision `b9ebb354234efcec00573e31917a07fe11603742`, or a local directory containing
the same dataset layout. Local inputs are marked unverified, not attributed to that revision.

## Import examples into Studio

```sh
out=$(mktemp -d)
target/debug/arcana-codebench import hf "$out" \
  ArmChair_000 CoffeeTable_000 Cabinet_000 PlantPot_000
export ARCANA_3DCODEDATA_DIR="$out"
```

For each explicit instance ID this places upstream `captions/caption_object.txt` and
`renders/Image_005.webp` at `<out>/<id>/caption.txt` and `<out>/<id>/preview.webp` without
changing any bytes. Each entry has a `provenance.json` with upstream paths and SHA-256 digests
and a `NOTICE.txt` recording the dataset terms. No scripts are imported. Existing ID
directories are not replaced in ordinary use; each entry is staged before publishing, so a
failed later ID does not undo successfully imported earlier IDs.

## Prepare and score the separate benchmark split

```text
arcana-codebench tasks <hf|dataset-root> <new-output> <text|image|all> <Category_seed0>...
arcana-codebench references <hf|dataset-root> <new-output> <Category_seed0>...
arcana-codebench score <tasks.json> <candidate-dir> [reference-dir]
```

- `tasks` writes a `tasks.json` and one directory per requested benchmark ID. `text` retrieves
  the descriptive and instructional benchmark prompts, `image` retrieves the four shared
  benchmark input PNGs (views 005, 015, 025, 035), and `all` does both.
- Supply your own candidates and, optionally, references as `<Category_seed0>.glb`. The
  separate `references` command offers a convenience proxy: the corresponding
  `3DCodeData/<Category>_000/<Category>_000_geo.glb` from the larger corpus. This is not an
  official export of the benchmark's Blender reference. It is not guaranteed to be geometrically
  equivalent or available for every task. Keep the references separate from generator inputs.
- `score` emits a JSON report on stdout. Each row records a valid, missing, or invalid
  candidate (and reference if supplied); aggregate counts are included. Missing or invalid
  assets are reported as data rather than an invocation failure. For automation, check
  `valid_candidates == tasks` or use the per-row statuses.

### What the metrics mean

Metrics describe static triangle geometry in the default scene (or first scene if none is
designated), after applying node transforms. The report includes mesh instances, primitive
and stored vertex counts, triangles (including exact zero-area degenerates), world-space
surface area, and an axis-aligned bounding box of nondegenerate triangles. Storage counts
are not counts of unique positions. Line and point primitives are counted but not measured.
When both assets are valid, the report compares bounding-box volume IoU, center distance
normalized by the reference bounding-box diagonal, the diagonal ratio, and the surface
area ratio. Planar boxes can make volume IoU undefined, in which case it is `null`.

These are **not paper-equivalent scores**. There is no mesh alignment, rendering,
Chamfer/Uni3D/FID, perceptual metric, shader/material analysis, or pose/animation evaluation.
Assets are compared in the supplied world coordinates, so use the same axes, scale, and
origin. The scorer requires one embedded GLB buffer and supports static triangle lists,
strips and fans; it rejects required extensions, sparse measured accessors, skinning and
morph targets. It never resolves external asset URIs.

Retrieval is capped at 16 explicit IDs, with per-file limits of 128 KiB for text, 8 MiB
for each image, and 32 MiB for a proxy GLB. HTTPS requests are capped at 45 seconds and five
redirects each. Scoring caps each GLB at 128 MiB and each traversed scene at 100,000
nodes, 2 million stored triangle vertices, and 6 million triangle indices.

## Smoke test against Hugging Face

Run after building. This self-comparison checks retrieval and numerics, not the quality of
a generated asset.

```sh
out=$(mktemp -d)
cli=target/debug/arcana-codebench
"$cli" import hf "$out/studio" PlantPot_000
"$cli" tasks hf "$out/tasks" all PlantPot_seed0
"$cli" references hf "$out/references" PlantPot_seed0
mkdir "$out/candidates"
cp "$out/references/PlantPot_seed0.glb" "$out/candidates/"
"$cli" score "$out/tasks/tasks.json" "$out/candidates" "$out/references"
```

The report should show one valid candidate and one compared pair, with 89,600 triangles,
AABB IoU `1.0`, zero normalized center distance, and both ratios `1.0` for the pinned asset.
`cargo test --locked -p arcana-codebench` runs the offline CLI tests with synthetic fixtures.

[dataset]: https://huggingface.co/datasets/YipengGao/3DCodeBench/blob/b9ebb354234efcec00573e31917a07fe11603742/README.md
