// Installed into the pinned worker, not linked into Studio. A worker handles
// one request; never share a projection across different checkpoint tensors.
#![allow(dead_code)]

use candle_core::quantized::{GgmlDType, QMatMul, QTensor};
use candle_core::{DType, Error, Module, Result, Tensor, TensorId};
use std::collections::HashMap;
use std::sync::{Mutex, Once, OnceLock};

// The installer selects the GEMM implementation in the disposable worker.
#[path = "arcana_gemm.rs"]
mod gemm;

#[derive(Clone, Debug)]
pub(crate) struct Linear {
    op: QMatMul,
    bias: Option<Tensor>,
    dtype: DType,
}

impl Linear {
    pub(crate) fn new(weight: &Tensor, bias: Option<Tensor>) -> Result<Self> {
        Ok(Self {
            op: pack(weight, enabled())?,
            bias,
            dtype: weight.dtype(),
        })
    }

    pub(crate) fn is_packed(&self) -> bool {
        matches!(self.op, QMatMul::QTensor(_))
    }

    pub(crate) fn dtype(&self) -> DType {
        self.dtype
    }
}

fn enabled() -> bool {
    std::env::var_os("ARCANA_GENERATOR_Q4").as_deref() == Some("1".as_ref())
}

fn pack(weight: &Tensor, quantize: bool) -> Result<QMatMul> {
    let (rows, cols) = weight.dims2()?;
    if !quantize || !weight.device().is_cpu() || cols % 32 != 0 || cols < 32 || rows < 32 {
        return Ok(QMatMul::Tensor(weight.clone()));
    }
    let format = if cols % 256 == 0 {
        GgmlDType::Q4K
    } else {
        GgmlDType::Q4_0
    };
    let w = weight.to_dtype(DType::F32)?.contiguous()?;
    Ok(QMatMul::QTensor(QTensor::quantize(&w, format)?.into()))
}

impl Module for Linear {
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let mut shape = x.dims().to_vec();
        let last = shape
            .last_mut()
            .ok_or_else(|| candle_core::Error::Msg("scalar input".into()))?;
        let flat = x.contiguous()?.reshape(((), *last))?;
        let y = match &self.op {
            QMatMul::QTensor(w) => {
                // Large prefills reuse a matrix across many tokens. Decode it
                // once for blocked GEMM, with at most 64 MiB of temporary
                // host weights. The optional ROCm backend bounds its own cache.
                let gemm = flat.dim(0)? >= 64
                    && w.shape().elem_count() <= 16 * 1024 * 1024
                    && std::env::var_os("ARCANA_Q4_PACKED_ONLY").is_none();
                let input = flat.to_dtype(DType::F32)?;
                let accelerated = if gemm {
                    gemm::project(w, &input)?
                } else {
                    None
                };
                let on_gpu = accelerated.is_some();
                let y = if let Some(y) = accelerated {
                    y
                } else if gemm {
                    let decoded = w.dequantize(flat.device())?;
                    input.matmul(&decoded.t()?)?
                } else {
                    self.op.forward(&input)?
                };
                static REPORT: Once = Once::new();
                REPORT.call_once(|| {
                    let kernel = if on_gpu {
                        "decoded GEMM ROCm"
                    } else if gemm {
                        "decoded GEMM CPU"
                    } else {
                        "packed CPU"
                    };
                    eprintln!(
                        "Arcana {kernel} {:?} projection executed: {:?}",
                        w.dtype(),
                        w.shape()
                    )
                });
                y.to_dtype(x.dtype())?
            }
            _ => self.op.forward(&flat)?,
        };
        *last = y.dim(1)?;
        let y = y.reshape(shape)?;
        match &self.bias {
            Some(b) => y.broadcast_add(b),
            None => Ok(y),
        }
    }
}

// For workers that instantiate modules once, retain only packed weights.
pub(crate) fn from_vb(
    input: usize,
    output: usize,
    vb: candle_nn::VarBuilder,
    bias: bool,
) -> Result<Linear> {
    let layer = candle_nn::linear_b(input, output, bias, vb)?;
    Linear::new(layer.weight(), layer.bias().cloned())
}

// Streaming workers already manage the lifetime of dense tensors. Bound the
// additional cache and key it by tensor identity, not a possibly reused name.
#[derive(Default)]
struct Cache {
    bytes: usize,
    entries: HashMap<TensorId, QMatMul>,
}

pub(crate) fn linear(
    name: &str,
    x: &Tensor,
    weight: &Tensor,
    bias: Option<&Tensor>,
) -> Result<Tensor> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let op = if enabled() && !name.is_empty() {
        let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
        if let Some(op) = cache.entries.get(&weight.id()) {
            op.clone()
        } else {
            let op = pack(weight, true)?;
            if let QMatMul::QTensor(w) = &op {
                const LIMIT: usize = 512 * 1024 * 1024;
                let size = w.storage_size_in_bytes();
                if size <= LIMIT {
                    if cache.bytes + size > LIMIT {
                        cache.entries.clear();
                        cache.bytes = 0;
                    }
                    cache.bytes += size;
                    cache.entries.insert(weight.id(), op.clone());
                }
            }
            op
        }
    } else {
        pack(weight, enabled())?
    };
    Linear {
        op,
        bias: bias.cloned(),
        dtype: weight.dtype(),
    }
    .forward(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_core::Device;

    #[test]
    fn large_batch_matches_decoded_quantized_weights() -> Result<()> {
        for width in [64, 256] {
            let w = Tensor::arange(0f32, (32 * width) as f32, &Device::Cpu)?
                .sin()?
                .reshape((32, width))?;
            let layer = Linear {
                op: pack(&w, true)?,
                bias: None,
                dtype: w.dtype(),
            };
            let QMatMul::QTensor(q) = &layer.op else {
                panic!("expected quantization");
            };
            let x = Tensor::ones((2, 32, width), DType::F32, &Device::Cpu)?;
            let expected = x
                .reshape((64, width))?
                .matmul(&q.dequantize(&Device::Cpu)?.t()?)?;
            let y = layer.forward(&x)?;
            assert_eq!(y.dims(), &[2, 32, 32]);
            let error = (y.reshape((64, 32))? - expected)?.abs()?.max_all()?;
            assert!(error.to_scalar::<f32>()? < 1e-4);
        }
        Ok(())
    }

    #[test]
    fn packed_projection_preserves_batch_bias_and_tracks_dense() -> Result<()> {
        for width in [64, 256] {
            let w = Tensor::arange(0f32, (32 * width) as f32, &Device::Cpu)?
                .cos()?
                .reshape((32, width))?;
            let x = Tensor::arange(0f32, (6 * width) as f32, &Device::Cpu)?
                .sin()?
                .reshape((2, 3, width))?;
            let bias = Tensor::ones(32, DType::F32, &Device::Cpu)?;
            let layer = Linear {
                op: pack(&w, true)?,
                bias: Some(bias.clone()),
                dtype: w.dtype(),
            };
            assert!(matches!(layer.op, QMatMul::QTensor(_)));
            let y = layer.forward(&x)?;
            assert_eq!(y.dims(), &[2, 3, 32]);
            let reference = x
                .reshape((6, width))?
                .matmul(&w.t()?)?
                .broadcast_add(&bias)?;
            let error = (y.reshape((6, 32))? - &reference)?
                .sqr()?
                .sum_all()?
                .to_scalar::<f32>()?;
            let signal = reference.sqr()?.sum_all()?.to_scalar::<f32>()?;
            assert!(
                error / signal < 0.01,
                "relative squared error: {}",
                error / signal
            );
        }
        Ok(())
    }
}
