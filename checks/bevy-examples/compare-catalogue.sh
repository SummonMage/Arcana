#!/usr/bin/env bash
# Private local corpus: no external player binary or remote service is needed.
set -euo pipefail
cd "$(dirname "$0")/../.."
corpus=$(mktemp -d "${TMPDIR:-/tmp}/arcana-catalogue.XXXXXXXX")
trap 'python3 -c "import shutil, sys; shutil.rmtree(sys.argv[1])" "$corpus"' EXIT
export ARCANA_TEST_BUNDLES="$corpus"
export WGPU_BACKEND=vulkan
export WINIT_UNIX_BACKEND=x11

cargo test --locked --offline -p arcana-studio example_starters_submit_catalogue \
    -- --nocapture --test-threads=1
test -f "$corpus/0/Cosmos/release.json"

# A single adapter, frozen virtual time, and fresh scene roots for each sample.
# Save differing frames by setting ARCANA_TEST_IMAGES to an existing directory.
cargo test --locked --offline -p arcana-runtime --features sky \
    --test example_pipeline_api -- --include-ignored --test-threads=1 --nocapture
