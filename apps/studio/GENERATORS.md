# Local generators in Studio

Studio runs experimental local workers for mesh generation, texturing, media and optional
visual review. **Installing a worker does not install its model weights.** The built-in
[mesh backends](../../docs/README.md#local-mesh-generation) use separate setup paths.

## Install and configure

From the repository root, with Git and Cargo available, install only the workers you need:

```sh
bash apps/studio/install-generators.sh triposr z-image
export ARCANA_TRIPOSR_MODELS="$HOME/models/TripoSR"
export ARCANA_Z_IMAGE_MODELS="$HOME/models/Z-Image"
```

Point these examples at compatible local checkpoint directories, then launch Studio from
the same shell. Check the upstream code and checkpoint licenses separately before downloading,
using or redistributing them. The installer pins source revisions, not weights or usage rights.

- Use executable names from [generators.lock](generators.lock). Omit arguments to install all.
  The script builds release binaries from SummonMage Git repositories. Set
  `ARCANA_PORT_PROFILE=dev` for debug builds or `ARCANA_PORT_SOURCES` to the parent of clean
  local repository checkouts at the locked revisions.
- **Executables:** `ARCANA_GENERATORS` selects a directory exclusively, with no fallback.
  Otherwise Studio checks `${CARGO_HOME:-$HOME/.cargo}/arcana/<revision>/bin/` and then
  the directory beside the Studio executable. It does not search `PATH`.
- **Weights:** `ARCANA_<NAME>_MODELS` takes precedence. Uppercase the executable name and
  replace hyphens with underscores. The default is `<user-cache>/arcana/models/<executable>/`.
  Before that default, `trellis-texture` tries `ARCANA_TRELLIS_MODELS` then the sibling
  `trellis2-gguf-q4/` cache if it contains `tex_flow_512.gguf`. `qwen3-vl` first checks
  `~/models/vision/Qwen3-VL-2B-Instruct/` after its explicit override.

## Generate an asset

Save your project first. Studio writes results to the project's `generated/` directory.

- **Model:** Start with **+ New**, use **Attach reference** once, choose TripoSR, PartCrafter
  or Direct3D-S2 and click **Generate GLB**. TripoSF instead needs an existing mesh
  (**Open GLB** or generate one first); it needs an image only for visual review.
- **Texturing:** Select an existing mesh, attach one reference image, choose a worker and
  click **Texture GLB**. TripoSR · Bake uses the same `triposr` binary and weights as TripoSR.
- **Image**, **Video** or **Audio:** Choose a worker, enter a prompt and click **Generate**
  for PNG, MP4 or WAV respectively.

**Automatic Visual Check & Refinement** uses Qwen3-VL to compare rendered mesh views with
the reference. A rejection can trigger one retry. This is a model judgment, not a quality
guarantee. Leave checks off unless you have installed `qwen3-vl` and its checkpoint.

## Checkpoint and memory limits

QA fixtures can exercise the worker interface and output formats with tiny or synthetic
weights. Passing those tests does not establish that an official checkpoint loads, produces
useful results or fits on an **8 GB GPU**. Studio does not pass the **VRAM budget** control
to these external workers.

**Q4** is not a universal worker setting. The pinned Qwen3-VL reviewer runs on CPU and
expects a dense Hugging Face safetensors directory, not a GGUF or prequantized checkpoint.
It quantizes eligible language layers to Q4K at startup; vision and other tensors remain
full precision. Allow extra system RAM for loading and conversion.

Studio passes `--q4` for TripoSR generation and rebaking. Set `ARCANA_TRIPOSR_Q4=0`
for the F32 comparison path. This is CPU inference: eligible DINO and triplane matrix
projections use Q4_K, not the entire model. Older worker overrides may not accept this flag.

### Production checkpoint checks

The following are local worker results, not synthetic tests or a GPU certification.
The AMD adapter exposed 20 GiB. Host RSS and an 8 GiB systemd memory limit are **not**
VRAM measurements. CPU timings varied with concurrent work.

| Worker | Observed result |
| --- | --- |
| TripoSR | Q4_K projections produced 8,712 triangles. Rebaking preserved triangle count and embedded a 1024² texture. |
| TripoSF | CPU F32 reconstruction produced 4,007,284 triangles. More triangles did not restore missing shapes. |
| PartCrafter | CPU F32, one part, 5 steps, 64 tokens, grid 24: 332 triangles, 5 disconnected components. Weld fix removed 20 boundary edges. Two-part run failed to find a zero surface. |
| TRELLIS texture | Mixed Q4_K/Q6_K flow with higher-precision encoders and decoder produced a textured mesh. Total sampled adapter usage peaked at 3.56 GiB, including the desktop. |
| Qwen3-VL | CPU mixed Q4_K/F32 accepted geometry and texture at 95/100 despite visible distortion and 12 boundary edges in the F32 TripoSR bake. Inspect the measured topology and render, not just the score. |
| Direct3D-S2, Direct3D-V3 texture | CPU timeouts at 360 and 475 seconds respectively. V3 used W8G32 texture weights, not Q4. |
| MOSS-SoundEffect, Dasheng-AudioGen | CPU timeouts at 280 and 260 seconds respectively. No audio output to evaluate. |
| Ideogram, OpenMOSS, Z-Image, Wan, LTX | No production output verified. Do not infer Q4 compatibility from worker installation. |
