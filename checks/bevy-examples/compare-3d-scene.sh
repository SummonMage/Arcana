#!/usr/bin/env bash
# Run with bash checks/bevy-examples/compare-3d-scene.sh.
# Compare 3d_scene, camera_orbit and parenting under their upstream cameras.
# Requires an offline Cargo cache, Xvfb and Vulkan lavapipe.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
example=${BEVY_ROOT:-"$root/../bevy"}/examples/3d/3d_scene.rs
parenting=${example%/*}/parenting.rs
orbit=${example%/*}/../camera/camera_orbit.rs
[[ -f $example ]] || { echo "Missing $example" >&2; exit 1; }
echo "Upstream: $example"
tmp=$(mktemp -d)
cleanup() {
    if [[ -n ${xpid:-} ]]; then kill "$xpid" 2>/dev/null || :; wait "$xpid" || :; fi
    rm -r -- "$tmp"
}
trap cleanup EXIT
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$root/target"}
if [[ -d /nix/store ]]; then
    sculta=(/nix/store/*-sculta-0.4.7/bin/sculta)
    paths=(/nix/store/*-systemd-minimal-libs-260*/lib/pkgconfig/libudev.pc)
    export ARCANA_SCULTA=${ARCANA_SCULTA:-${sculta[0]}}
    export PKG_CONFIG_PATH="${paths[0]%/*}:${PKG_CONFIG_PATH:-}"
    export LD_LIBRARY_PATH="/run/current-system/sw/lib:${LD_LIBRARY_PATH:-}"
fi
unset WAYLAND_DISPLAY DISPLAY VK_DRIVER_FILES VK_ICD_FILENAMES
for driver in /{run/opengl-driver,usr}/share/vulkan/icd.d/lvp_icd*.json; do
    if [[ -f $driver ]]; then export VK_DRIVER_FILES=$driver; break; fi
done
: "${VK_DRIVER_FILES:?Missing lavapipe Vulkan ICD}"
export VK_ICD_FILENAMES=$VK_DRIVER_FILES WGPU_BACKEND=vulkan

mkdir "$tmp/src"
cp Cargo.lock "$tmp/"
cat >"$tmp/Cargo.toml" <<EOF
[package]
name = "arcana-compare-3d-scene"
version = "0.1.0"
edition = "2021"
[dependencies]
bevy = "=0.20.1"
serde_json = "1"
arcana-project = { path = "$root/crates/project" }
arcana-runtime = { path = "$root/crates/runtime", features = ["sky"] }
EOF
# Replace only main. Run the sibling's scene() verbatim and import Studio's
# operation generator directly, rather than maintaining a second fixture.
{
    sed '/^fn main()/,/^}/d' "$example"
    echo 'mod hierarchy {'
    sed '/^fn main()/,/^}/d' "$parenting"
    echo 'pub(super) fn install(app: &mut App) { app.add_systems(Startup, setup).add_systems(Update, rotator_system); }'
    echo '}'
    echo 'mod orbit {'
    sed '/^fn main()/,/^}/d' "$orbit"
    echo 'pub(super) fn install(app: &mut App) {
        app.init_resource::<CameraSettings>().add_systems(Startup, (setup, instructions)).add_systems(Update, orbit);
    }'
    echo '}'
    # scenes::starter also uses its parent module's lab helper for many_lights.
    sed -n '/^use serde_json::/p; /^fn lab(/,/^}/p' \
        apps/studio/src/windowed/bevy_examples.rs
    cat <<EOF
#[path = "$root/apps/studio/src/windowed/bevy_examples/scenes.rs"]
mod scenes;
EOF
    cat <<'RS'
use bevy::render::{RenderPlugin, renderer::RenderAdapterInfo,
    view::screenshot::{Screenshot, ScreenshotCaptured}};
use arcana_runtime::{bevy_mesh, scene::spawn_scene};

fn parenting() -> bool {
    std::env::args().nth(2).is_some()
}

fn orbiting() -> bool {
    std::env::args().nth(1).unwrap().ends_with("-orbit.rgb")
}

fn arcana(world: &mut World) {
    let name = if orbiting() { "camera_orbit" } else if parenting() { "parenting" } else { "3d_scene" };
    let ops = scenes::starter(name).expect("missing Studio starter");
    let entities: Vec<_> = ops.as_array().unwrap().iter().map(|op| {
        assert_eq!(op["op"], "createEntity");
        serde_json::json!({"id":op["id"], "components":op["components"]})
    }).collect();
    let scene = serde_json::from_value(serde_json::json!({
        "name":name, "entities":entities
    })).unwrap();
    let stats = spawn_scene(world, &scene);
    assert_eq!(stats.entities_spawned, entities.len());
    assert_eq!(stats.skipped_components, 0, "{:?}", stats.skipped_kinds);
    world.insert_resource(arcana_project::LoadedProject { scene, ..default() });
    world.spawn(Camera3d::default());
}

fn capture(mut commands: Commands, mut frame: Local<u32>, adapter: Res<RenderAdapterInfo>,
           meshes: Query<&Mesh3d>, lights: Query<&PointLight>, cameras: Query<&Camera3d>) {
    *frame += 1;
    if *frame != 12 { return; }
    assert!(adapter.name.to_lowercase().contains("llvmpipe"), "{}", adapter.name);
    assert_eq!(meshes.iter().count(), 2);
    assert_eq!(lights.single().unwrap().shadow_maps_enabled, !parenting() && !orbiting());
    cameras.single().unwrap();
    commands.spawn(Screenshot::primary_window()).observe(
        |shot: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
            let rgb = shot.image.clone().try_into_dynamic().unwrap().to_rgb8();
            assert_eq!(rgb.dimensions(), (640, 480));
            std::fs::write(std::env::args().nth(1).unwrap(), rgb.as_raw()).unwrap();
            exit.write(AppExit::Success);
        });
}

fn main() -> AppExit {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window { resolution: (640, 480).into(), ..default() }),
        ..default()
    }).set(RenderPlugin { synchronous_pipeline_compilation: true, ..default() })
      .disable::<bevy::audio::AudioPlugin>())
    .add_systems(Update, capture);
    if let Some(ms) = std::env::args().nth(2) {
        use bevy::time::TimeUpdateStrategy;
        use std::time::Duration;
        let tick = Duration::from_millis(ms.parse().unwrap());
        app.world_mut().resource_mut::<Time<Virtual>>().set_max_delta(Duration::from_secs(1));
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
            .add_systems(Last, move |mut step: ResMut<TimeUpdateStrategy>, mut frame: Local<u32>| {
                *frame += 1;
                *step = TimeUpdateStrategy::ManualDuration(if *frame == 3 { tick } else { Duration::ZERO });
            });
    }
    if std::env::args().nth(1).unwrap().starts_with("upstream") {
        if orbiting() {
            orbit::install(&mut app);
        } else if parenting() {
            hierarchy::install(&mut app);
        } else {
            app.add_systems(Startup, scene.spawn());
        }
    } else {
        arcana_runtime::bevy_camera::install_player(&mut app);
        arcana_runtime::bevy_hud::install_player(&mut app);
        app.add_systems(Startup, arcana).add_systems(PreUpdate, bevy_mesh::materialize);
        if parenting() {
            app.add_systems(Update, arcana_runtime::bevy_motion::animate);
        }
    }
    app.run()
}
RS
} >"$tmp/src/main.rs"
cargo build --quiet --offline --manifest-path "$tmp/Cargo.toml"
bin=$(realpath "$CARGO_TARGET_DIR/debug/arcana-compare-3d-scene")
cd "$tmp"
export XDG_RUNTIME_DIR=$tmp XDG_CACHE_HOME=$tmp/cache XDG_SESSION_TYPE=x11 WINIT_UNIX_BACKEND=x11
Xvfb -displayfd 3 -screen 0 1024x768x24 -nolisten tcp 3>display >xlog 2>&1 &
xpid=$!
for _ in {1..100}; do [[ -s display ]] && break; sleep .05; done
[[ -s display ]] || { cat xlog >&2; exit 1; }
DISPLAY=":$(cat display)"
export DISPLAY
for mode in upstream arcana; do
    RUST_LOG=error timeout 90 "$bin" "$mode.rgb"
    RUST_LOG=error timeout 90 "$bin" "$mode-orbit.rgb"
    for ms in 0 250 500; do
        RUST_LOG=error timeout 90 "$bin" "$mode-$ms.rgb" "$ms"
    done
done
python3 - <<'PY'
from pathlib import Path

w, h = 640, 480
def is_blue(rgb):
    r, g, b = rgb
    return b > max(r, g) + 10

def load(mode):
    raw = Path(mode + ".rgb").read_bytes()
    if len(raw) != w*h*3:
        raise SystemExit(f"{mode}: incomplete screenshot")
    pixels = list(zip(raw[::3], raw[1::3], raw[2::3]))
    # A rendered scene needs a lit base and a blue cube, not two clear frames.
    white = sum(min(p) > 150 for p in pixels)
    blue = sum(map(is_blue, pixels))
    print(f"{mode}: light pixels={white}, blue pixels={blue}, center={pixels[w*h//2+w//2]}")
    if white < 1000 or blue < 100:
        raise SystemExit(f"{mode}: missing lit base or cube")
    return pixels

a, b = load("upstream"), load("arcana")
delta = [max(abs(x-y) for x,y in zip(p,q)) for p,q in zip(a,b)]
# The upstream blue mask approximates the cube; neither region is excluded.
cube = sum(bool(d) and is_blue(p) for d,p in zip(delta,a))
matched = delta.count(0)
print(f"Differing pixels: upstream blue region={cube}, elsewhere={len(delta)-matched-cube}")
for threshold in (0, 2, 16, 64):
    indices = [i for i,d in enumerate(delta) if d > threshold]
    bbox = None
    if indices:
        xs = [i % w for i in indices]
        bbox = (min(xs), indices[0]//w, max(xs), indices[-1]//w)
    print(f"max channel error >{threshold}: {len(indices)} pixels, bounds={bbox}")
print(f"3d_scene: {matched}/{w*h} pixels identical ({matched/len(delta):.4%}), "
      f"peak channel error={max(delta)}")
if matched != w*h:
    raise SystemExit("3d_scene: rendered RGB mismatch")
orbit = Path("upstream-orbit.rgb").read_bytes()
player = Path("arcana-orbit.rgb").read_bytes()
if len(orbit) != w*h*3 or len(player) != len(orbit):
    raise SystemExit("camera_orbit: incomplete frame")
if len(set(orbit[:80*w*3])) < 10:
    raise SystemExit("camera_orbit: missing instruction text")
diff = [i for i in range(w*h) if orbit[3*i:3*i+3] != player[3*i:3*i+3]]
print(f"camera_orbit: {len(diff)} differing pixels, {sum(i < 80*w for i in diff)} in top 80 rows")
if diff:
    raise SystemExit("camera_orbit: rendered RGB mismatch")

previous = None
for ms in (0, 250, 500):
    reference, actual = (Path(f"{mode}-{ms}.rgb").read_bytes() for mode in ("upstream", "arcana"))
    if len(reference) != w*h*3 or len(actual) != w*h*3:
        raise SystemExit("parenting: incomplete screenshot")
    def changed(a, b):
        return sum(a[i:i+3] != b[i:i+3] for i in range(0, len(a), 3))
    mismatch = changed(reference, actual)
    motion = changed(previous, reference) if previous is not None else 0
    print(f"parenting at {ms} ms: {mismatch} mismatched pixels, {motion} changed since previous sample")
    if mismatch or (previous is not None and motion < 1000):
        raise SystemExit("parenting: motion or exact pixel check failed")
    previous = reference
PY
