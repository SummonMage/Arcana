# Benchmark workload guest

`workloads.wasm` is built from the same Rust gameplay rules as the native
benchmark. Build from the workspace root with the Wasm target and LLD installed
(both are available in `nix-shell`):

```sh
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_LINKER=wasm-ld \
  cargo rustc --locked --offline --lib --crate-type cdylib -p arcana-gameplay-bench \
    --release --target wasm32-unknown-unknown
install -m 644 target/wasm32-unknown-unknown/release/arcana_gameplay_bench.wasm \
  crates/gameplay-bench/fixtures/workloads.wasm
cargo test --locked --offline -p arcana-gameplay-bench
```
