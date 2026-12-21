# Development shell for the Arcana workspace.
#
# Uses the standard nixpkgs Rust toolchain (no rust-overlay, so no git
# credential prompts). Provides the native libraries Bevy, wasmtime and the
# storage/inference adapters need at build and link time.
#
# Usage:
#   nix-shell            # enter the shell
#   nix-shell --run 'cargo build --workspace'
{ pkgs ? import <nixpkgs> { } }:

pkgs.mkShell {
  name = "arcana-dev";

  buildInputs = with pkgs; [
    # Rust toolchain
    rustc
    cargo
    clippy
    rustfmt
    rust-analyzer

    # Common build dependencies
    pkg-config
    openssl
    cacert

    # Bevy / winit audio + input + graphics on Linux
    alsa-lib
    udev
    libxkbcommon
    wayland
    libGL
    vulkan-loader

    # wasm host / tooling
    wasm-tools
    # wasm32 guest linking (rustc here has no bundled rust-lld)
    lld

    # utilities used by checks and scripts
    git
    curl
    jq
  ];

  env = {
    GIT_TERMINAL_PROMPT = "0";
    GIT_ASKPASS = "";
  };

  shellHook = ''
    # Keep cargo builds inside the workspace so nix-shell stays clean.
    # (Must be exported here, not in `env`: nix sets env values literally,
    # so "$PWD/target" would create a directory named "$PWD".)
    export CARGO_TARGET_DIR="$PWD/target"
    echo "arcana dev shell: $(rustc --version), $(cargo --version)"
  '';
}