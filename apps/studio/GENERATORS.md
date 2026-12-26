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
  Otherwise Studio checks `mixed-q4-v1/bin/` then `bin/` under
  `${CARGO_HOME:-$HOME/.cargo}/arcana/<revision>/`, then the directory beside the Studio
  executable. It does not search `PATH`.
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

### Mixed-Q4 workers

The installer applies the patches in `q4/` to temporary copies of the locked sources. It does
not edit the source checkouts or replace existing dense installations. Reinstall to use a new
patch. For example, `apps/studio/install-generators.sh triposf` builds just TripoSF. Z-Image
also needs Python 3 and `sha256sum` at build time to locate and verify the locked Candle
transformer source. Inference remains local Rust. Studio enables the new kernels by default;
set `ARCANA_GENERATOR_Q4=0` before launch for the original precision, or set it to `1` when
running an overlaid binary directly. The setting does not add Q4 to older binaries.

The overlays cover eligible CPU projections: TripoSF's tiled linear kernel; PartCrafter and
Direct3D-S2 linear layers; Direct3D-V3's streamed projections; Z-Image's transformer;
Ideogram, OpenMOSS, Wan and LTX transformer and text projections; MOSS's audio DiT and
Dasheng's flow model. This is not an all-Q4 checkpoint format. Streaming workers may repack
per call and retain dense tensors. Activations, small or incompatible matrices and other
operators remain at their original precision. V3 requantizes from its W8G32 source.

Look for `Arcana packed ... CPU projection executed` on stderr. This establishes kernel use,
not successful generation, output quality, speed or peak memory. Synthetic projection tests
do not replace a full checkpoint run. In particular the new image, video and sound paths
have not passed production acceptance.

`ARCANA_Q4_PACKED_ONLY=1` disables the decoded GEMM path. Set the same accelerator
variables when installing and launching Studio. Each profile has its own binaries:

| Flags in addition to `ARCANA_GENERATOR_Q4=1` | Profile | Workers |
| --- | --- | --- |
| Neither | `mixed-q4-v1` | Mixed-Q4 CPU workers |
| `ARCANA_Q4_VULKAN=1` | `mixed-q4-vulkan-v1` | S2 projection and attention; PartCrafter, V3 texture and MOSS attention |
| `ARCANA_Q4_ROCM=1` | `mixed-q4-rocm-v1` | S2, PartCrafter, V3 texture, MOSS and Dasheng decoded projections |
| Both | `mixed-q4-rocm-vulkan-v1` | S2, PartCrafter, V3 texture and MOSS; Dasheng uses ROCm only |

ROCm needs access to the render node and `/dev/kfd`, and the HIP runtime (`amdhip64`)
and rocBLAS at link and run time. Vulkan needs a compute adapter, loader and ICD.
Optional Vulkan builds resolve additional dependencies in the temporary copy.
With both flags, S2 uses ROCm for eligible projections and Vulkan for attention.
Its sparse layout retains CPU compression and top-eight selection by summed
probabilities. The selected blocks and local window use separate softmax
denominators on the GPU. Both conditioning branches cache their own keys and
values for each sampling stage. These kernels have Radeon arithmetic tests;
the full sparse schedule below used the older Vulkan-only implementation.
The four combined workers parallelize large contiguous CPU MLP activations
with Rayon. Each uses its original Candle GELU formula, including the exact
erf variant where the checkpoint requires it. Tests compare both formulas
element by element, including a nonzero storage offset and fallback layouts.
Execution is hybrid: tensors return to CPU between operations. The ROCm weight
cache and streaming slot use up to 3,584 MiB per active thread for decoded weights,
not a process-wide VRAM limit. Activations and Vulkan resources are separate.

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
| Ideogram, OpenMOSS, Z-Image, Wan, LTX | No production output verified. Do not infer Q4 compatibility from worker installation. |

### Mixed-Q4 measurements

Local checks used an 8 GiB **host-memory** scope with swap disabled. The hardware
adapter was a Radeon RX 7900 XT (20 GiB, RADV NAVI31), not an 8 GiB adapter.
Host peaks are process RSS from GNU time. GPU peaks are samples of
`drm-resident-vram` from the worker's DRM clients, not whole-card usage or an
allocation ceiling. Sampling can miss transients. Runs overlapped other work;
timings are observations under load, not an isolated speed comparison.

| Worker / configuration | Elapsed (min:sec) | Host peak (KiB) | Sampled GPU peak (KiB) | Result |
| --- | ---: | ---: | ---: | --- |
| Dasheng, CPU | 6:39.90 | 6,993,024 | — | Ten seconds of 16 kHz mono PCM. No successful dense reference under this limit. |
| Dasheng, ROCm | 5:35.98 | 5,818,572 | 3,759,036 | Ten seconds of 16 kHz mono PCM. |
| MOSS, CPU mixed Q4 | 15:02.30 | 8,385,860 | — | Two-second, ten-step preview. |
| MOSS, CPU dense | 11:53.13 | 8,366,376 | — | Same preview prompt, seed and schedule. |
| MOSS, ROCm + Vulkan | 14:05.32 | 8,336,384 | 4,382,624 | Two-second, ten-step preview before prompt projection caching. |
| MOSS, earlier ROCm-only build | 50:00.28 | 8,422,316 | 4,173,328 | Default ten-second, 100-step run timed out without a WAV. |
| MOSS, ROCm + Vulkan, cached prompt | 60:00 | 8,348,288 | 4,403,828 | Completed 89/100 steps under concurrent inference; timeout, no WAV. |
| MOSS, same build, no other production worker | 51:50.97 | 8,416,724 | 4,403,628 | All 100 steps. WAV decoded to 480,000 mono samples at 48 kHz, peak 30,897, no clipping. |
| V3 texture, CPU, minimal mesh | 16:07.32 | 2,370,412 | — | All 12 albedo steps. Embedded 2048² PNG with 1,572 colors, nearly gray and visibly seamed. |
| V3 texture, ROCm, detailed OBJ | 55:01.35 | 6,790,876 | 5,204,688 | Timed out at step 1/12 on 26,476 patches. |
| V3 texture, ROCm + Vulkan, detailed OBJ | 55:00.91 | 7,505,852 | 5,852,040 | Timed out at step 6/12 before batched sparse-window attention. |
| V3 texture, batched sparse windows | 65:15 | 7,509,180 | 6,032,896 | Seed 2026, all 12 steps, detailed OBJ. Embedded 2048² PNG; failed color review. Overlapped other workers and briefly paused for disk cleanup. |
| PartCrafter, ROCm | 55:00.26 | 4,056,384 | 4,002,796 | Reported 32/32 flow steps but timed out before completing a two-part GLB. |
| PartCrafter, ROCm + Vulkan | 60:00 | 2,864,020 | 4,212,648 | Timed out at 48/50 before prompt projection caching. |
| PartCrafter, cached conditioning | 43:34.45 | 3,843,224 | 4,196,508 | Completed 50 steps, 1,024 tokens, resolution 64. Two meshes but only 8 and 32 triangles; failed quality review. |
| PartCrafter, alternating attention | 31:39.46 | 3,860,244 | 4,196,504 | Completed 50 steps but still just one isolated negative sample in part 1. Rejected without writing a GLB. |
| PartCrafter, corrected flow and guidance | 29:35.20 | 4,101,340 | 4,196,684 | Two-part mage GLB, seed 42, 50 steps, 1,024 tokens, resolution 64. Overlapped S2; not an isolated latency benchmark. |
| PartCrafter, Studio default grid | 34:02.62 | 4,038,064 | 4,196,664 | Same inputs, resolution 128. Both parts completed during other worker runs. |
| Direct3D-S2, Vulkan | 58:55.92 | 3,064,220 | 681,480 | Completed dense flow, then exceeded a storage binding at sparse step 1/30. Subsequent builds split large projections by row and attention by head. |
| Direct3D-S2, split Vulkan bindings | 90:00 | 3,579,220 | 668,520 | Dense stage completed, 10,623 active voxels, timed out at sparse step 5/30. |
| Direct3D-S2, ROCm + Vulkan spatial attention | 82:31 | 4,390,936 | 3,877,808 | Seed 42, masked mage, 50 dense and 30 sparse steps, 10,853 occupied voxels. Completed before the later SIMD score-selection changes. |

The detailed V3 bake has 53,436 triangles and 1,122,156 UV-covered texels.
The mapped RGB standard deviations were 13.97, 13.78 and 12.63 on a 0–255
scale. Unlit front and side views show mostly brown fabric, without the
distinct purple cloak, staff and skin tones in the reference. This was a
Z-up input with a gray matte, before the move to 15 steps and guidance
scale 2 for shifted times strictly between 0.1 and 0.9. The new sampling
path needs its own quality assessment. Use a foreground cutout and a mesh
aligned with the view; the worker does not segment arbitrary backgrounds.

The S2 mesh contained 684,626 finite vertices and 1,370,292 triangles with
valid indices. Exact-coordinate welding found 16 islands, with 1,359,244
triangles in the largest and no zero-area faces. Orthographic views show a continuous staff, hood,
layered robe and belt pouches matching the reference silhouette. The face is
still smooth and the clothes have visible surface artifacts. This is one
untextured model, not a dense-model quality comparison. Its run overlapped
PartCrafter and V3, so it does not establish isolated throughput.

The two meshes in the failed 43-minute PartCrafter run came from just one and four negative samples per
274,625-point grid. Their finite vertices and valid indices do not establish a
usable reconstruction. The Q4 decoder now rejects a part when the minority
sign consists only of isolated samples rather than exporting those artifacts.
This run predates the correction to the [released PartCrafter configuration](https://huggingface.co/wgsxm/PartCrafter/blob/69a0ffc1dad5e48e7e5ed91c0609f2b1276eb31f/transformer/config.json):
even blocks 0 through 20 share attention across parts, odd blocks remain local.
CPU and GPU builds test this layout separately from output quality.
The [checkpoint scheduler](https://github.com/wgsxm/PartCrafter/blob/3d773bf02fad51c7ab31a5615573fec93b287b30/src/schedulers/scheduling_rectified_flow.py#L293-L297)
adds `(sigma - sigma_next) * velocity`, unlike a descending Euler step.
Newer builds use this direction, preserve null-then-image part IDs across
the two guidance passes, and pad both sides of the foreground by 10% of its
long dimension before the DINO center crop. With those changes the mage body
and staff were recognizable and positioned separately. Neither mesh had
degenerate faces, but the body had 22 connected islands (10,456 of 11,016
triangles in the largest) and the staff had four (764 of 868). At this grid
resolution the staff has breaks, fragments float near the arm and robe, and
facial detail is coarse. This is a completed generation, not a quality pass.
At 128 the staff shaft appears continuous. The largest body island contains
46,280 of 49,312 triangles and the largest staff island 3,712 of 3,780.
There are still 14 body islands and seven staff islands, though neither part
has a degenerate face. The hood, fingers and staff tip remain rough.

For multipart output, `python3 -B apps/studio/q4/inspect_parts.py parts.glb
--preview views.png` reports bounds, surface area, degenerate faces and the
largest connected triangle island after welding equal positions. The first
row shows three assembled views. Each following row isolates one component
mesh at the same scale. This assumes PartCrafter’s untransformed mesh nodes;
the counts alone do not establish reconstruction quality.

For the V3 worker's own GLBs, `python3 -B apps/studio/q4/inspect_albedo.py
texture.glb --preview albedo.png --up y` checks UV coverage and mapped
colors and renders two unlit, depth-tested views. Use `--up z` for the
original TripoSR OBJ convention. The preview path must be new.

### Measuring a local worker

`q4/measure.py` runs a single Linux worker and writes one JSON record to stdout.
Use a fresh output path; set the same accelerator flags as the installed binary.
For example, with `WORKER` pointing to an installed MOSS executable:

```sh
ARCANA_GENERATOR_Q4=1 ARCANA_Q4_ROCM=1 ARCANA_Q4_VULKAN=1 \
  python3 apps/studio/q4/measure.py --seconds 3600 --output /tmp/footstep.wav \
  "$WORKER" --weights "$HOME/.cache/arcana/models/moss-soundeffect" \
  --seed 42 --prompt 'A single short, heavy footstep on dry gravel.'
```

The wrapper sets no memory limits. To constrain host memory, run it under a
separate scope with the limits above. The direct worker's DRM counters are
sampled every 250 ms; a missing counter is `null`, not zero. This excludes
other processes and may miss short-lived peaks. Use a quiet device for timing.
The process RSS excludes the subsequent output checks.

Pass `--reference path.wav` before the executable for waveform and 20 ms RMS
correlations against matching mono PCM16. Image, video and GLB checks require
FFmpeg. The wrapper decodes frames and embedded textures, and checks the
workers' GLB triangle counts, position bounds and indices. Structural checks
do not rate the result's appearance or its match to the prompt.
Run `python3 -B apps/studio/q4/test_measure.py` to test the wrapper itself.

Audio checks used seed 42 and the prompt “A single short, heavy footstep on dry
gravel.” The CPU MOSS preview and dense reference had waveform correlation 0.8912
and 20 ms RMS-envelope correlation 0.9896. The hybrid preview (48 kHz mono) had
correlations 0.8912 and 0.9896 against dense to four decimals. Dasheng ROCm
versus CPU mixed Q4 measured 0.9180 and 0.9960 respectively. Neither GPU WAV
had clipped PCM samples.
Envelope similarity does not establish semantic or perceptual quality. Neither a
preview nor a timed-out run establishes production performance or 8 GiB headroom.
