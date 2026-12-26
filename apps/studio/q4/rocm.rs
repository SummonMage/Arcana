//! Optional host-Candle to ROCm bridge for large quantized projections.
//! Carry out Wᵀ X in column-major storage to produce row-major X Wᵀ.
use super::{Error, QTensor, Result, Tensor};
use candle_core::Device;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{Arc, Weak};

type Handle = *mut c_void;

#[link(name = "amdhip64")]
unsafe extern "C" {
    fn hipMalloc(ptr: *mut *mut f32, size: usize) -> i32;
    fn hipFree(ptr: *mut f32) -> i32;
    fn hipMemcpy(dst: *mut f32, src: *const f32, size: usize, kind: i32) -> i32;
}

#[link(name = "rocblas")]
unsafe extern "C" {
    fn rocblas_create_handle(handle: *mut Handle) -> i32;
    fn rocblas_destroy_handle(handle: Handle) -> i32;
    fn rocblas_sgemm(
        handle: Handle,
        trans_a: i32,
        trans_b: i32,
        m: i32,
        n: i32,
        k: i32,
        alpha: *const f32,
        a: *const f32,
        lda: i32,
        b: *const f32,
        ldb: i32,
        beta: *const f32,
        c: *mut f32,
        ldc: i32,
    ) -> i32;
}

fn check(status: i32, op: &str) -> Result<()> {
    if status != 0 {
        return Err(Error::Msg(format!("ROCm {op} failed: {status}")));
    }
    Ok(())
}

#[derive(Default)]
struct Buffer {
    data: *mut f32,
    bytes: usize,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        if !self.data.is_null() {
            // SAFETY: this buffer uniquely owns the HIP allocation.
            unsafe { hipFree(self.data) };
        }
    }
}

impl Buffer {
    fn reserve(&mut self, len: usize) -> Result<()> {
        let bytes = len
            .checked_mul(size_of::<f32>())
            .ok_or_else(|| Error::Msg("ROCm allocation overflow".into()))?;
        if self.bytes < bytes {
            *self = Self::default();
            let mut data = null_mut();
            // SAFETY: data is a writable out pointer, ownership transfers on success.
            check(unsafe { hipMalloc(&mut data, bytes) }, "allocation")?;
            *self = Self { data, bytes };
        }
        Ok(())
    }

    fn upload(&mut self, x: &Tensor) -> Result<()> {
        let x = x.contiguous()?;
        let (storage, layout) = x.storage_and_layout();
        let candle_core::Storage::Cpu(cpu) = &*storage else {
            return Err(Error::Msg("ROCm upload requires a host tensor".into()));
        };
        let (start, end) = layout.contiguous_offsets().ok_or_else(|| {
            Error::Msg("ROCm upload requires a contiguous host tensor".into())
        })?;
        let data = &cpu.as_slice::<f32>()?[start..end];
        self.reserve(data.len())?;
        // SAFETY: equal source/destination lengths in bytes; synchronous H2D.
        check(
            unsafe { hipMemcpy(self.data, data.as_ptr(), size_of_val(data), 1) },
            "upload",
        )
    }
}

// Workers run forward on one host thread. Never share a HIP context or a
// rocBLAS handle across worker threads. Weak keys prevent address reuse while
// avoiding ownership of checkpoint data after a stage is dropped.
thread_local! {
    static STATE: RefCell<Option<Context>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct Context {
    handle: Handle,
    weights: HashMap<*const QTensor, (Weak<QTensor>, Buffer)>,
    overflow: Buffer,
    input: Buffer,
    output: Buffer,
}

impl Drop for Context {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: only initialized by rocblas_create_handle on this thread.
            unsafe { rocblas_destroy_handle(self.handle) };
        }
    }
}

impl Context {
    fn run(&mut self, w: &Arc<QTensor>, x: &Tensor) -> Result<Tensor> {
        self.run_with_budget(w, x, (3584 - 64) * 1024 * 1024)
    }

    fn run_with_budget(&mut self, w: &Arc<QTensor>, x: &Tensor, budget: usize) -> Result<Tensor> {
        let (m, k) = w.shape().dims2()?;
        let (n, width) = x.dims2()?;
        if width != k || [m, n, k].iter().any(|&v| v == 0 || v > i32::MAX as usize) {
            return Err(Error::Msg("invalid ROCm projection dimensions".into()));
        }
        let len = m
            .checked_mul(n)
            .ok_or_else(|| Error::Msg("ROCm output overflow".into()))?;
        let key = Arc::as_ptr(w);
        let weight = if let Some((_, buffer)) = self.weights.get(&key) {
            buffer.data
        } else {
            // Denoising visits the same weights in order. Clearing or LRU
            // eviction on overflow turns every subsequent step into a cold
            // pass. Pin a prefix and stream the rest through one scratch slot.
            // The shared GEMM eligibility limit bounds each matrix at 64 MiB.
            self.weights.retain(|_, (w, _)| w.strong_count() != 0);
            let used: usize = self.weights.values().map(|(_, b)| b.bytes).sum();
            let decoded = w.dequantize(&Device::Cpu)?;
            if used + w.shape().elem_count() * 4 <= budget {
                let mut buffer = Buffer::default();
                buffer.upload(&decoded)?;
                let data = buffer.data;
                self.weights.insert(key, (Arc::downgrade(w), buffer));
                data
            } else {
                self.overflow.upload(&decoded)?;
                self.overflow.data
            }
        };
        self.input.upload(x)?;
        self.output.reserve(len)?;
        let mut result = vec![0f32; len];
        let (m, n, k) = (m as i32, n as i32, k as i32);
        // SAFETY: contiguous f32 storage of k*m, k*n and m*n, respectively;
        // 112 = transpose, 111 = no transpose. rocBLAS uses host scalars by
        // default. The synchronous D2H copy waits for the default stream.
        unsafe {
            check(
                rocblas_sgemm(
                    self.handle,
                    112,
                    111,
                    m,
                    n,
                    k,
                    &1.0,
                    weight,
                    k,
                    self.input.data,
                    k,
                    &0.0,
                    self.output.data,
                    m,
                ),
                "SGEMM",
            )?;
            check(
                hipMemcpy(
                    result.as_mut_ptr(),
                    self.output.data,
                    size_of_val(&result[..]),
                    2,
                ),
                "readback",
            )?;
        }
        Tensor::from_vec(result, (n as usize, m as usize), &Device::Cpu)
    }
}

pub(super) fn project(w: &Arc<QTensor>, x: &Tensor) -> Result<Option<Tensor>> {
    if std::env::var_os("ARCANA_Q4_ROCM").as_deref() != Some("1".as_ref()) {
        return Ok(None);
    }
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.is_none() {
            let mut ctx = Context::default();
            // SAFETY: the handle out pointer lives until the call returns.
            check(unsafe { rocblas_create_handle(&mut ctx.handle) }, "init")?;
            eprintln!("Arcana ROCm decoded Q4 projection cache: 3584 MiB maximum");
            *state = Some(ctx);
        }
        state.as_mut().unwrap().run(w, x).map(Some)
    })
}

#[cfg(test)]
#[test]
#[ignore = "requires an AMD GPU and ARCANA_Q4_ROCM=1"]
fn rocm_matches_quantized_cpu_for_offset_and_strided_inputs() -> Result<()> {
    use candle_core::quantized::GgmlDType;

    let cpu = &Device::Cpu;
    let weight = Tensor::arange(0f32, 17. * 256., cpu)?.reshape((17, 256))?.cos()?;
    let packed = Arc::new(QTensor::quantize(&weight, GgmlDType::Q4K)?);
    let reference = packed.dequantize(cpu)?.t()?;
    let rows = Tensor::arange(0f32, 67. * 256., cpu)?.reshape((67, 256))?.sin()?;
    let offset = rows.narrow(0, 3, 64)?;
    let strided = rows.reshape((256, 67))?.t()?;
    for x in [&offset, &strided, &offset] {
        let actual = project(&packed, x)?.expect("ROCm must execute");
        let expected = x.contiguous()?.matmul(&reference)?;
        let error = (actual - expected)?.abs()?.max_all()?.to_scalar::<f32>()?;
        eprintln!("ROCm maximum absolute error: {error}");
        assert!(error < 0.001);
    }
    let other = Arc::new(QTensor::quantize(&weight.sin()?, GgmlDType::Q4K)?);
    STATE.with(|state| -> Result<()> {
        let mut state = state.borrow_mut();
        let ctx = state.as_mut().unwrap();
        let key = Arc::as_ptr(&packed);
        let pinned = ctx.weights[&key].1.data;
        let actual = ctx.run_with_budget(&other, &offset, 0)?;
        let expected = offset.matmul(&other.dequantize(cpu)?.t()?)?;
        assert!((actual - expected)?.abs()?.max_all()?.to_scalar::<f32>()? < 0.001);
        assert_eq!(ctx.weights[&key].1.data, pinned);
        assert!(!ctx.weights.contains_key(&Arc::as_ptr(&other)));
        Ok(())
    })?;
    Ok(())
}
