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
