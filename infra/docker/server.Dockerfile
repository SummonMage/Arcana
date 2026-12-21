# Arcana server image (phase 5/6).
#
# Same recipe as apps/server/Dockerfile, but the build context is the
# directory that contains BOTH `arcana/` and its sibling `mage/` checkout:
# the arcana workspace declares `mage-core = { path = "../mage/crates/mage-core" }`
# in its root Cargo.toml, so a context rooted at arcana alone cannot resolve
# that path dependency.
#
# The build runs fully offline: dependencies (including the ssh git
# dependency `foundry-mile`) are vendored into `arcana/vendor/` by
# infra/docker/build-server-image.sh, and the replacement config lives in
# `arcana/.cargo/config.toml` inside the context.
#
# Build via the script (recommended):
#   infra/docker/build-server-image.sh [tag]
# Or manually, from a staging root that contains arcana/ and mage/:
#   docker build -f arcana/infra/docker/server.Dockerfile -t arcana-server:dev .
FROM rust:1.95-slim-bookworm AS build
WORKDIR /ws
COPY mage/ ./mage/
COPY arcana/ ./arcana/
WORKDIR /ws/arcana
RUN cargo build --locked --release --offline -p arcana-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /ws/arcana/target/release/arcana-server /usr/local/bin/arcana-server
ENV ARCANA_BIND=0.0.0.0
EXPOSE 8080
ENTRYPOINT ["arcana-server"]
