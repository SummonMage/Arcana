#!/usr/bin/env bash
# Usage: bash apps/studio/install-generators.sh [executable ...]
# With no arguments install every pinned worker. Never installs weights.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
lock="$here/generators.lock"
scratch=$(mktemp -d)
trap 'rm -r -- "$scratch"' EXIT
if (($# == 0)); then
    mapfile -t workers < <(awk 'NF == 3 && !/^#/ {print $1}' "$lock")
    set -- "${workers[@]}"
fi
for name in "$@"; do
    line=$(awk -v name="$name" '$1 == name && !/^#/ {print}' "$lock")
    read -r bin repo rev <<< "$line"
    if [[ $bin != "$name" || ! $rev =~ ^[0-9a-f]{40}$ ]]; then
        echo "Unknown worker or invalid pin: $name" >&2
        exit 2
    fi
    root="${CARGO_HOME:-$HOME/.cargo}/arcana/$rev"
    args=(--locked --root "$root" --bin "$bin")
    overlay=$name
    if [[ $name == direct3d-v3-texture ]]; then overlay=direct3d-v3; fi
    if [[ -f $here/q4/$overlay.patch ]]; then
        # Never overwrite the original dense binary under the same pin.
        src=$(mktemp -d "$scratch/worker.XXXXXX")
        profile=mixed-q4-v1
        case "$name" in
            partcrafter|dasheng-audiogen|moss-soundeffect|direct3d-s2|direct3d-v3-texture)
                if [[ ${ARCANA_Q4_ROCM:-0} == 1 ]]; then profile=mixed-q4-rocm-v1; fi ;;
        esac
        if [[ $name =~ ^(partcrafter|moss-soundeffect|direct3d-s2|direct3d-v3-texture)$ && ${ARCANA_Q4_VULKAN:-0} == 1 ]]; then
            profile=${profile%-v1}-vulkan-v1
        fi
        args=(--locked --force --root "$root/$profile" --bin "$bin" --path "$src"
              --profile "${ARCANA_PORT_PROFILE:-release}")
        if [[ -n ${ARCANA_PORT_SOURCES:-} ]]; then
            git -C "$ARCANA_PORT_SOURCES/$repo" archive "$rev" | tar -x -C "$src"
            args+=(--target-dir "${CARGO_TARGET_DIR:-$ARCANA_PORT_SOURCES/$repo/target/arcana-mixed-q4}")
        else
            git init -q "$src"
            git -C "$src" fetch --depth=1 "https://github.com/SummonMage/$repo.git" "$rev"
            git -C "$src" checkout --quiet --detach "$rev"
        fi
        bash "$here/q4/prepare.sh" "$name" "$src"
    elif [[ -n ${ARCANA_PORT_SOURCES:-} ]]; then
        # Local builds use the exact same revisions as Git installs.
        src=$ARCANA_PORT_SOURCES/$repo
        if [[ $(git -C "$src" rev-parse HEAD) != "$rev" || -n $(git -C "$src" status --porcelain) ]]; then
            echo "Expected a clean $repo checkout at $rev" >&2
            exit 1
        fi
        args+=(--path "$src" --target-dir "$src/target")
    else
        args+=(--git "https://github.com/SummonMage/$repo.git" --rev "$rev")
    fi
    if [[ ${ARCANA_PORT_PROFILE:-release} == dev ]]; then
        args+=(--debug)
    fi
    cargo install "${args[@]}"
done
