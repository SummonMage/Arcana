#!/usr/bin/env bash
# Only run on a disposable archive of the exact generators.lock revision.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
name=$1
dir=$2
case "$name" in
    direct3d-v3-texture) name=direct3d-v3 ;;
    triposr|trellis-texture|qwen3-vl) exit 0 ;;
esac
git -C "$dir" apply "$here/$name.patch"
if [[ $name == triposf ]]; then exit 0; fi
helper=$dir/src/arcana_q4.rs
case "$name" in
    direct3d-v3)
        # This crate depends on candle-core but not candle-nn.
        sed '/^pub(crate) fn from_vb(/,/^}/d' "$here/arcana_q4.rs" > "$helper" ;;
    openmoss) sed 's/candle_core/candle/g' "$here/arcana_q4.rs" > "$helper" ;;
    *) cp "$here/arcana_q4.rs" "$helper" ;;
esac
if [[ ${ARCANA_Q4_ROCM:-0} == 1 && $name =~ ^(partcrafter|moss-soundeffect|dasheng-audiogen|direct3d-s2|direct3d-v3)$ ]]; then
    cp "$here/rocm.rs" "$dir/src/arcana_gemm.rs"
else
    cat > "$dir/src/arcana_gemm.rs" <<'RS'
use super::{QTensor, Result, Tensor};

pub(super) fn project(_: &std::sync::Arc<QTensor>, _: &Tensor) -> Result<Option<Tensor>> {
    if std::env::var_os("ARCANA_Q4_ROCM").as_deref() == Some("1".as_ref()) {
        return Err(super::Error::Msg("Worker not built for ROCm".into()));
    }
    Ok(None)
}
RS
fi
if [[ $name =~ ^(direct3d-s2|partcrafter|moss-soundeffect|direct3d-v3)$ ]]; then
    cp "$here/activations.rs" "$dir/src/activations.rs"
    printf '\n#[path = "activations.rs"]\nmod activations;\npub(crate) use activations::gelu;\n' >> "$helper"
    if [[ $name != direct3d-s2 ]]; then
        # Already pinned transitively in each archive. The overlays add the
        # corresponding direct dependency to the package's lock entry.
        printf '\n[dependencies.rayon]\nversion = "=1.12.0"\n' >> "$dir/Cargo.toml"
    fi
    cp "$here/direct3d_device.rs" "$dir/src/arcana_device.rs"
    if [[ ${ARCANA_Q4_VULKAN:-0} == 1 ]]; then
        cp "$here"/direct3d_{kernels.rs,attention.wgsl,project.wgsl} "$dir/src/"
        if [[ $name == direct3d-s2 ]]; then
            cp "$here"/direct3d_spatial.{rs,wgsl} "$dir/src/"
        fi
        # These archives already pin the same mage-inference revision.
        if [[ $name == direct3d-v3 ]]; then
            # Reuse the pinned worker's existing optional dependencies. Do
            # not enable its separate (non-Q4) Vulkan linear implementation.
            sed -i '/^\[features\]$/a default = ["arcana-vulkan"]\narcana-vulkan = ["mage-inference/vulkan", "dep:wgpu", "dep:pollster", "dep:bytemuck"]' "$dir/Cargo.toml"
        else
            cat >> "$dir/Cargo.toml" <<'TOML'

[dependencies.wgpu]
version = "30.0.2"
default-features = false
features = ["std", "vulkan", "wgsl"]
optional = true

[dependencies.pollster]
version = "0.4"
optional = true

[dependencies.bytemuck]
version = "1.25"
optional = true

[features]
default = ["arcana-vulkan"]
arcana-vulkan = ["mage-inference/vulkan", "dep:wgpu", "dep:pollster", "dep:bytemuck"]
TOML
        fi
        (cd "$dir" && cargo metadata --format-version 1 --filter-platform "$(rustc -vV | awk '/^host:/ {print $2}')" >/dev/null)
    elif [[ $name == direct3d-v3 ]]; then
        sed -i '/^\[features\]$/a arcana-vulkan = []' "$dir/Cargo.toml"
    else
        printf '\n[features]\narcana-vulkan = []\n' >> "$dir/Cargo.toml"
    fi
fi
if [[ $name == z-image ]]; then
    # Adapt only the exact DiT in Cargo.lock. Leave the registry untouched.
    source_file=$(cargo metadata --locked --format-version 1 --manifest-path "$dir/Cargo.toml" |
        python3 -c 'import json, pathlib, sys
pkg, = [p for p in json.load(sys.stdin)["packages"] if p["name"] == "candle-transformers" and p["version"] == "0.9.2"]
print(pathlib.Path(pkg["manifest_path"]).parent / "src/models/z_image/transformer.rs")')
    echo "70061a4b58a186a6ac6271f23d5a59ca597bccbdbdc056e47db3da29e1c3c5db  $source_file" | sha256sum --check
    sed -e 's/candle::/candle_core::/g' \
        -e 's/use crate::models::/use candle_transformers::models::/' \
        -e 's/use candle_nn::{linear, linear_no_bias, VarBuilder};/use candle_nn::VarBuilder;/' \
        -e 's/candle_nn::Linear/crate::arcana_q4::Linear/g' \
        -e 's/candle_nn::linear(/self::linear(/g' \
        -e 's/linear1.weight().dtype()/linear1.dtype()/' \
        "$source_file" > "$dir/src/transformer.rs"
    cat >> "$dir/src/transformer.rs" <<'RS'
fn linear(i: usize, o: usize, vb: VarBuilder) -> Result<crate::arcana_q4::Linear> {
    crate::arcana_q4::from_vb(i, o, vb, true)
}
fn linear_no_bias(i: usize, o: usize, vb: VarBuilder) -> Result<crate::arcana_q4::Linear> {
    crate::arcana_q4::from_vb(i, o, vb, false)
}
RS
fi
