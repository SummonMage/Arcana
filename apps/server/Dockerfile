# Arcana local server image (phase 5/6).
#
# Multi-stage build: the server is pure Rust (axum + tokio), so the builder
# stage is a stock Rust image and the runtime stage is a small Debian base.
FROM rust:1.95-slim-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p arcana-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/arcana-server /usr/local/bin/arcana-server
EXPOSE 8080
ENTRYPOINT ["arcana-server"]