# Development shell for the Arcana workspace.
#
# Uses the standard nixpkgs Rust toolchain (no rust-overlay, so no git
# credential prompts). Provides the native libraries Bevy, wasmtime and the
# storage/inference adapters need at build and link time.
#
# Usage:
#   nix-shell            # enter the shell
#   nix-shell --run 'cargo build --workspace'
{ pkgs ? import (builtins.fetchTarball {
    # Bevy 0.20 needs Rust >= 1.97.1; this snapshot provides Rust 1.99.1.
    url = "https://releases.nixos.org/nixos/unstable/nixos-27.05pre1143916.23bf3288d87f/nixexprs.tar.xz";
    sha256 = "1nxm48dj89igdk4zayx0p2b2g0narhk0028gqjcjaqf99cndr8dx";
  }) { }
}:

let
  # winit and wgpu load these at runtime rather than linking them at build time.
  desktopRuntime = with pkgs; [
    libx11
    libxcursor
    libxi
    libxrandr
    libxkbcommon
    wayland
    libGL
    vulkan-loader
  ];
in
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

    # wasm host / tooling
    wasm-tools
    # wasm32 guest linking (rustc here has no bundled rust-lld)
    lld

    # utilities used by checks and scripts
    git
    curl
    jq
  ] ++ desktopRuntime;

  env = {
    GIT_TERMINAL_PROMPT = "0";
    GIT_ASKPASS = "";
  };

  shellHook = ''
    # Keep cargo builds inside the workspace so nix-shell stays clean.
    # (Must be exported here, not in `env`: nix sets env values literally,
    # so "$PWD/target" would create a directory named "$PWD".)
    export CARGO_TARGET_DIR="$PWD/target"
    ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
      export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath desktopRuntime}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    ''}
    echo "arcana dev shell: $(rustc --version), $(cargo --version)"
  '';
}