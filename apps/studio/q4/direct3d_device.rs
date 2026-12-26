//! Opt-in Direct3D-S2 backend. One process owns one inference request.
use anyhow::Result;
use candle_core::Tensor;

#[cfg(not(feature = "arcana-vulkan"))]
pub(super) fn attention(_: &Tensor, _: &Tensor, _: &Tensor, _: usize) -> Result<Option<Tensor>> {
    Ok(None)
}

#[cfg(not(feature = "arcana-vulkan"))]
pub(super) fn project(_: &Tensor, _: &Tensor) -> Result<Option<Tensor>> {
    anyhow::ensure!(std::env::var_os("ARCANA_Q4_VULKAN").as_deref() != Some("1".as_ref()),
        "This worker lacks Vulkan support. Reinstall direct3d-s2 with ARCANA_Q4_VULKAN=1.");
    Ok(None)
}

#[cfg(feature = "arcana-vulkan")]
pub(super) use device::{attention, project};
#[cfg(feature = "arcana-vulkan")]
#[allow(unused_imports)]
pub(super) use device::window_attention;

#[cfg(feature = "arcana-vulkan")]
#[path = "direct3d_kernels.rs"]
mod kernels;

#[cfg(feature = "arcana-vulkan")]
#[allow(dead_code)] // Only the S2 overlay uses sparse three-branch attention.
pub(super) fn spatial_dispatch(
    shader: &'static str,
    count: usize,
    q: &[f32],
    k: &[f32],
    v: &[f32],
    compressed: &[f32],
    gates: &[f32],
    table: &[u32],
) -> Result<Vec<f32>> {
    use bytemuck::cast_slice;
    use std::sync::OnceLock;
    static PIPELINE: OnceLock<wgpu::ComputePipeline> = OnceLock::new();
    let gpu = device::gpu()?.ok_or_else(|| anyhow::anyhow!("S2 Vulkan is disabled"))?;
    let limits = gpu.device().limits();
    // Split queries only. Group offsets and every key index remain global.
    let batch = (limits.max_storage_buffer_binding_size as usize / (1024 * 4))
        .min(limits.max_compute_workgroups_per_dimension as usize * 2);
    anyhow::ensure!(batch > 0, "cannot fit a spatial query row");
    let mut output = Vec::with_capacity(q.len());
    for start in (0..q.len() / 1024).step_by(batch) {
        let end = (start + batch).min(q.len() / 1024);
        let rows = u32::try_from(end - start)?;
        let chunk = kernels::run(
            gpu,
            shader,
            &PIPELINE,
            [rows, count as u32, u32::try_from(start)?, 0],
            &[
                cast_slice(&q[start * 1024..end * 1024]),
                cast_slice(k),
                cast_slice(v),
                cast_slice(&compressed[start * 1024..end * 1024]),
                cast_slice(&gates[start * 3..end * 3]),
                cast_slice(table),
            ],
            [rows.div_ceil(2), 1],
            (end - start) * 1024,
        )?;
        output.extend(chunk);
    }
    Ok(output)
}

#[cfg(feature = "arcana-vulkan")]
mod device {
    use super::*;
    use candle_core::TensorId;
    use candle_core::quantized::{GgmlDType, QTensor};
    use mage_inference::{attention::AttentionShape, gpu::Vulkan, q4::Matrix};
    use std::collections::HashMap;
    use std::sync::{Mutex, Once, OnceLock};

    pub(super) fn gpu() -> Result<Option<&'static Vulkan>> {
        if std::env::var_os("ARCANA_GENERATOR_Q4").as_deref() != Some("1".as_ref())
            || std::env::var_os("ARCANA_Q4_VULKAN").as_deref() != Some("1".as_ref())
        {
            return Ok(None);
        }
        static GPU: OnceLock<Result<Vulkan, String>> = OnceLock::new();
        match GPU.get_or_init(|| Vulkan::open(None, false).map_err(|e| e.to_string())) {
            Ok(gpu) => Ok(Some(gpu)),
            Err(message) => anyhow::bail!("opening Q4 Vulkan device: {message}"),
        }
    }

    pub(crate) fn attention(q: &Tensor, k: &Tensor, v: &Tensor, heads: usize) -> Result<Option<Tensor>> {
        attention_limited(q, k, v, heads, usize::MAX, &[])
    }

    // V3's sparse tokens are already grouped and sorted by window. Submit all
    // groups together, with one exclusive key interval per query (no padding).
    #[allow(dead_code)]
    pub(crate) fn window_attention(q: &Tensor, k: &Tensor, v: &Tensor, heads: usize, sizes: &[usize]) -> Result<Option<Tensor>> {
        let (rows, cols) = q.dims2()?;
        anyhow::ensure!(heads != 0 && cols == heads * 96 && rows == k.dim(0)?, "invalid V3 window shape");
        let mut ranges = Vec::with_capacity(rows);
        for &len in sizes {
            let start = ranges.len();
            anyhow::ensure!(len > 0 && len <= rows - start, "invalid V3 window length");
            let end = start + len;
            ranges.resize(end, [start as u32, u32::try_from(end)?]);
        }
        anyhow::ensure!(ranges.len() == rows && rows > 0, "incomplete V3 windows");
        attention_limited(q, k, v, heads, usize::MAX, &ranges)
    }

    fn attention_limited(q: &Tensor, k: &Tensor, v: &Tensor, heads: usize, limit: usize, ranges: &[[u32; 2]]) -> Result<Option<Tensor>> {
        let Some(gpu) = gpu()? else { return Ok(None) };
        let (n, c) = q.dims2()?;
        if n > 0 && heads > 0 && [32, 64, 96, 128].iter().any(|width| c == heads * width) && k.dim(0)? > 0 {
            static PIPELINE: OnceLock<wgpu::ComputePipeline> = OnceLock::new();
            static WIDE: OnceLock<wgpu::ComputePipeline> = OnceLock::new();
            static REPORT: Once = Once::new();
            const SHADER: &str = include_str!("direct3d_attention.wgsl");
            static WIDE_SHADER: OnceLock<String> = OnceLock::new();
            static MEDIUM: OnceLock<wgpu::ComputePipeline> = OnceLock::new();
            static MEDIUM_SHADER: OnceLock<String> = OnceLock::new();
            let (shader, pipeline) = if c == heads * 32 {
                static SMALL: OnceLock<wgpu::ComputePipeline> = OnceLock::new();
                static SMALL_SHADER: OnceLock<String> = OnceLock::new();
                let small = SMALL_SHADER.get_or_init(|| SHADER.replace("WIDTH: u32 = 16u", "WIDTH: u32 = 8u"));
                (small.as_str(), &SMALL)
            } else if c == heads * 128 {
                let wide = WIDE_SHADER.get_or_init(|| SHADER.replace("WIDTH: u32 = 16u", "WIDTH: u32 = 32u"));
                (wide.as_str(), &WIDE)
            } else if c == heads * 96 {
                let medium = MEDIUM_SHADER.get_or_init(|| SHADER.replace("WIDTH: u32 = 16u", "WIDTH: u32 = 24u"));
                (medium.as_str(), &MEDIUM)
            } else {
                (SHADER, &PIPELINE)
            };
            let keys = k.dim(0)?;
            anyhow::ensure!(k.dims2()? == (keys, c) && v.dims2()? == (keys, c), "invalid S2 KV shape");
            // Each head has an independent softmax. Keep every key in the same
            // dispatch as its query, even on the large V3 surface patch grids.
            let limit = limit.min(gpu.device().limits().max_storage_buffer_binding_size as usize);
            let width = c / heads;
            let batch = limit / 4 / n.max(keys) / width;
            anyhow::ensure!(batch > 0, "single attention head exceeds Vulkan binding limit");
            if batch < heads {
                let mut pieces = Vec::new();
                for first in (0..heads).step_by(batch) {
                    let count = batch.min(heads - first);
                    let slice = |t: &Tensor| t.narrow(1, first * width, count * width);
                    let piece = attention_limited(&slice(q)?, &slice(k)?, &slice(v)?, count, limit, ranges)?;
                    pieces.push(piece.ok_or_else(|| anyhow::anyhow!("Vulkan head dispatch skipped"))?);
                }
                return Ok(Some(Tensor::cat(&pieces, 1)?));
            }
            let flat = |t: &Tensor| t.contiguous()?.flatten_all()?.to_vec1::<f32>();
            let windowed = !ranges.is_empty();
            let spans = if windowed { ranges } else { &[[0, 0]][..] };
            let values = super::kernels::run(gpu, shader, pipeline,
                [n as u32, keys as u32, heads as u32, windowed as u32],
                &[bytemuck::cast_slice(&flat(q)?), bytemuck::cast_slice(&flat(k)?), bytemuck::cast_slice(&flat(v)?), bytemuck::cast_slice(spans)],
                [n.div_ceil(64) as u32, heads as u32], n * c)?;
            REPORT.call_once(|| eprintln!("Arcana Vulkan attention: {heads} heads x {} on {}", c / heads, gpu.info().name));
            return Ok(Some(Tensor::from_vec(values, (n, c), q.device())?));
        }
        let channels = c / heads;
        let pack = |t: &Tensor| {
            t.reshape(((), heads, channels))?.transpose(0, 1)?.contiguous()?.flatten_all()?.to_vec1::<f32>()
        };
        let shape = AttentionShape { heads, query_tokens: n, key_tokens: k.dim(0)?, channels };
        let values = gpu.attention(shape, &pack(q)?, &pack(k)?, &pack(v)?)?;
        Ok(Some(Tensor::from_vec(values, (heads, n, channels), q.device())?
            .transpose(0, 1)?.contiguous()?.reshape((n, c))?))
    }

    pub(crate) fn project(w: &Tensor, x: &Tensor) -> Result<Option<Tensor>> {
        project_limited(w, x, usize::MAX)
    }

    fn project_limited(w: &Tensor, x: &Tensor, limit: usize) -> Result<Option<Tensor>> {
        let Some(gpu) = gpu()? else { return Ok(None) };
        let (outputs, inputs) = w.dims2()?;
        let (rows, width) = x.dims2()?;
        if !inputs.is_multiple_of(32) || rows < 32 || inputs != width || outputs < 32 {
            return Ok(None);
        }
        // Cache by tensor identity, not the repeated block names of the three DiTs.
        static PACKED: OnceLock<Mutex<HashMap<TensorId, QTensor>>> = OnceLock::new();
        let mut cache = PACKED.get_or_init(Default::default).lock().unwrap();
        if !cache.contains_key(&w.id()) {
            let packed = QTensor::quantize(&w.contiguous()?, GgmlDType::Q4_0)?;
            let bytes: usize = cache.values().map(QTensor::storage_size_in_bytes).sum();
            if bytes + packed.storage_size_in_bytes() > 1024 * 1024 * 1024 {
                cache.clear();
            }
            cache.insert(w.id(), packed);
        }
        let bytes = cache[&w.id()].data()?;
        let matrix = Matrix::new(&bytes, inputs, outputs)?;
        let x_values = x.contiguous()?.flatten_all()?.to_vec1::<f32>()?;
        let values = if rows >= 64 && outputs % 64 == 0 {
            static PIPELINE: OnceLock<wgpu::ComputePipeline> = OnceLock::new();
            // Sparse S2's 10k+ rows can exceed the binding limit on either
            // side of the FFN. Keep whole rows, including the final partial tile.
            let limits = gpu.device().limits();
            let limit = limit.min(limits.max_storage_buffer_binding_size as usize);
            let batch = (limit / 4 / inputs.max(outputs))
                .min(limits.max_compute_workgroups_per_dimension as usize * 64);
            anyhow::ensure!(batch > 0, "single projection row exceeds Vulkan binding limit");
            let dispatch = |chunk: &[f32]| {
                let n = chunk.len() / inputs;
                super::kernels::run(gpu, include_str!("direct3d_project.wgsl"), &PIPELINE,
                    [n as u32, inputs as u32, outputs as u32, 0],
                    &[bytemuck::cast_slice(chunk), matrix.bytes()],
                    [(outputs / 64) as u32, n.div_ceil(64) as u32], n * outputs)
            };
            if batch >= rows {
                dispatch(&x_values)?
            } else {
                let mut result = Vec::with_capacity(rows * outputs);
                for chunk in x_values.chunks(batch * inputs) {
                    result.extend(dispatch(chunk)?);
                }
                result
            }
        } else {
            gpu.project(&matrix, &x_values)?
        };
        static REPORT: Once = Once::new();
        REPORT.call_once(|| eprintln!("Arcana Vulkan Q4_0 projection on {}", gpu.info().name));
        Ok(Some(Tensor::from_vec(values, (rows, outputs), x.device())?))
    }

    #[test]
    #[ignore = "benchmark on Vulkan hardware with ARCANA_GENERATOR_Q4=1 ARCANA_Q4_VULKAN=1"]
    fn dense_timings() -> Result<()> {
        use candle_core::Device;
        use std::time::Instant;
        fn time(name: &str, mut run: impl FnMut() -> Result<Option<Tensor>>) -> Result<()> {
            let mut times = vec![];
            for i in 0..4 {
                let start = Instant::now();
                let result = run()?.expect("Vulkan disabled");
                let ms = start.elapsed().as_secs_f64() * 1000.;
                if i > 0 { times.push(ms); }
                assert!(result.flatten_all()?.narrow(0, 0, 1)?.to_vec1::<f32>()?[0].is_finite());
            }
            eprintln!("{name} ms: {times:.2?}");
            Ok(())
        }
        let matrix = |n, d| Tensor::arange(0f32, (n*d) as f32, &Device::Cpu)?.sin()?.reshape((n,d));
        let x = matrix(4096usize, 1024usize)?;
        let k = matrix(1374, 1024)?;
        time("self", || attention(&x, &x, &x, 16))?;
        time("cross", || attention(&x, &k, &k, 16))?;
        for (label, n, d, o) in [
            ("qkv", 4096, 1024, 3072),
            ("out", 4096, 1024, 1024),
            ("kv", 1374, 1024, 2048),
            ("up", 4096, 1024, 4096),
            ("down", 4096, 4096, 1024),
        ] {
            let input = matrix(n, d)?;
            let w = matrix(o, d)?;
            time(label, || project(&w, &input))?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires Vulkan hardware with ARCANA_GENERATOR_Q4=1 ARCANA_Q4_VULKAN=1"]
    fn vulkan_matches_quantized_cpu_and_attention_reference() -> Result<()> {
        use candle_core::Device;
        let x = Tensor::arange(0f32, 71. * 128., &Device::Cpu)?.sin()?.reshape((71, 128))?;
        let w = Tensor::arange(0f32, 128. * 128., &Device::Cpu)?.cos()?.reshape((128, 128))?;
        let got = project_limited(&w, &x, 64 * 128 * 4)?.expect("Vulkan projection was skipped");
        let reference = QTensor::quantize(&w, GgmlDType::Q4_0)?.dequantize(&Device::Cpu)?;
        let error = (got - x.matmul(&reference.t()?)?)?.abs()?.max_all()?.to_scalar::<f32>()?;
        eprintln!("Q4 maximum absolute error: {error}");
        assert!(error < 0.001, "Q4 maximum absolute error: {error}");
        let k = x.narrow(0, 0, 27)?;
        let v = k.cos()?;
        let split = attention_limited(&x, &k, &v, 2, 71 * 64 * 4, &[])?.unwrap();
        let full = attention(&x, &k, &v, 2)?.unwrap();
        assert!((split - full)?.abs()?.max_all()?.to_scalar::<f32>()? < 0.001);
        let q = x.narrow(1, 0, 96)?;
        let keys = q.cos()?;
        let values = (&q * -0.5)?;
        assert!(window_attention(&q, &keys, &values, 1, &[1, 0, 70]).is_err());
        assert!(window_attention(&q, &keys, &values, 1, &[70]).is_err());
        let sizes = [1, 3, 65, 2];
        let got = window_attention(&q, &keys, &values, 1, &sizes)?.unwrap();
        let mut start = 0;
        for size in sizes {
            let slice = |t: &Tensor| t.narrow(0, start, size)?.contiguous();
            let scores = (slice(&q)?.matmul(&slice(&keys)?.t()?)? / 96f64.sqrt())?;
            let exp = scores.broadcast_sub(&scores.max_keepdim(1)?)?.exp()?;
            let reference = exp.broadcast_div(&exp.sum_keepdim(1)?)?.matmul(&slice(&values)?)?;
            let error = (slice(&got)? - reference)?.abs()?.max_all()?.to_scalar::<f32>()?;
            eprintln!("V3 window {size} maximum absolute error: {error}");
            assert!(error < 0.001);
            start += size;
        }
        for width in [32, 64, 96, 128] {
            let cols = if width == 96 { 96 } else { 128 };
            let x = x.narrow(1, 0, cols)?;
            let k = k.narrow(1, 0, cols)?;
            let v = v.narrow(1, 0, cols)?;
            let got = attention(&x, &k, &v, cols / width)?.expect("Vulkan attention was skipped");
            let mut heads = Vec::new();
            for offset in (0..cols).step_by(width) {
                let head = |t: &Tensor| t.narrow(1, offset, width)?.contiguous();
                let scores = (head(&x)?.matmul(&head(&k)?.t()?)? / (width as f64).sqrt())?;
                let exp = scores.broadcast_sub(&scores.max_keepdim(1)?)?.exp()?;
                let probabilities = exp.broadcast_div(&exp.sum_keepdim(1)?)?;
                heads.push(probabilities.matmul(&head(&v)?)?);
            }
            let error = (got - Tensor::cat(&heads, 1)?)?.abs()?.max_all()?.to_scalar::<f32>()?;
            eprintln!("{width}-wide attention maximum absolute error: {error}");
            assert!(error < 0.001, "attention maximum absolute error: {error}");
        }
        Ok(())
    }
}
