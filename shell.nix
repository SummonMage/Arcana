# Development shell for the Arcana workspace.
#
# Uses the standard nixpkgs Rust toolchain (no rust-overlay, so no git
# credential prompts). Provides the native libraries Bevy, wasmtime and the
# storage/inference adapters need at build and link time, plus Studio's
# standalone Sculta CLI.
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
  system = pkgs.stdenv.hostPlatform.system;
  scultaVersion = "0.4.7";
  # Archive hashes checked against the upstream release's .sha256 files.
  scultaReleases = {
    aarch64-linux = {
      archive = "sculta-linux-aarch64-musl.tar.gz";
      sha256 = "214a9b47ebfdcca1d7e2f16b012c8f73300663c81f85b783384d12f1ae4e532d";
    };
    x86_64-linux = {
      archive = "sculta-linux-x86_64-musl.tar.gz";
      sha256 = "6372c368ff2fd2c5525d400ef1746ea8765617c0c0f701809933027d6d107f29";
    };
    aarch64-darwin = {
      archive = "sculta-macos-aarch64.tar.gz";
      sha256 = "5dad2c36edd2341759995ee164d1462e0f54d67aeedbf73d1cc2a4467e7ae554";
    };
    x86_64-darwin = {
      archive = "sculta-macos-x86_64.tar.gz";
      sha256 = "df10df3d161469af1540b35d14dcd3450871097845d17a4dda5904c4a93af9cc";
    };
  };
  scultaRelease = scultaReleases.${system} or (throw "No Sculta ${scultaVersion} release for ${system}");
  # Supply the unmodified upstream CLI for Studio to bundle at build time.
  # Do not install the accompanying MCP server.
  sculta = pkgs.runCommand "sculta-${scultaVersion}" {
    src = pkgs.fetchurl {
      url = "https://github.com/wrong-nebula/sculta/releases/download/v${scultaVersion}/${scultaRelease.archive}";
      inherit (scultaRelease) sha256;
    };
    preferLocalBuild = true;
    allowSubstitutes = false;
  } ''
    mkdir -p "$out/bin"
    tar -xOzf "$src" sculta > "$out/bin/sculta"
    chmod +x "$out/bin/sculta"
  '';

  # Supply the GPU runtime used by Studio's local Hunyuan checkpoint.
  # Extract only the native libraries; the wheels' Python code is not needed.
  hunyuanRuntime = pkgs.runCommand "arcana-onnxruntime-webgpu" {
    nativeBuildInputs = [ pkgs.unzip pkgs.autoPatchelfHook ];
    buildInputs = [ pkgs.stdenv.cc.cc.lib ];
    core = pkgs.fetchurl {
      url = "https://files.pythonhosted.org/packages/a3/81/55845186c20cba59f614991f4065dea148e48eeb9749893768c85ce64327/onnxruntime-1.32.0-cp312-cp312-manylinux_2_28_x86_64.whl";
      sha256 = "99e1074c4b2197accd5073052a465361be17b89c093b8ffb6e6bd8f986c52df8";
    };
    webgpu = pkgs.fetchurl {
      url = "https://files.pythonhosted.org/packages/98/57/656e7b4071d754674fc9f749bcd9dc0229efc685b084ca71932a34d7cad4/onnxruntime_ep_webgpu-0.6.0-py3-none-manylinux_2_28_x86_64.whl";
      sha256 = "791d991f2779ae23cdd273d4689413e798080cfa4b736012ec53da8cd14a7c79";
    };
  } ''
    mkdir -p "$out/lib"
    unzip -j "$core" 'onnxruntime/capi/libonnxruntime*.so*' -d "$out/lib"
    unzip -j "$webgpu" 'onnxruntime_ep_webgpu/libonnxruntime_providers_webgpu.so' -d "$out/lib"
    ln -s libonnxruntime.so.1.32.0 "$out/lib/libonnxruntime.so"
    mkdir -p "$out/share/licenses"
    unzip -j "$core" onnxruntime/LICENSE onnxruntime/ThirdPartyNotices.txt \
      -d "$out/share/licenses/onnxruntime"
    unzip -j "$webgpu" 'onnxruntime_ep_webgpu-*.dist-info/licenses/LICENSE' \
      'onnxruntime_ep_webgpu-*.dist-info/licenses/ThirdPartyNotices.txt' \
      -d "$out/share/licenses/webgpu"
    autoPatchelf "$out/lib"
  '';

  # winit and wgpu load these at runtime rather than linking them at build time.
  desktopRuntime = with pkgs; [
    dbus # Studio's native picker loads libdbus for the XDG desktop portal.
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

    # wasm host / tooling
    wasm-tools
    # wasm32 guest linking (rustc here has no bundled rust-lld)
    lld

    # utilities used by checks and scripts
    git
    curl
    jq
  ] ++ [ sculta ] ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (
    # Bevy / winit audio + input + graphics on Linux
    [ pkgs.alsa-lib pkgs.udev pkgs.zenity ] ++ desktopRuntime
  );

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
      export ARCANA_DESKTOP_LIBRARY_PATH="${pkgs.lib.makeLibraryPath desktopRuntime}"
      export LD_LIBRARY_PATH="$ARCANA_DESKTOP_LIBRARY_PATH''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    ''}
    ${pkgs.lib.optionalString (system == "x86_64-linux") ''
      if [ -z "''${ORT_DYLIB_PATH:-}" ]; then
        export ORT_DYLIB_PATH="${hunyuanRuntime}/lib/libonnxruntime.so"
        export ARCANA_ORT_WEBGPU_LIBRARY="''${ARCANA_ORT_WEBGPU_LIBRARY:-${hunyuanRuntime}/lib/libonnxruntime_providers_webgpu.so}"
      fi
    ''}
    echo "arcana dev shell: $(rustc --version), $(cargo --version)"
  '';
}