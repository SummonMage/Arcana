#!/usr/bin/env bash
# Compile the sibling examples' behavior systems, without their window runners.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
src=${BEVY_ROOT:-../bevy}/examples/showcase
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/src"
cp Cargo.lock "$tmp/"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$root/target}
cat >"$tmp/Cargo.toml" <<EOF
[package]
name = "arcana-showcase-check"
version = "0.1.0"
edition = "2024"
[dev-dependencies]
arcana-runtime = { path = "$root/crates/runtime", features = ["sky"] }
bevy = "=0.20.1"
bevy_ui = { version = "=0.20.1", features = ["ghost_nodes"] }
rand = "=0.10.5"
chacha20 = { version = "=0.10.2", features = ["rng"] }
EOF
# Extract complete items at the original indentation; fail if a function disappears.
python3 - "$src" "$tmp/src" <<'PY'
from pathlib import Path
import re, sys, textwrap
src, out = map(Path, sys.argv[1:])
items = {
    "alien_cake_addict": "Cell Player Bonus Game BOARD_SIZE_I BOARD_SIZE_J move_player",
    "breakout": "Ball Velocity Brick Collider BallCollided Score BALL_DIAMETER Collision check_for_collisions ball_collision",
    "contributors": "Contributor Velocity SharedRng GRAVITY SPRITE_SIZE gravity movement collisions",
    "desk_toy": "Pupil move_pupils",
    "game_menu": "GameState MenuState MenuButtonAction on_button_activate_update_states GameTimer game",
    "loading_screen": "LoadingState LoadingData PipelinesReady update_loading_data",
    "mines": "Tile MineField RevealResult",
}
for name, names in items.items():
    source = (src/f"{name}.rs").read_text()
    with (out/f"{name}.rs").open("w") as dst:
        for item in names.split():
            pattern = rf"^( *)(?:pub )?(?:fn|struct|enum|const) {item}\b"
            found = list(re.finditer(pattern, source, re.M))
            if len(found) != 1:
                sys.exit(f"{name}: expected one {item}, found {len(found)}")
            match = found[0]
            start = match.start()
            while start and source[:start].rstrip().splitlines()[-1].strip().startswith("#["):
                start = source.rfind("\n", 0, start-1) + 1
            end = source.index("\n", match.start())
            if not source[match.start():end].endswith(";"):
                end = source.index("\n" + match[1] + "}", end) + len(match[1]) + 2
            print(textwrap.dedent(source[start:end]), file=dst)
        for impl in re.finditer(r"^impl (?:MineField|std::ops::Index(?:Mut)?<IVec2> for MineField|Default for (?:SharedRng|LoadingData)) \{.*?^}", source, re.M|re.S):
            print(impl[0], file=dst)
PY
cp checks/bevy-examples/showcase.rs "$tmp/src/lib.rs"
cp checks/bevy-examples/ghost_nodes.rs "$tmp/src/ghost_nodes.rs"
printf '\nmod ghost_nodes;\n' >>"$tmp/src/lib.rs"
cargo test --lib --offline --manifest-path "$tmp/Cargo.toml" -- --test-threads=1
