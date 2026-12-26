#!/usr/bin/env bash
# Opt-in Linux render check: ./checks/bevy-examples/compare-sprite.sh
# Needs a warm offline Cargo cache, Xvfb, Vulkan (lavapipe) and Bevy's icon.
# Set BEVY_ROOT to a local checkout or BEVY_ASSETS to its assets directory.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
bevy=${BEVY_ROOT:-"$root/../bevy"}
assets=${BEVY_ASSETS:-"$bevy/assets"}
for src in "$bevy" "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/bevy-0.20.1; do
    example=$src/examples/2d/move_sprite.rs
    if [[ -f $example ]]; then break; fi
done
[[ -f $example ]] || { echo "Missing local Bevy move_sprite.rs" >&2; exit 1; }
bird=${example%/*}/sprite.rs
flip=${example%/*}/sprite_flipping.rs
frame=$bevy/examples/ui/images/image_node.rs
alpha=${example%/*}/transparency_2d.rs
ship=${example%/*}/rotate_to_cursor.rs
sheet=${example%/*}/sprite_sheet.rs
animation=${example%/*}/sprite_animation.rs
strip=textures/rpg/chars/gabe/gabe-idle-run.png
[[ -f $sheet && -f $animation && -f $assets/$strip ]]
[[ -f $bird && -f $flip && -f $frame && -f $alpha && -f $assets/branding/bevy_bird_dark.png ]] || {
    echo "Missing upstream sprite/UI source or branding/bevy_bird_dark.png" >&2
    exit 1
}
[[ -f $assets/branding/icon.png ]] || {
    echo "Missing $assets/branding/icon.png (not in the crates.io package); set BEVY_ASSETS" >&2
    exit 1
}
echo "Upstream: $example; assets: $assets"
tmp=$(mktemp -d)
cleanup() {
    if [[ -n ${xpid:-} ]]; then kill "$xpid" 2>/dev/null || :; wait "$xpid" || :; fi
    rm -r -- "$tmp"
}
trap cleanup EXIT
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=3 CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$root/target"}
CARGO_TARGET_DIR=$(realpath -m "$CARGO_TARGET_DIR")
if [[ -d /nix/store ]]; then
    # The NixOS host keeps these out of the default search paths.
    vk=(/nix/store/*-vulkan-loader-*/lib/libvulkan.so.1)
    xkb=(/nix/store/*-libxkbcommon-*/lib/libxkbcommon-x11.so.0)
    export LD_LIBRARY_PATH="${vk[0]%/*}:${xkb[0]%/*}:/run/opengl-driver/lib:${LD_LIBRARY_PATH:-}"
    paths=(/nix/store/*-systemd-minimal-libs-*/lib/pkgconfig/libudev.pc)
    export PKG_CONFIG_PATH="${paths[0]%/*}:${PKG_CONFIG_PATH:-}"
fi

# Only replace main: keep the upstream setup, asset loading, direction state
# and movement system verbatim. Both runs use one window and the same clock.
mkdir "$tmp/src"
cp Cargo.lock "$tmp/"
cat >"$tmp/Cargo.toml" <<EOF
[package]
name = "arcana-compare-sprite"
version = "0.1.0"
edition = "2024"
[dependencies]
bevy = "=0.20.1"
serde_json = "1"
arcana-runtime = { path = "$root/crates/runtime", features = ["sky"] }
EOF
{
    sed '/^fn main()/,/^}/d' "$example"
    echo "#[path = \"$root/apps/studio/src/windowed/bevy_examples/sprites.rs\"] mod sprites;"
    echo "#[path = \"$root/apps/studio/src/windowed/bevy_examples/flat.rs\"] mod flat;"
    for name in mesh2d mesh2d_vertex_color_texture mesh2d_alpha_mode mesh2d_arcs; do
        echo "#[allow(dead_code, unused_imports)] mod $name {"
        sed '/^fn main()/,/^}/d; /^fn draw_bounds/,$d; s/^fn setup(/pub(super) fn setup(/' \
            "${example%/*}/$name.rs"
        echo '}'
    done
    # Only the static geometry: no newer Feathers checkboxes in the pinned release.
    echo 'mod profiles { use bevy::prelude::*;'
    sed -n '/^const X_EXTENT:/,/^    spawn_buttons(/ { /spawn_buttons/d; s/^fn setup(/pub(super) fn setup(/; p; }' \
        "${example%/*}/2d_shapes.rs"
    echo '} }'
    echo "#[path = \"$root/checks/bevy-examples/flat.rs\"] mod compare_flat;"
    for module in bird flip frame alpha; do
        echo "mod $module {"
        sed '/^fn main()/,/^}/d' "${!module}"
        echo 'pub(super) fn install(app: &mut App) { app.add_systems(Startup, setup); }'
        echo '}'
    done
    echo 'mod ship {'
    sed '/^fn main()/,/^}/d' "$ship"
    echo 'pub(super) fn install(app: &mut App) {
        app.add_systems(Startup, setup).add_systems(FixedUpdate, player_movement_system);
    }'
    echo '}'
    echo 'mod sheet {'
    sed '/^fn main()/,/^}/d' "$sheet"
    echo 'pub(super) fn install(app: &mut App) {
        app.add_systems(Startup, setup).add_systems(Update, animate_sprite);
    }}'
    echo 'mod animation {'
    sed '/^fn main()/,/^}/d' "$animation"
    echo 'pub(super) fn install(app: &mut App) {
        app.add_systems(Startup, setup).add_systems(Update, (
            trigger_animation::<RightSprite>.run_if(input_just_pressed(KeyCode::ArrowRight)),
            trigger_animation::<LeftSprite>.run_if(input_just_pressed(KeyCode::ArrowLeft)),
            execute_animations,
        ).chain());
    }}'
} >"$tmp/src/main.rs"
cat >>"$tmp/src/main.rs" <<'RS'

use arcana_runtime::bevy_sprite;
use bevy::{render::view::screenshot::{Screenshot, ScreenshotCaptured}, time::TimeUpdateStrategy};
use std::time::Duration;

fn arcana(mut commands: Commands) {
    let camera = commands.spawn(Camera2d).id();
    let id = match std::env::args().nth(1).as_deref() {
        Some("bird-arcana") => "sprite",
        Some("flip-arcana") => "sprite_flipping",
        Some("frame-arcana") => "image_node",
        Some("alpha-arcana") => "transparency_2d",
        Some("ship-arcana") => "rotate_to_cursor",
        Some("sheet-arcana") => "sprite_sheet",
        Some("animation-arcana") => "sprite_animation",
        _ => "move_sprite",
    };
    let mut ops = sprites::starter(id).unwrap();
    for entity in ops.as_array_mut().unwrap() {
        assert_eq!(entity.as_object_mut().unwrap().remove("op").unwrap(), "createEntity");
    }
    let scene = serde_json::from_value(serde_json::json!({"name":id,"entities":ops})).unwrap();
    bevy_sprite::spawn(&mut commands, camera, &scene).expect("BevySprite was rejected");
}

// 100 ms ticks produce integral pixel positions. Include both overshoots
// and the first step back. No transform or ECS state is used as evidence.
const TICKS: &[u32] = &[0, 10, 13, 14, 15, 28, 41, 42, 43];

#[derive(Resource, Default)]
struct Captured(usize);

#[derive(Resource, Default)]
struct Warmup {
    pending: bool,
    rendered: bool,
}

fn aim(mut window: Single<&mut Window>, mut frame: Local<u32>, ready: Res<Warmup>) {
    let directions = [Vec2::NEG_Y, Vec2::X, Vec2::Y, Vec2::NEG_X];
    let direction = directions[(*frame / 12 % 4) as usize];
    window.set_cursor_position(Some(Vec2::new(400., 200.) + 140. * direction));
    if ready.rendered { *frame += 1; }
}

fn replay(mut keys: ResMut<ButtonInput<KeyCode>>, mut frame: Local<u32>, ready: Res<Warmup>) {
    if ready.rendered {
        if *frame == 14 { keys.press(KeyCode::ArrowRight); }
        if *frame == 16 { keys.press(KeyCode::ArrowLeft); }
        *frame += 1;
    }
}

fn sample(
    mut commands: Commands, mut frame: Local<u32>, mut clock: ResMut<TimeUpdateStrategy>,
    mut warmup: ResMut<Warmup>, images: Query<&ImageNode>, sprites: Query<&Sprite>,
    assets: Res<Assets<Image>>,
) {
    if !warmup.rendered {
        // Freeze simulation until the requested asset (not the fallback
        // rectangle) is loaded and a real foreground frame has reached us.
        let mode = std::env::args().nth(1).unwrap();
        if warmup.pending || (mode != "fallback"
            && !images.iter().any(|i| assets.contains(&i.image))
            && !sprites.iter().any(|s| assets.contains(&s.image))) {
            return;
        }
        warmup.pending = true;
        let animation = mode.starts_with("animation-");
        commands.spawn(Screenshot::primary_window()).observe(
            move |shot: On<ScreenshotCaptured>, mut warmup: ResMut<Warmup>| {
                let rgb = shot.image.clone().try_into_dynamic().unwrap().to_rgb8();
                let bg = rgb.get_pixel(0, 0);
                // The upstream text can be visible several frames before either character.
                warmup.rendered = if animation {
                    [0, 400].into_iter().all(|x| {
                        (120..280).flat_map(|y| (x..x+400).map(move |x| (x,y)))
                            .filter(|&(x,y)| rgb.get_pixel(x,y) != bg).take(500).count() == 500
                    })
                } else {
                    rgb.pixels().filter(|p| *p != bg).take(500).count() == 500
                };
                warmup.pending = false;
            });
        return;
    }
    let tick = *frame;
    *frame += 1;
    let mode = std::env::args().nth(1).unwrap();
    let strip = mode.starts_with("sheet-") || mode.starts_with("animation-");
    *clock = TimeUpdateStrategy::ManualDuration(if strip {
        Duration::from_secs_f32(0.05)
    } else { Duration::from_millis(100) });
    if if strip { tick <= 20 } else { TICKS.contains(&tick) } {
        commands.spawn(Screenshot::primary_window()).observe(
            move |shot: On<ScreenshotCaptured>, mut done: ResMut<Captured>, mut exit: MessageWriter<AppExit>| {
                let rgb = shot.image.clone().try_into_dynamic().unwrap().to_rgb8();
                let mode = std::env::args().nth(1).unwrap();
                if mode.starts_with("ship-") || strip {
                    std::fs::write(format!("{mode}-{tick}.rgb"), rgb.as_raw()).unwrap();
                }
                if tick == 0 && mode.contains('-') {
                    std::fs::write(format!("{mode}.rgb"), rgb.as_raw()).unwrap();
                }
                let bg = rgb.get_pixel(0, 0);
                let mut sums = [0u32; 3];
                let (mut x0, mut y0, mut x1, mut y1, mut area) = (rgb.width(), rgb.height(), 0, 0, 0);
                for (x, y, p) in rgb.enumerate_pixels() {
                    if p.0.iter().zip(bg.0).any(|(a,b)| a.abs_diff(b) > 8) {
                        x0 = x0.min(x); y0 = y0.min(y);
                        x1 = x1.max(x+1); y1 = y1.max(y+1); area += 1;
                        for (sum, v) in sums.iter_mut().zip(p.0) { *sum += u32::from(v); }
                    }
                }
                assert!(area > 0 && x0 > 0 && y0 > 0 && x1 < rgb.width() && y1 < rgb.height(),
                        "{mode}: blank or clipped sprite at tick {tick}: {x0},{y0}..{x1},{y1}");
                let [r, g, b] = sums.map(|v| v / area);
                println!("PIXELS {tick} {} {} {} {} {area} {r} {g} {b}", x0+x1, y0+y1, x1-x0, y1-y0);
                done.0 += 1;
                if done.0 == (if strip {21} else {TICKS.len()}) { exit.write(AppExit::Success); }
            });
    }
}

fn main() {
    let mut app = App::new();
    let mode = std::env::args().nth(1).unwrap();
    if let Some(id) = mode.strip_prefix("flat:") {
        compare_flat::run(id);
        return;
    }
    if mode == "cursor-project" {
        println!("{}", sprites::starter("custom_cursor_image").unwrap());
        return;
    }
    let plugins = if mode.starts_with("sheet-") || mode.starts_with("animation-") {
        DefaultPlugins.set(ImagePlugin::default_nearest())
    } else { DefaultPlugins.build() };
    app.add_plugins(plugins.set(WindowPlugin {
        primary_window: Some(Window {
            resolution: (800, 400).into(), ..default()
        }), ..default()
    }).disable::<bevy::audio::AudioPlugin>())
        .init_resource::<Captured>()
        .init_resource::<Warmup>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
        .add_systems(Last, sample);
    if std::env::args().nth(1).unwrap().starts_with("ship-") {
        app.add_systems(PreUpdate, aim);
    }
    if mode.starts_with("animation-") {
        app.add_systems(PreUpdate, replay.after(bevy::input::InputSystems));
    }
    if mode == "sheet-upstream" {
        sheet::install(&mut app);
    } else if mode == "animation-upstream" {
        animation::install(&mut app);
    } else if mode == "ship-upstream" {
        ship::install(&mut app);
    } else if std::env::args().nth(1).unwrap() == "frame-upstream" {
        frame::install(&mut app);
    } else if std::env::args().nth(1).unwrap() == "alpha-upstream" {
        alpha::install(&mut app);
    } else if std::env::args().nth(1).unwrap() == "flip-upstream" {
        flip::install(&mut app);
    } else if std::env::args().nth(1).unwrap() == "bird-upstream" {
        bird::install(&mut app);
    } else if std::env::args().nth(1).unwrap() == "upstream" {
        app.add_systems(Startup, setup).add_systems(Update, sprite_movement);
    } else {
        app.add_plugins(bevy_sprite::plugin).add_systems(Startup, arcana);
    }
    app.run();
}
RS

cargo build --quiet --offline --manifest-path "$tmp/Cargo.toml"
unset WAYLAND_DISPLAY DISPLAY
export XDG_RUNTIME_DIR=$tmp XDG_CACHE_HOME=$tmp/cache XDG_SESSION_TYPE=x11 WINIT_UNIX_BACKEND=x11 WGPU_BACKEND=vulkan
for driver in /{run/opengl-driver,usr}/share/vulkan/icd.d/lvp_icd*.json; do
    if [[ -f $driver ]]; then export VK_DRIVER_FILES=$driver; break; fi
done
Xvfb -displayfd 3 -screen 0 1024x768x24 -nolisten tcp 3>"$tmp/display" >"$tmp/xlog" 2>&1 &
xpid=$!
for _ in {1..100}; do [[ -s $tmp/display ]] && break; sleep .05; done
[[ -s $tmp/display ]] || { cat "$tmp/xlog" >&2; echo "Xvfb failed to start" >&2; exit 1; }
DISPLAY=":$(cat "$tmp/display")"
if [[ ${1:-} == --cursor ]]; then
    cargo build --locked --offline -p arcana-player
    "$CARGO_TARGET_DIR/debug/arcana-compare-sprite" cursor-project >"$tmp/ops.json"
    DISPLAY="$DISPLAY" python3 -B checks/bevy-examples/compare-cursor.py \
        "$tmp" "$assets" "$CARGO_TARGET_DIR/debug/arcana-player"
    exit
fi
mkdir -p "$tmp/assets/branding"
mkdir -p "$tmp/assets/textures/simplespace"
cp "$assets/textures/simplespace/ship_C.png" "$tmp/assets/textures/simplespace/"
mkdir -p "$tmp/assets/${strip%/*}"
cp "$assets/$strip" "$tmp/assets/$strip"
cp "$assets/branding/"{icon,bevy_bird_dark}.png "$tmp/assets/branding/"
export DISPLAY BEVY_ASSET_ROOT=$tmp RUST_LOG=error
if [[ ${1:-} == --flat ]]; then
    cp "$assets/branding/banner.png" "$tmp/assets/branding/"
    cd "$tmp"
    for name in mesh2d mesh2d_vertex_color_texture mesh2d_alpha_mode mesh2d_arcs 2d_shapes; do
        for source in upstream arcana; do
            timeout 90 "$CARGO_TARGET_DIR/debug/arcana-compare-sprite" "flat:$name" "$source.rgb"
        done
        python3 - "$name" <<'PY'
import sys
ref, actual = (open(x+'.rgb','rb').read() for x in ('upstream','arcana'))
assert len(ref)==len(actual)==1200*400*3
count = sum(ref[i:i+3]!=ref[:3] for i in range(0,len(ref),3))
assert count > 500
delta = [abs(a-b) for a,b in zip(ref,actual) if a!=b]
print(sys.argv[1], count, "foreground,", len(delta), "different channels, max", max(delta,default=0))
assert len(delta) <= 200 and max(delta,default=0) <= 2
PY
    done
    exit
fi
cd "$tmp"
for mode in {sheet,animation}-{upstream,arcana} upstream arcana {bird,flip,frame,alpha,ship}-{upstream,arcana}; do
    timeout 90 "$CARGO_TARGET_DIR/debug/arcana-compare-sprite" "$mode" >"$tmp/$mode"
done
mkdir "$tmp/empty"
BEVY_ASSET_ROOT="$tmp/empty" timeout 90 "$CARGO_TARGET_DIR/debug/arcana-compare-sprite" fallback >"$tmp/fallback"

python3 - "$tmp" <<'PY'
import pathlib, sys
def samples(name):
    rows = {}
    for line in (pathlib.Path(sys.argv[1]) / name).read_text().splitlines():
        if line.startswith("PIXELS "):
            tick, x, y, width, height, area, r, g, b = map(int, line.split()[1:])
            rows[tick] = (x/2, y/2, width, height, area, (r, g, b))
    if len(rows) != 9:
        sys.exit(f"{name}: incomplete captures: {sorted(rows)}")
    return rows

for name in ("sheet", "animation"):
    def playfield(side, frame):
        # Compare both sprites, excluding the separate instruction label.
        rgb = pathlib.Path(f"{name}-{side}-{frame}.rgb").read_bytes()
        assert len(rgb) == 800 * 400 * 3
        return rgb[800*3*120:800*3*280]
    reference = [playfield("upstream", frame) for frame in range(21)]
    assert len(set(reference[:13])) >= 6 and reference[12] == reference[0], name
    if name == "animation":
        assert reference[13] == reference[12] == reference[14] != reference[15], name
        assert reference[18] != reference[4], name  # different left/right replay phases
    for frame, expected in enumerate(reference):
        actual = playfield("arcana", frame)
        assert actual == expected, (name, frame, sum(a!=b for a,b in zip(actual,expected)))
    print(f"{name}: 21 exact RGB playfields including wrap/replay")
up, arc, fallback = samples("upstream"), samples("arcana"), samples("fallback")
# The icon has asymmetric transparent margins. Report raw visible bounds
# centers, then compare displacements from each image's own initial center.
offset = tuple(arc[0][i] - up[0][i] for i in (0, 1))
print(f"Initial visible center offset (Arcana - upstream): {offset} px")
print("time     upstream center    Arcana center    displacement error (px)")
errors = []
for tick in sorted(up):
    a, b = up[tick], arc[tick]
    errors.append(max(abs(b[i] - a[i] - offset[i]) for i in (0, 1)))
    print(f"{tick/10:4.1f}s    {a[:2]!s:19} {b[:2]!s:16} {errors[-1]}")
for name, rows in [("Bevy icon", up), ("Arcana icon", arc), ("Arcana fallback", fallback)]:
    _, _, w, h, area, color = rows[0]
    print(f"{name}: {w}x{h} visible bounds, {area} pixels ({area/(w*h):.1%} filled), mean RGB {color}")
if fallback[0][:4] != (400, 200, 112, 64) or not (up[13][0] < up[14][0] > up[15][0]
                                  and up[41][0] > up[42][0] < up[43][0]):
    sys.exit("FAIL: incorrect Arcana origin or missing upstream reversals")
if max(errors) > 1:
    sys.exit("FAIL: rendered displacements differ by more than 1 px")
for tick, expected in up.items():
    actual = arc[tick]
    if expected[:4] != actual[:4] or abs(expected[4] - actual[4]) > expected[4] * .01:
        sys.exit(f"FAIL: icon geometry at tick {tick}: {actual} vs {expected}")
    if max(abs(a-b) for a,b in zip(expected[5],actual[5])) > 2:
        sys.exit(f"FAIL: mean RGB at tick {tick}: {actual} vs {expected}")
    for i in (0, 1):
        if fallback[tick][i] - fallback[0][i] != expected[i] - up[0][i]:
            sys.exit(f"FAIL: fallback trajectory at tick {tick}")
bird, static = samples("bird-upstream"), samples("bird-arcana")
for tick, expected in bird.items():
    if expected != bird[0] or expected[4] < 1000 or static.get(tick) != expected:
        sys.exit(f"FAIL: static sprite at tick {tick}: {static.get(tick)} vs {expected}")
print(f"Static sprite: {bird[0][2]}x{bird[0][3]}, foreground={bird[0][4]}")
flipped = samples("flip-upstream")
if flipped != samples("flip-arcana") or flipped[0][4] != bird[0][4]:
    sys.exit("FAIL: flipped sprite coverage differs")
raw = pathlib.Path("flip-upstream.rgb").read_bytes()
other = pathlib.Path("flip-arcana.rgb").read_bytes()
original = pathlib.Path("bird-upstream.rgb").read_bytes()
if original != pathlib.Path("bird-arcana.rgb").read_bytes():
    sys.exit("FAIL: static sprite RGB differs from upstream")
if not raw or raw == original or raw != other:
    sys.exit("FAIL: flipped sprite RGB differs from upstream")
print("Horizontal flip: exact upstream RGB")
directions = set()
max_changed = 0
for tick in samples("ship-upstream"):
    expected = pathlib.Path(f"ship-upstream-{tick}.rgb").read_bytes()
    actual = pathlib.Path(f"ship-arcana-{tick}.rgb").read_bytes()
    # Bevy's world Sprite and UI ImageNode rasterizers can differ by a
    # rounding unit on a handful of antialiased edge samples after rotation.
    assert len(expected) == len(actual) == 800 * 400 * 3
    changes = [abs(x-y) for x, y in zip(expected, actual) if x != y]
    if len(changes) > 4 or max(changes, default=0) > 1:
        sys.exit(f"FAIL: cursor aim differs at {tick}: {len(changes)} changed channels")
    max_changed = max(max_changed, len(changes))
    directions.add(expected)
if len(directions) != 4:
    sys.exit(f"FAIL: saw {len(directions)} distinct ship orientations instead of four")
print(f"Cursor aim: four orientations, at most {max_changed} channels differed by one per frame")
for mode in ("frame", "alpha"):
    target = pathlib.Path(mode + "-upstream.rgb").read_bytes()
    result = pathlib.Path(mode + "-arcana.rgb").read_bytes()
    ref = samples(mode + "-upstream")
    assert len(target) == len(result) == 800 * 400 * 3
    if mode == "frame" and ref[0][2:4] != (256, 256):
        sys.exit("FAIL: expected a centered 256px frame")
    if mode == "alpha" and ref[0][2] <= up[0][2] + 150:
        sys.exit("FAIL: missing overlapping layers")
    delta = [abs(a-b) for a,b in zip(target,result)]
    print(f"{mode}: {sum(d != 0 for d in delta)} differing channels, max delta {max(delta)}")
    if max(delta) or ref != samples(mode + "-arcana"):
        sys.exit(f"FAIL: {mode} rendered differently")
print("PASS: static sprite, icon bounds, coverage, mean RGB and both trajectories checked.")
PY
