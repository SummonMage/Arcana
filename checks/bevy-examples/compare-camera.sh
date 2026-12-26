#!/usr/bin/env bash
# Compare upstream camera systems to Studio starters running the player rigs.
# No renderer, display, input devices or real-time clock required.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
examples=${1:-../bevy}/examples/camera
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/src"
cp Cargo.lock "$tmp/"
cat >"$tmp/Cargo.toml" <<EOF
[package]
name = "arcana-compare-camera"
version = "0.1.0"
edition = "2021"
[dependencies]
bevy = "=0.20.1"
serde_json = "1"
arcana-project = { path = "$root/crates/project" }
arcana-runtime = { path = "$root/crates/runtime", features = ["sky"] }
EOF

# Keep each example's own setup, settings and update registration. Only replace
# the app/runner and omit the UI and unrelated Fox asset load.
for example in camera_orbit projection_zoom; do
    sed -e 's/^fn main() {/pub fn install(app: \&mut App) {/' \
        -e 's/^    App::new()$/    app/' \
        -e '/^        \.add_plugins(DefaultPlugins)$/d' \
        -e 's/(setup, instructions)/setup/' \
        -e 's/^        \.run();$/        ;/' \
        -e '/^fn instructions(/,/^}/d' \
        -e '/^    asset_server: Res<AssetServer>,/d' \
        -e '/^        WorldAssetRoot(/,/^        ),$/d' \
        "$examples/$example.rs" >"$tmp/src/$example.rs"
done
cp checks/bevy-examples/compare-camera.rs "$tmp/src/main.rs"
# scenes::starter also uses its parent module's lab helper for many_lights.
sed -n '/^use serde_json::/p; /^fn lab(/,/^}/p' \
    apps/studio/src/windowed/bevy_examples.rs >>"$tmp/src/main.rs"
cp apps/studio/src/windowed/bevy_examples/scenes.rs "$tmp/src/scenes.rs"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$root/target"}
export CARGO_PROFILE_DEV_DEBUG=${CARGO_PROFILE_DEV_DEBUG:-0}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
cargo run --offline --quiet --manifest-path "$tmp/Cargo.toml"
