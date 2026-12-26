#!/usr/bin/env bash
# Run the sibling Bevy library examples in temporary, headless host packages.
set -euo pipefail
cd "$(dirname "$0")/../.."
checkout=${1:-${BEVY_ROOT:-../bevy}}
src=$checkout/examples
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
CARGO_TARGET_DIR="$(realpath -m "${CARGO_TARGET_DIR:-$PWD/target}")"
export CARGO_TARGET_DIR
export CARGO_PROFILE_DEV_DEBUG=${CARGO_PROFILE_DEV_DEBUG:-0} CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}

delayed=$tmp/no_std_library
static=$tmp/auto_register_static
mkdir -p "$delayed/src" "$static/src/bin"
cp Cargo.lock "$delayed/"
cp Cargo.lock "$static/"

# Keep the library and Bevy free of std. Only the executable uses the host's
# standard library. 0.20.1 disallows exclusive observers. Queue the same
# world mutation, capturing the event's IDs while the observer is running.
sed -e '/^fn unwrap</,$ {
    s/world: \&mut World) {/mut commands: Commands) {\
    let (entity, observer) = (event.event_target(), event.observer());\
    commands.queue(move |world: \&mut World| {/
    s/get_entity_mut(event\.event_target())/get_entity_mut(entity)/
    s/world\.despawn(event\.observer());/world.despawn(observer);\
    });/
}' \
    "$src/no_std/library/src/lib.rs" >"$delayed/src/lib.rs"
cat >"$delayed/Cargo.toml" <<'EOF'
[package]
name = "no_std_library"
version = "0.1.0"
edition = "2024"
[features]
std = ["bevy/std"]
[dependencies]
bevy = { version = "=0.20.1", default-features = false, features = ["libm", "critical-section"] }
EOF
cat >"$delayed/src/main.rs" <<'RS'
use bevy::prelude::*;
use no_std_library::{DelayedComponentPlugin, EntityCommandsExt};
use std::time::Duration;

#[derive(Component)]
struct Delivered(u32);

fn main() {
    let mut app = App::new();
    app.add_plugins(DelayedComponentPlugin).init_resource::<Time>();
    let step = Duration::from_millis(10);
    let direct = app.world_mut().spawn_empty().insert_delayed(Delivered(1), step).id();
    let queued = app.world_mut().commands().spawn_empty().insert_delayed(Delivered(2), step * 2).id();
    app.world_mut().flush();
    for tick in 0..=3 {
        if tick > 0 {
            app.world_mut().resource_mut::<Time>().advance_by(step);
        }
        app.update();
        for (id, delay) in [(direct, 1), (queued, 2)] {
            let value = app.world().get::<Delivered>(id).map(|v| v.0);
            assert_eq!(value, (tick == delay).then_some(delay));
            app.world_mut().entity_mut(id).remove::<Delivered>();
        }
    }
}
RS
(cd "$delayed" && cargo run --offline --quiet)
echo 'library-check ok no_std_library'

# Use App's one-update runner instead of DefaultPlugins and expose the two
# startup diagnostics on stdout. Leave the separate registration bin intact.
sed -e '/\.add_plugins(DefaultPlugins)/d' -e 's/info!(/println!(/g' \
    "$src/reflection/auto_register_static/src/lib.rs" >"$static/src/lib.rs"
cp "$src/reflection/auto_register_static/src/bin/main.rs" "$static/src/bin/"
cat >"$static/Cargo.toml" <<'EOF'
[package]
name = "auto_register_static"
version = "0.0.0"
edition = "2024"
[dependencies]
bevy = { version = "=0.20.1", default-features = false, features = ["std", "reflect_auto_register_static"] }
EOF
# The derive and loader macros communicate via a cwd-relative target/ directory,
# independent of Cargo's shared build target. Run both in the fresh package.
(cd "$static" && BEVY_REFLECT_AUTO_REGISTER_STATIC=1 cargo run --offline --quiet --bin main) \
    >"$static/output"
# shellcheck disable=SC2016
grep -Fqx 'Is `Struct` registered? true' "$static/output"
grep -Fq 'auto_register_static::private::very_private::PrivateStruct' "$static/output"
echo 'library-check ok auto_register_static'
echo 'library-check ok auto_register_static:main'

# Use the actual matcher and inventory, not an imitation on the older pin.
rustc --edition=2024 --crate-type rlib --crate-name bevy_fuzzy \
    "$checkout/crates/bevy_fuzzy/src/lib.rs" -o "$tmp/libbevy_fuzzy.rlib"
sed -n '/^const ITEMS: /,/^];/p' "$src/usage/fuzzy_search.rs" > "$tmp/search.rs"
cat >> "$tmp/search.rs" <<'RS'
fn search(query: &str) -> Vec<&'static str> {
    bevy_fuzzy::FuzzyPattern::new(query).rank(ITEMS, |item| *item)
        .into_iter().map(|hit| ITEMS[hit.index]).collect()
}
fn main() {
    assert_eq!(search("  "), ITEMS);
    assert_eq!(search("sIL Sw"), ["Silver Sword"]);
    assert_eq!(search("iron sh"), ["Iron Shield"]);
    assert_eq!(search("mana potion"), ["Mana Potion", "Greater Mana Potion"]);
    assert!(search("wolf").is_empty());
}
RS
rustc --edition=2024 --extern "bevy_fuzzy=$tmp/libbevy_fuzzy.rlib" \
    "$tmp/search.rs" -o "$tmp/search"
"$tmp/search"
echo 'library-check ok fuzzy_search'
