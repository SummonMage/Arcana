#!/usr/bin/env bash
# Usage: bash apps/studio/install-generators.sh [executable ...]
# With no arguments install every pinned worker. Never installs weights.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
lock="$here/generators.lock"
if (($# == 0)); then
    set -- $(awk 'NF == 3 && !/^#/ {print $1}' "$lock")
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
    if [[ -n ${ARCANA_PORT_SOURCES:-} ]]; then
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
