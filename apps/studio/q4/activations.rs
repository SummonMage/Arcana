//! Large inference-only MLPs. Keep each checkpoint's original Candle nonlinearity.
use candle_core::op::{Gelu, GeluErf, UnaryOpT};
use candle_core::{DType, Result, Storage, Tensor};
use rayon::prelude::*;

pub(crate) fn gelu<const ERF: bool>(x: Tensor) -> Result<Tensor> {
    let fallback = || if ERF { x.gelu_erf() } else { x.gelu() };
    if x.elem_count() < 131_072 || x.dtype() != DType::F32 || !x.is_contiguous() || x.is_variable()
    {
        return fallback();
    }
    let (storage, layout) = x.storage_and_layout();
    let (Storage::Cpu(cpu), Some((start, end))) = (&*storage, layout.contiguous_offsets()) else {
        drop(storage);
        return fallback();
    };
    let values = &cpu.as_slice::<f32>()?[start..end];
    let result = values
        .par_iter()
        .with_min_len(16_384)
        .map(|&v| if ERF { GeluErf::f32(v) } else { Gelu::f32(v) })
        .collect::<Vec<_>>();
    Tensor::from_vec(result, x.shape(), x.device())
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_core::Device;

    #[test]
    fn parallel_mlp_preserves_both_candle_activations() -> Result<()> {
        let n = 257 * 1024;
        let values: Vec<_> = (0..n).map(|i| (i % 4096) as f32 / 128.0 - 16.0).collect();
        let x = Tensor::from_vec(values, (257, 1024), &Device::Cpu)?.narrow(0, 1, 256)?;
        for input in [x.clone(), x.t()?, x.narrow(0, 0, 1)?] {
            for (expected, actual) in [
                (input.gelu_erf()?, gelu::<true>(input.clone())?),
                (input.gelu()?, gelu::<false>(input.clone())?),
            ] {
                assert_eq!(actual.shape(), expected.shape());
                assert_eq!(actual.to_vec2::<f32>()?, expected.to_vec2::<f32>()?);
            }
        }
        Ok(())
    }
}
