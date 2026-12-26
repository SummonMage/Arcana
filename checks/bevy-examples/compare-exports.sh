#!/usr/bin/env bash
# Linux-only: run real player windows without connecting to the desktop.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
mode=${1:-software}
unset WAYLAND_DISPLAY DISPLAY
export CARGO_PROFILE_DEV_DEBUG=${CARGO_PROFILE_DEV_DEBUG:-0}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-3}

for path in /nix/store/*-xdotool-*/bin /nix/store/*-imagemagick-*/bin; do
    [[ -d $path ]] && PATH="$path:$PATH"
done
for tool in cargo xdotool import; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done
tmp=$(mktemp -d)
cleanup() {
    # The private D-Bus session may still be unmounting its document portal.
    # Never traverse an active FUSE mount when cleaning up the runtime dir.
    for _ in {1..40}; do
        if ! mountpoint -q "$tmp/run/doc" && ! mountpoint -q "$tmp/run/gvfs"; then
            rm -r --one-file-system -- "$tmp"
            return
        fi
        sleep 0.25
    done
    echo "Private session is still mounted; retained $tmp" >&2
}
trap cleanup EXIT
export CAPTURE_DIR=$tmp
cat > "$tmp/child" <<'CHILD'
set -euo pipefail
# Set the player path in the child: launching the private compositor can
# replace LD_LIBRARY_PATH in Nix wrapper environments.
if [[ -d /run/opengl-driver/lib ]]; then
    export LD_LIBRARY_PATH="/run/opengl-driver/lib:${LD_LIBRARY_PATH:-}"
fi
for lib in libxkbcommon-x11.so.0 libvulkan.so.1; do
    for path in /nix/store/*/lib/"$lib"; do
        if [[ -e $path ]]; then
            export LD_LIBRARY_PATH="${path%/*}:${LD_LIBRARY_PATH:-}"
            break
        fi
    done
done
if [[ $1 == software ]]; then
    Xvfb -screen 0 1280x800x24 -displayfd 3 -nolisten tcp 3>"$CAPTURE_DIR/display" &
else
    Xwayland -geometry 1280x800 -displayfd 3 -noreset -nolisten tcp 3>"$CAPTURE_DIR/display" &
fi
server=$!
trap 'kill "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true' EXIT
for _ in {1..100}; do
    kill -0 "$server"
    if [[ -s $CAPTURE_DIR/display ]]; then break; fi
    sleep 0.1
done
read -r display < "$CAPTURE_DIR/display"
[[ $display =~ ^[0-9]+$ ]]
export DISPLAY=:$display
unset WAYLAND_DISPLAY
xdotool getdisplaygeometry
cargo test --locked --offline -p arcana-player --test native_scene -- --include-ignored --nocapture --test-threads=1
touch "$CAPTURE_DIR/passed"
CHILD

case $mode in
    software) icd=lvp ;;
    radeon) icd=radeon ;;
    *) echo 'Usage: compare-exports.sh [software|radeon]' >&2; exit 2 ;;
esac
for dir in /run/opengl-driver/share/vulkan/icd.d /usr/share/vulkan/icd.d; do
    if [[ -f "$dir/${icd}_icd.x86_64.json" ]]; then
        export VK_DRIVER_FILES="$dir/${icd}_icd.x86_64.json"
        break
    fi
done
[[ -f ${VK_DRIVER_FILES:-} && ${VK_DRIVER_FILES##*/} == "$icd"_icd*.json ]] ||
    { echo "Missing $icd Vulkan ICD" >&2; exit 1; }
if [[ $mode == software ]]; then
    bash "$tmp/child" software
else
    export XDG_RUNTIME_DIR=$tmp/run XDG_CONFIG_HOME=$tmp/config XDG_DATA_HOME=$tmp/data
    mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
    # KWin can exit successfully even if its session client fails.
    dbus-run-session -- kwin_wayland --virtual --width 1440 --height 900 \
        --no-lockscreen --no-global-shortcuts --exit-with-session "bash $tmp/child radeon"
fi
test -f "$tmp/passed"
