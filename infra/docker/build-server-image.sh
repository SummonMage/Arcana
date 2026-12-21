#!/usr/bin/env bash
# Build the arcana-server container image (phase 5/6).
#
# Two constraints make a plain `docker build apps/server` impossible:
#
#   1. The arcana workspace declares a path dependency on the sibling mage
#      checkout (root Cargo.toml: `mage-core = { path = "../mage/crates/mage-core" }`),
#      so the build context must contain both arcana/ and ../mage/.
#   2. The build container has no network access to the ssh git dependency
#      (`foundry-mile` on git.cuemu.com), so dependencies must be vendored
#      first with the host cargo (which has the ssh keys).
#
# This script therefore stages arcana/ and ../mage/ into a temporary build
# root, runs `cargo vendor` there, writes the replacement config into
# arcana/.cargo/config.toml inside the context, and runs docker build with
# infra/docker/server.Dockerfile (fully offline).
#
# Usage:
#   infra/docker/build-server-image.sh [image-tag]
#
#   default tag: arcana-server:dev
set -euo pipefail

TAG="${1:-arcana-server:dev}"
ARCANA_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/arcana-server-build.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT

echo "==> Staging workspace into $STAGE"
mkdir -p "$STAGE/arcana" "$STAGE/mage"
rsync -a --exclude target --exclude .git --exclude node_modules \
  "$ARCANA_ROOT/" "$STAGE/arcana/"
rsync -a --exclude target --exclude .git "$ARCANA_ROOT/../mage/" "$STAGE/mage/"

echo "==> Vendoring dependencies (host cargo; ssh keys available here)"
cd "$STAGE/arcana"
mkdir -p .cargo
cargo vendor vendor >.cargo/config.toml

echo "==> docker build -t $TAG"
docker build -f "$ARCANA_ROOT/infra/docker/server.Dockerfile" -t "$TAG" "$STAGE"

echo "==> Built $TAG"
docker image inspect "$TAG" --format '    id={{.Id}} size={{.Size}}'
