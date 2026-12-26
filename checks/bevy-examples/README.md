# Bevy examples: Studio chat queue

`queue.jsonl` is a manual test plan, **not a test report**. Its 460 manual cases remain unverified:
373 visual and 87 runtime. The verifier checks inventory and queue consistency only. It does
not run Bevy, submit Studio prompts, validate the hand-written criteria against the source,
or establish that Arcana supports the behavior.

## First Studio smoke tests

Start in a blank scene, choose **Build** rather than **Plan**, and use the active scene chat
outside the modeling workspace. Try these one at a time:

| Ask Studio | Check in the viewport |
| --- | --- |
| Create a copper BevyMesh torus named `ring` at the origin. | One selectable ring, no placeholder box. Frame the selection. |
| Add BevyMotion to `ring`: spin 45 degrees per second and bob gently. | Motion continues between edits without changing the saved pose. |
| Create a warm BevyLight point light two units above the ring. | The material responds to the light. The lamp has no cube. |
| Use BevyCamera to set a 45 degree field of view and subtle bloom. | The view narrows. Undo restores the lens. |
| Add a top-left BevyHud panel saying “Charge” with a 60% bar. | Text and bar remain fixed as the camera moves. |
| Use `easing_functions` to compare seven animation curves. | The spheres reach the endpoints together but travel at different speeds. |
| Use `sprite_sheet` with the upstream Gabe texture. | One character loops through cells 1–6 at 10 fps. |
| Use `sprite_animation` with the same texture. | Left and right arrows replay the two one-shots independently at 10 and 20 fps. |
| Use `keyboard_input` to control a cube. | The arrow keys move it within bounds. Space toggles visibility. |

Save and reopen, then change the ring's material, undo and redo. Try deleting it and check
that Studio requests review before removal. The automatic path is for validated, native-only
creations and updates; pose locks and revision checks still apply. Camera and HUD settings
are scene-wide, with one of each per scene. Lights are capped at eight.

Chat can look up all 460 source references with `bevy_examples`. Use an exact ID to
retrieve starter operations: 90 build scenes from the existing components and 370 use
the in-process examples below. The tool never runs arbitrary Rust code.
The starter scenes represent selected behaviors, not verified reproductions. For
example, `many_lights` and `many_materials` animate bounded grids in a separate view,
with an editable `grid_size` (16–40 per side).
The player uses the shared runtime components. A packaged headless test verifies both
independent and Cosmos bundles. Input monitors use real Bevy events; gamepad, touch,
gesture and cursor behavior still require checks on the corresponding devices.

### In-process examples

`BevyLab` selects one compiled example per scene by ID. It cannot run user-supplied
Rust, commands, or arbitrary example paths. A lab may display the results of a finite
experiment in a private ECS world or attach interactive content to the scene camera.
Undo removes the lab root and its owned entities. The web image example fetches a
fixed image only after explicit activation. The large-scene demos show labelled
procedural fallbacks unless their project-relative assets are configured.

**A successful starter is not a feature-parity verdict.** The following distinctions
matter when reviewing the results:

- Remote demos use the Bevy Remote Protocol in a local scratch world. On native
  platforms `client` uses HTTP over a private loopback pair. The listener is
  dropped before the first request; other demos use the in-memory mailbox.
  The clipboard lab uses the system clipboard on copy, cut and paste, falling back
  to local text when unavailable. System stepping uses Bevy's debug stepping support.
  Live system replacement is not binary hotpatching.
- Press **T** in the meshlet or Solari labs to switch from the portable CPU
  preview to a private native renderer on supported GPUs. `mesh_shader_intro`
  reports when it uses the vertex-index fallback. In `render_recovery`, **R**
  replaces the view; **D** exercises actual loss and recovery of a disposable
  GPU device. Neither operation destroys the editor's device. Frame pacing
  and low-power behavior affect the example only.
- `hot_asset_reloading` watches only the local model named by `ARCANA_HOT_GLTF`.
  In `asset_saving`, **F5** writes a numbered PNG and **R** reloads the latest
  one. The screenshot example saves a new file on **Space** in its own window.
- The `bevy_mobile_example:bin` preview shares its scene with the standalone entry
  (`cargo run -p arcana-player --example mobile`). A desktop launch or simulated
  touch is not an iOS launch test. Audio tests do not verify physical audio output.

Run the registry and native lifecycle checks with:

```sh
cargo test --locked -p arcana-bevy-delay
cargo test --locked -p arcana-runtime -p arcana-project --features sky --lib bevy_lab
cargo test --locked -p arcana-studio every_registered_lab_round_trips_through_the_catalogue
cargo test --locked -p arcana-runtime --features sky --test example_pipeline_api \
    lab_update_and_undo -- --ignored --test-threads=1
```

On a Vulkan GPU supporting ray queries, mesh shaders, subgroups and 64-bit
texture atomics, run the opt-in device checks separately:

```sh
cargo test --locked -p arcana-runtime --features sky --lib -- --ignored \
    --test-threads=1 solari_native_readback native_meshlet_readback \
    actual_device_loss_recovers_pixels native_rosette_matches_vertex_fallback
```

The last check requires Vulkan. It reads back a nonblank frame for every lab and
checks for pipeline, validation and teardown errors.

Run `bash checks/bevy-examples/compare-catalogue.sh` to submit all prompts, save
and reopen each scene, export both bundles, and render all three persisted projects.
It uses offscreen Bevy rendering, not separate player processes. It compares raw
320×240 frames at frozen virtual time, reports differences by ID and exits nonzero
on mismatch. Set `ARCANA_TEST_IMAGES` to a private directory for mismatch PNGs.
Live diagnostics, generated IDs and draw order can cause differences. Passing this
check establishes neither upstream equivalence nor correct responses to input.

### Chat coverage

Enter `/example move_sprite` or `/example ` followed by an exact queue prompt in
Studio chat. The command refuses attachments and unsupported IDs; ordinary chat
still goes through the configured model. The integration test builds Studio's
chat panel, presses its launcher, commits each of the 460 local prompts through
Bevy IME and presses Send. Every catalogue prompt must open a review, apply,
spawn its scene in the native player harness and undo the edit.
Unknown prompts must leave the scene unchanged. These are in-process UI
interactions, not rendered pointer clicks or freeform model responses.

`python3 checks/bevy-examples/coverage.py --include-ignored > /tmp/coverage.jsonl`
runs that command loop, Studio navigation and `example_*.rs` targets. It counts
passing exact-ID tests and completed review cycles, deduplicated by catalogue ID.
With `--include-ignored`, the same run retains the Studio project and both exports
in a private temporary directory for the Vulkan checks. Each row includes its
reference and expected behavior. `matched_bundle_frame` records an exact preview
match (`lab` or `editable`), not a comparison against upstream; it is null when
the native checks are skipped. Missing or duplicate preview results fail the run.
Omit `--include-ignored` to skip opt-in native checks. Use `--require-all` to fail
on any unsupported command. Native checks need Xvfb, `xdotool`, Vulkan, X11
libraries, FFmpeg and ALSA. Neither a starter nor a test ID proves full parity.
Add `--upstream-showcase` to run `compare-showcase.sh` against `BEVY_ROOT`
(default `../bevy`). It compiles the upstream behavior systems for all seven
Games entries without their window runners or asset setup. These tests count
toward the distinct total under `upstream_showcase_test`, not toward Studio
apply/undo or runtime coverage. They do not satisfy `--require-all`.
The same harness enables Bevy's optional `ghost_nodes` feature and tests
nested layout and focus through actual UI picking (`optional_ui_test`).
GPU tests that default to software can opt into hardware with
`ARCANA_TEST_HARDWARE=1` and `VK_DRIVER_FILES` pointing at the hardware ICD.
If the GPU cannot present to Xvfb, set `ARCANA_XVFB_ICD` to the lavapipe ICD
JSON path. Only the private window test children use this override; offscreen
readbacks still require the selected hardware adapter.
`--upstream-libraries` adds `compare-libraries.sh`: it checks delivery through
the upstream `no_std` library, static type registration through the library
and its binary, and ranking the upstream inventory using `bevy_fuzzy`. These
are recorded as `upstream_library_test`, not successful Studio commands.
The ledger maps an exact `package::target` Rust test to `package:target`
only when that target exists in the catalogue.
The `gamepad_viewer` starter uses editable shapes for sticks, thumb presses,
face buttons, D-pad, shoulders, pressure triggers, select and start. The raw
input tests include disconnect and return to rest; these are synthetic, not
physical controller acceptance.
Some tests use controlled substitutes: input streams in place of stdin,
an explicit stepping executor, and registered function type data in place of Bevy's
optional reflected-functions feature. These checks do not change the manual review queue.

The headless checks exercise structured replies, not the language model or rendered pixels:

```sh
cargo test --locked -p arcana-studio --bin arcana-studio native_chat_batch
cargo test --locked -p arcana-studio --bin arcana-studio example_starters -- --nocapture
cargo test --locked -p arcana-player --test native_scene
cargo test --locked -p arcana-runtime --tests
cargo test --locked -p arcana-project native_visual_limits
```

On Linux, with Vulkan, ImageMagick `import` and `xdotool`, use the private
Xvfb/lavapipe or virtual KWin/rootful Xwayland harness:

```sh
bash checks/bevy-examples/compare-exports.sh software
bash checks/bevy-examples/compare-exports.sh radeon
bash checks/bevy-examples/compare-sprite.sh
bash checks/bevy-examples/compare-sprite.sh --cursor
bash checks/bevy-examples/compare-sprite.sh --flat
bash checks/bevy-examples/compare-3d-scene.sh
bash checks/bevy-examples/compare-camera.sh
```

The flat mesh check captures the generated scene and upstream Bevy setup
at 1200×400. It compares the rectangle, vertex colors with and without the
banner, overlapping alpha modes, arcs and both rows of 2D shapes. It excludes
the upstream wireframe controls and arc bounding-box overlays.

The cursor check installs the Studio starter in the actual player and reads
native pointer masks and hotspots from private Xvfb via XFixes. It checks three
upstream atlas cells, flipping, four crops and restoration, not physical input.
The alignment check verifies both vector constraints on the hull, wings and
cockpit on T press, hold and release. It does not compare smooth interpolation.

The export tests launch real source, independent and Cosmos windows and compare
every RGB byte at 0, 250 and 500 ms and after Space. Each must demonstrate changes
in the moving sprite, rotating lit mesh and fire regions. A separate walking scene
exercises 1,200 replay ticks, project reload and 3,600 further ticks from a source
save loaded against each exported course. A windowed test also passes the first
race gate, saves with F5, starts each package in a fresh process, restores with F9
and crosses the second gate. It checks the entire save, including the route
cursor, elapsed race time and finished status, against the source player. Run the
window tests serially on a private display. This is not cross-platform verification.

The 3D comparison runs the sibling `3d_scene` setup and the editable starter
using its own authored `look_at_origin` camera rig. It compares the circle,
lit cube and shadow pixel for pixel. It also compares the `parenting` scene
at 0, 250 and 500 ms and requires visible movement between frames.
The `parenting` starter uses `BevyMeshParent` to reference an earlier mesh by
entity ID; the child transform is local and inherits the parent's X-axis spin.
The orbit comparison includes the instruction text, plane and off-center cube.
`compare-camera.sh` separately compares `camera_orbit` and `projection_zoom`
transforms and clip matrices against upstream with simulated input in landscape
and portrait. Zoom uses a native stand-in for the external Fox model; the
camera checks do not establish visual parity for that scene.

`ARCANA_WALK_SAVE=/path/to/slot.json` enables F5 save and F9 restore in the player.
Use a writable file outside the installation. This restores the walker, fall
velocity and ordered race state, not arbitrary ECS, animation or script state.

The sprite check needs a sibling Bevy checkout or `BEVY_ROOT` and `BEVY_ASSETS`.
It compares the upstream `move_sprite` program against the native sprite at nine
frozen times, including both reversals, using the same `branding/icon.png`.
The starter looks under the game's asset root; it does not bundle Bevy artwork.
Without the icon, a cyan rectangle follows the same path. The script checks
visible bounds, coverage and mean RGB along the path, not pixel identity.
It also compares exact RGB for `sprite` and `sprite_flipping` using the same
checkout's `branding/bevy_bird_dark.png`, and for `image_node` and
`transparency_2d` using the icon. The clock waits for a rendered foreground
before sampling. `rotate_to_cursor` uses the upstream ship and four synthetic
cursor positions. The rotated edges allow at most four RGB channels per frame
to differ by one. A missing asset must still render the moving rectangle.
For `sprite_sheet` and `sprite_animation`, place the Bevy asset at
`textures/rpg/chars/gabe/gabe-idle-run.png` under the asset root. The comparison
checks 21 playfield frames per example, including loop wrap and independent
keyboard replay. The instruction label is outside the compared region.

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
