# Arcana local server image (phase 5/6).
#
# Use the staged, vendored context described in infra/docker/build-server-image.sh.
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