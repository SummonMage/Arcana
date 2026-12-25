# Arcana documentation

Open the `arcana-studio` binary directly to resume your last project. If there is no
last project or it cannot be opened, Studio starts an untitled project. **Open Project**
lists recently opened projects and lets you browse for another folder. The first
**Save Project** asks you to choose a new or empty folder. Later saves use that same
folder.

On NixOS, use `nix-shell --run 'cargo run -p arcana-studio'` to build and launch
from source. The development shell provides `libudev` and the other native build
dependencies. Once built, you can open `target/debug/arcana-studio` directly
without the shell.

Studio builds TripoSG from the sibling `../TripoSG-rs` checkout. That checkout
must include the resident Vulkan denoiser; the old Git pin does not contain it.

## Required Sculta dependency

Every Studio build embeds the
[Sculta CLI v0.4.7](https://github.com/wrong-nebula/sculta/releases/tag/v0.4.7).
Studio refuses to start if it cannot execute that copy and confirm its version. It runs
Sculta as a separate process in a private temporary directory, not as a linked library.
There is no runtime installation, override, or fallback.

Build with `nix-shell --run 'cargo build -p arcana-studio'`. Nix supplies the
checksummed CLI on x86-64 and ARM64 Linux and on ARM64 macOS. For native builds
outside Nix (including Intel macOS), put the matching CLI on `PATH` or set
`ARCANA_SCULTA` to its absolute path **at build time**. The build fails if it cannot
verify the pinned version. Standalone Player and exported games use baked GLBs only.

When redistributing Studio, comply with Sculta's GPL-3.0 terms for the bundled
executable, including supplying the corresponding source and license notices.

Drag up to four PNG, JPEG, or WebP reference images into Studio chat or pick them with the
upload arrow. Add a prompt describing what to model and send it. The images follow that
request through revisions; only their names are kept in chat history.

On Linux, Studio uses XWayland for drag-and-drop when available. To stay on native
Wayland and use the upload picker instead, set `ARCANA_STUDIO_NATIVE_WAYLAND=1`.

Studio locks existing objects' position and rotation, including the player's spawn. This
does not stop you from placing new objects or changing an existing object's size or model.

In Studio chat, ask for a prop such as “Make a blue mounting bracket with a bolt
hole and place it next to the start.” Mage uses Arcana’s Sculta modeling and QA skills
to draft the model. Studio bakes it and sends Mage front, side, back, and three-quarter
views, plus dimensions and mesh counts. Mage inspects up to six drafts per model.
Draft placement is temporary; only a passing review can become a proposal to apply.
**Apply** saves the exact reviewed GLB and its editable source; **Discard**
leaves the project unchanged. You can ask chat to revise a placed model; it reads the
saved source, generates a new asset, and can swap the model on the existing object.

For custom geometry, Studio also accepts a restricted Lua generator in the draft's
`source`, starting with `-- arcana:mesh`. It emits vertices, triangles, and materials;
Sculta bakes those into the reviewed GLB. The `.sculta` source sidecar stores the
original generator, not its intermediate meshes.

### Standalone Sculta modeling workbench

Use the workbench for multi-file generators, external meshes, or more revisions than
Studio chat allows. Give Mage a reference and a dedicated source directory containing
`model.sculta`. It can write native Sculta geometry, use `load("mesh.obj")` for explicit
vertices and faces, or mix them per part. Keep editable inputs together in that
directory. If Mage writes a Python mesh generator, call it `generate.py` and have it
write its meshes relative to the current directory. No Blender is involved.

From the repository root, inside `nix-shell`:

```sh
python3 tools/sculta_workbench.py examples/sculta/hooded-coat /tmp/coat-review coat-v01 \
  --generate --smooth 40 --note "Inspect the hood opening and the sleeve joins"
```

This copies the source into the revision, optionally runs the generator, and has
Sculta bake `model.glb` and render front, right, back, and three-quarter views. The
revision also contains `quad.png` and `report.json` for geometry diagnostics. Have Mage
open the renders next to the reference, edit the source, and repeat with a new
revision name. There is no draft cap; earlier successful revisions stay intact.
The coat is a topology example, not a reconstruction of a reference image.

Omit `--generate` for pure Sculta or meshes already on disk. `--generate` runs trusted
local Python code with your account's permissions; the source copy is not a security
sandbox. Sculta imports are restricted to the copied workspace. This is a terminal
workflow, separate from Studio chat; the result is an ordinary GLB asset.

### Local image-to-3D model drafts

Studio offers to download the [Hunyuan3D-2mini Turbo ONNX checkpoint](https://huggingface.co/creador/hunyuan3d-2mini-turbo-onnx)
at editor startup (2.75 GB). The download is optional. Review the
[Tencent license](https://huggingface.co/tencent/Hunyuan3D-2mini/blob/f90a0f7df7d5e6f71109cf333f6a95a0ae3194a6/LICENSE)
first; it doesn't grant use rights in the EU, UK, or South Korea. Studio verifies the
downloaded files before putting them in its cache. Set `ARCANA_HUNYUAN_MODEL_DIR` to
override the cache directory.

Hunyuan generates the initial mesh locally from a reference image. With a text-only
request, Mage draws a simple local concept image first; it is not a separate
text-to-image model. Mage then uses Sculta and the modeling recipes to refine and
preview the mesh. If Hunyuan is unavailable or its mesh fails visual review, Mage
explains why before using Sculta alone. Studio still requires approval before
placing it in your project.

Inference uses the Rust `ort` crate and requires a GPU-enabled ONNX Runtime. On
x86-64 Linux, launch Studio from a fresh `nix-shell` to get the pinned WebGPU
runtime automatically. Outside that shell, set `ORT_DYLIB_PATH` to a compatible
runtime's shared library. Use a runtime with CUDA support on NVIDIA, or set
`ARCANA_ORT_WEBGPU_LIBRARY` to a compatible ONNX Runtime WebGPU provider library.
The checkpoint download does not install GPU drivers. CPU-only ONNX Runtime
cannot run this checkpoint's FP16 graphs.

Studio reports whether Hunyuan generated a seed or whether it fell back to
direct Sculta. After approval, a Hunyuan-backed model also has a
`assets/content/<id>.seed.obj` file alongside its Sculta source.

### Local mesh generation

Save the project and open **Model** from the left rail. In the right sidebar,
attach a reference image, select **TRELLIS.2** or **TripoSG** from the **Model**
dropdown, choose a resolution (512, 1024, 1536, or 2048), and select
**Generate GLB**. If a required checkpoint is missing, Studio checks available
disk space before asking whether to download it. Accept to download and continue
generation automatically, or decline to skip generation.

To use your own TRELLIS.2 files, set `ARCANA_TRELLIS_MODELS` to a
directory containing `dinov3.gguf`, `ss_flow.gguf`, `ss_dec.gguf`,
`shape_flow_512.gguf`, and `shape_dec.gguf`. Presets above 512 also require
`shape_flow_1024.gguf`.

Studio uses an existing transparency mask or removes an opaque
image's background locally with the optional [U²-Net](https://github.com/xuebinqin/U-2-Net)
checkpoint (`u2netp.onnx`, from rembg), offered only when needed. Background
removal uses the same ONNX Runtime as Hunyuan; transparent images do not need
it. No reference images are uploaded.

Higher TRELLIS.2 presets refine a coarse 512 shape in a second pass and may step
down for complex shapes. Studio reports the resolution actually generated.
Higher TripoSG presets use a finer surface extraction grid; they can produce much
larger meshes without changing the underlying shape. Studio saves untextured GLBs in
the project's `generated/` folder. You can also use **Open GLB** to open an
existing model. The tabs at the top of the viewport open left to right. Closing
a tab with work offers **Save**, **Discard**, or **Cancel**; saved tabs can be
reopened, and discarding a tab leaves its model files on disk.

The **VRAM budget** dropdown offers **CPU only** and whole-GB options up to the
selected card's dedicated VRAM minus 2 GB. Lower budgets split work into smaller
GPU batches or fall back to CPU without changing resolution or quantization.
The budget applies to inference working buffers, not the viewport or driver.

Use **+ New** to work on another model. Each tab has its own mesh and bottom
chat bar. Describe a model in **Refine or model with MAGE** to build geometry
from scratch in an empty tab or refine the active mesh. A successful edit saves
a new geometry-only GLB without overwriting the previous file. **Add to scene**
places a copy at the scene origin; later refinements don't change it.

### Worked examples for model drafts

Before a new Sculta draft, Mage can retrieve up to three related recipes. Studio ships
original, editable examples for an armchair, a table, a bookcase, and a planter. The
examples teach construction; the user's reference images still define the target.

Enable semantic retrieval with a one-time download (about 91 MB):

```sh
arcana-studio --install-model-embeddings
arcana-studio
```

Studio uses [all-MiniLM-L6-v2](https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2)
(Apache-2.0) with [Burn](https://github.com/tracel-ai/burn)'s Flex backend to embed the draft
subject and the recipe descriptions locally on the CPU, then ranks recipes by cosine
similarity. Weak matches are left out. The vectors for the bundled
recipe descriptions are reused for the lifetime of Studio. No prompt is sent out to get an
embedding, and ordinary Studio use never tries to download the model. If the model is missing
or unusable, Studio uses keyword retrieval instead.

The installer writes to `arcana/model-embeddings/all-MiniLM-L6-v2` in your platform's user
data directory (normally `~/.local/share` on Linux). Set `ARCANA_MODEL_EMBEDDINGS_DIR` to a
different directory for both installation and Studio use. This uses Arcana's Sculta recipes,
not BlenderRAG's Python scripts or dataset. Launch with `ARCANA_MODEL_RETRIEVAL=keyword` to
compare drafts using the same examples but keyword ranking instead.

Optionally import visual examples from the pinned, MIT-licensed 3DCodeData release:

```sh
cargo run --locked -p arcana-codebench -- import hf "$HOME/.local/share/arcana/3dcode-data" \
  ArmChair_000 CoffeeTable_000 Cabinet_000 PlantPot_000
ARCANA_3DCODEDATA_DIR="$HOME/.local/share/arcana/3dcode-data" arcana-studio
```

Studio reads the local library on demand. It does not download data or execute dataset
scripts. It sends Mage only the selected captions and a labeled image sheet, alongside
the user's references. Missing or unusable previews do not disable the built-in recipes.
See the [Rust benchmark CLI](../bench/codebench/README.md) for the import format, dataset
provenance, and local GLB evaluation.

## Previewing sky shaders in Studio

In MAGE chat, switch to **Build** mode and ask for a shader change, for example:
“Modify the sky shader to give the clouds a warm sunset rim, then show me the result.”
MAGE can read the current WGSL, edit or replace it, and take a screenshot of the live scene.

This works on the procedural sky, not on imported skyboxes or other materials. A preview
replaces the running sky only after compilation succeeds. If compilation fails, the
previous shader stays active. Ask MAGE to restore the bundled sky shader to undo the
preview. Saving the scene does not save the shader, and closing Studio discards it.

## Customizing the walking player

Add a `PlayerCustomization` component to the scene entity with `PlayerController`:

```json
{
  "kind": "PlayerCustomization",
  "data": {
    "presets": [
      {"id": "cube", "label": "Orange Cube", "visual": {"mode": "preset", "preset": "cube"}},
      {"id": "robot", "label": "Robot", "visual": {"mode": "preset", "preset": "robot"}}
    ],
    "default_preset": "robot"
  }
}
```

In standalone walking Player, press `[` or `]` to cycle through the authored appearances.
This changes the avatar without moving or resetting the controller. The scene stores the
choices and their default; a new play session starts with that default, or the first preset
if it is omitted. Each `visual` uses the same data as `PlayerVisual`, including custom
parts and preset colors. Without `PlayerCustomization`, Player uses `PlayerVisual` as usual.
