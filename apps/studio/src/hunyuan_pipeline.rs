//! Local inference for creador/hunyuan3d-2mini-turbo-onnx.

#[path = "hunyuan_field.rs"]
mod field;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use anyhow::{bail, ensure, Context, Result};
use half::f16;
use image::{imageops, DynamicImage, Rgb, RgbImage};
use ort::{
    environment::Environment,
    ep::{ExecutionProvider, WebGPU, CUDA},
    memory::DeviceType,
    session::{Session, SessionOutputs},
    value::TensorRef,
};
use rand::distr::Distribution;
use rand_distr::StandardNormal;

const CONDITIONER: &str = "dinov2_giant_1022_int8.onnx";
const DIT: &str = "dit_turbo.onnx";
const VAE_KV: &str = "vae_kv.onnx";
const VAE_QUERY: &str = "vae_query.onnx";
const IMAGE_SIZE: u32 = 1022;
const TOKENS: usize = 5330;
const LATENTS: usize = 3072;
const WIDTH: usize = 64;
const SIGMAS: [f32; 6] = [0., 199. / 999., 399. / 999., 599. / 999., 799. / 999., 1.];
const GRID_SIDE: usize = 97;
const GRID_BOUND: f32 = 1.01;
const QUERY_BATCH: usize = 2048;
const MAX_VERTICES: usize = 140_000;
const MAX_TRIANGLES: usize = 185_000;

pub(crate) struct Mesh {
    /// Z-up in Studio space. Coordinates are model units, not metres.
    pub positions: Vec<[f32; 3]>,
    /// Consecutive indexed triangles, counterclockwise from outside.
    pub indices: Vec<u32>,
}

#[derive(Clone, Copy)]
enum Provider {
    Cuda,
    WebGpuPlugin,
    WebGpuBuiltIn,
}

impl Provider {
    fn name(self) -> &'static str {
        match self {
            Self::Cuda => "CUDA",
            Self::WebGpuPlugin => "WebGPU plugin",
            Self::WebGpuBuiltIn => "built-in WebGPU",
        }
    }

    fn session(self, env: &Environment, dir: &Path, file: &str) -> Result<Session> {
        let builder = Session::builder(env)?;
        let mut builder = match self {
            Self::Cuda => {
                builder.with_execution_providers([CUDA::default().build().error_on_failure()])
            }
            Self::WebGpuBuiltIn => {
                builder.with_execution_providers([WebGPU::default().build().error_on_failure()])
            }
            Self::WebGpuPlugin => {
                let device = env
                    .devices()
                    .find(|device| {
                        device
                            .ep()
                            .is_ok_and(|name| name == "WebGpuExecutionProvider")
                            && device.hardware_device().ty() == DeviceType::GPU
                    })
                    .context("the ONNX Runtime WebGPU plugin exposed no GPU device")?;
                builder.with_devices([device], None)
            }
        }
        .map_err(|error| anyhow::anyhow!("{error}"))?;
        builder
            .commit_from_file(dir.join(file))
            .with_context(|| format!("loading {file} on {}", self.name()))
    }
}

// Avoid concurrent model copies competing for accelerator memory. try_lock keeps
// a queued job cancellable without requiring a background callback or an async runtime.
static INFERENCE: Mutex<()> = Mutex::new(());
static ENVIRONMENT: Mutex<Option<Environment>> = Mutex::new(None);
static WEBGPU_PLUGIN: OnceLock<Result<(), String>> = OnceLock::new();

pub(crate) fn onnx_environment() -> Result<Environment> {
    let mut stored = ENVIRONMENT
        .lock()
        .map_err(|_| anyhow::anyhow!("ONNX Runtime environment lock was poisoned"))?;
    if let Some(env) = stored.as_ref() {
        return Ok(env.clone());
    }
    let runtime = std::env::var_os("ORT_DYLIB_PATH")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(format!(
                "{}onnxruntime{}",
                std::env::consts::DLL_PREFIX,
                std::env::consts::DLL_SUFFIX
            ))
        });
    // Keep the environment (and registered plugin) alive between jobs.
    // Unlike implicit initialization, init_from reports load failures.
    let env = ort::init_from(&runtime)
        .with_context(|| format!("loading ONNX Runtime from {}", runtime.display()))?
        .build()
        .context("initializing ONNX Runtime")?;
    *stored = Some(env.clone());
    Ok(env)
}

/// Generate a mesh, checking for cancellation between session loads, individual
/// inference calls, and mesh extraction layers. An in-flight native call must return first.
pub(crate) fn generate(
    model_dir: &Path,
    image_path: &Path,
    mut update: impl FnMut(&str) -> Result<()>,
) -> Result<Mesh> {
    for file in [CONDITIONER, DIT, VAE_KV, VAE_QUERY] {
        let path = model_dir.join(file);
        ensure!(
            path.is_file(),
            "missing Hunyuan checkpoint file {}",
            path.display()
        );
    }
    let _guard = loop {
        match INFERENCE.try_lock() {
            Ok(guard) => break guard,
            Err(std::sync::TryLockError::WouldBlock) => {
                update("Waiting for the Hunyuan inference device")?;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                bail!("Hunyuan inference lock was poisoned")
            }
        }
    };

    let mut progress = Progress {
        update: &mut update,
        stopped: false,
    };
    progress.report("Preparing the Hunyuan reference image")?;
    let image =
        image::open(image_path).with_context(|| format!("opening {}", image_path.display()))?;
    let image = prepare_image(image, IMAGE_SIZE)?;

    progress.report("Checking ONNX Runtime accelerator support")?;
    let env = onnx_environment()?;
    let mut providers = Vec::new();
    let mut errors = Vec::new();
    if CUDA::is_available()? {
        providers.push(Provider::Cuda);
    } else {
        errors.push("CUDA: unavailable in this runtime".into());
    }
    if let Some(path) = std::env::var_os("ARCANA_ORT_WEBGPU_LIBRARY").filter(|p| !p.is_empty()) {
        match WEBGPU_PLUGIN.get_or_init(|| {
            env.register_ep_library("ArcanaWebGPU", Path::new(&path))
                .map_err(|error| error.to_string())
        }) {
            Ok(()) => providers.push(Provider::WebGpuPlugin),
            Err(error) => errors.push(format!("WebGPU plugin: {error}")),
        }
    }
    if WebGPU::is_available()? {
        providers.push(Provider::WebGpuBuiltIn);
    } else {
        errors.push("built-in WebGPU: unavailable in this runtime".into());
    }
    for provider in providers {
        match infer(provider, &env, model_dir, &image, &mut progress) {
            Ok(grid) => {
                progress.report("Extracting the Hunyuan surface")?;
                return extract_bounded_surface(grid, &mut progress);
            }
            Err(error) if progress.stopped => return Err(error),
            Err(error) => errors.push(format!("{}: {error:#}", provider.name())),
        }
    }
    bail!(
        "No compatible Hunyuan accelerator completed inference. The checkpoint uses float16 \
         MultiHeadAttention, which the native CPU provider does not support. {}",
        errors.join("; ")
    )
}

struct Progress<'a, F> {
    update: &'a mut F,
    stopped: bool,
}

impl<F: FnMut(&str) -> Result<()>> Progress<'_, F> {
    fn report(&mut self, message: &str) -> Result<()> {
        let result = (self.update)(message);
        self.stopped = result.is_err();
        result
    }
}

fn infer(
    provider: Provider,
    env: &Environment,
    dir: &Path,
    image: &[f32],
    progress: &mut Progress<'_, impl FnMut(&str) -> Result<()>>,
) -> Result<Vec<f32>> {
    // A tensor returned by ORT can keep its Session alive. Copy outputs into
    // owned Rust buffers so each heavy session is destroyed before loading the next.
    progress.report(&format!(
        "Loading the Hunyuan image encoder on {}",
        provider.name()
    ))?;
    let cond = {
        let mut session = provider.session(env, dir, CONDITIONER)?;
        progress.report("Encoding the Hunyuan reference image")?;
        let side = IMAGE_SIZE as usize;
        let out = session.run(
            ort::inputs!["image" => TensorRef::from_array_view(([1, 3, side, side], image))?],
        )?;
        output_half(&out, "cond", &[1, TOKENS as i64, 1536])?
    };

    progress.report("Loading the Hunyuan denoiser")?;
    let mut rng = rand::rng();
    let mut latents: Vec<f32> = (0..LATENTS * WIDTH)
        .map(|_| StandardNormal.sample(&mut rng))
        .collect();
    {
        let mut session = provider.session(env, dir, DIT)?;
        let cond = TensorRef::from_array_view(([1, TOKENS, 1536], cond.as_slice()))?;
        let guidance = TensorRef::from_array_view(([1], &[7_f32][..]))?;
        for (step, pair) in SIGMAS.windows(2).enumerate() {
            progress.report(&format!(
                "Sampling Hunyuan latents: step {}/{}",
                step + 1,
                SIGMAS.len() - 1
            ))?;
            let out = session.run(ort::inputs![
                "x" => TensorRef::from_array_view(([1, LATENTS, WIDTH], latents.as_slice()))?,
                "t" => TensorRef::from_array_view(([1], &pair[..1]))?,
                "cond" => &*cond,
                "guidance" => &*guidance,
            ])?;
            let velocity = output_float(&out, "v", &[1, LATENTS as i64, WIDTH as i64])?;
            let delta = pair[1] - pair[0];
            for (x, v) in latents.iter_mut().zip(velocity) {
                *x += delta * v;
            }
        }
    }
    drop(cond);
    ensure!(
        latents.iter().all(|x| x.is_finite()),
        "Hunyuan denoiser generated non-finite latents"
    );

    progress.report("Loading the Hunyuan shape decoder")?;
    let (keys, values) = {
        let mut session = provider.session(env, dir, VAE_KV)?;
        progress.report("Decoding Hunyuan shape keys and values")?;
        let out = session.run(ort::inputs![
            "latents" => TensorRef::from_array_view(([1, LATENTS, WIDTH], latents.as_slice()))?,
        ])?;
        let shape = [1, 8, LATENTS as i64, WIDTH as i64];
        (
            output_half(&out, "k", &shape)?,
            output_half(&out, "v", &shape)?,
        )
    };
    drop(latents);

    progress.report("Loading the Hunyuan occupancy decoder")?;
    let mut session = provider.session(env, dir, VAE_QUERY)?;
    let keys = TensorRef::from_array_view(([1, 8, LATENTS, WIDTH], keys.as_slice()))?;
    let values = TensorRef::from_array_view(([1, 8, LATENTS, WIDTH], values.as_slice()))?;
    let point_count = GRID_SIDE.pow(3);
    let mut grid = Vec::with_capacity(point_count);
    let mut points = Vec::with_capacity(QUERY_BATCH * 3);
    for start in (0..point_count).step_by(QUERY_BATCH) {
        let end = (start + QUERY_BATCH).min(point_count);
        progress.report(&format!(
            "Querying Hunyuan occupancy: {start}/{point_count} points"
        ))?;
        points.clear();
        for index in start..end {
            points.extend(grid_point(index, GRID_SIDE, GRID_BOUND));
        }
        let out = session.run(ort::inputs![
            "points" => TensorRef::from_array_view(([1, end - start, 3], points.as_slice()))?,
            "k" => &*keys,
            "v" => &*values,
        ])?;
        let logits = output_float(&out, "logits", &[(end - start) as i64])?;
        ensure!(
            logits.iter().all(|x| x.is_finite()),
            "Hunyuan occupancy decoder returned non-finite logits"
        );
        grid.extend_from_slice(logits);
    }
    Ok(grid)
}

fn output_half(out: &SessionOutputs<'_>, name: &str, expected: &[i64]) -> Result<Vec<f16>> {
    let (shape, data) = out
        .get(name)
        .with_context(|| format!("missing graph output {name}"))?
        .try_extract_tensor::<f16>()?;
    ensure!(
        &**shape == expected,
        "{name}: expected shape {expected:?}, got {shape}"
    );
    Ok(data.to_vec())
}

fn output_float<'a>(
    out: &'a SessionOutputs<'_>,
    name: &str,
    expected: &[i64],
) -> Result<&'a [f32]> {
    let (shape, data) = out
        .get(name)
        .with_context(|| format!("missing graph output {name}"))?
        .try_extract_tensor::<f32>()?;
    ensure!(
        &**shape == expected,
        "{name}: expected shape {expected:?}, got {shape}"
    );
    Ok(data)
}

fn prepare_image(image: DynamicImage, output_side: u32) -> Result<Vec<f32>> {
    let rgba = image.into_rgba8();
    let (w, h) = rgba.dimensions();
    ensure!(w > 0 && h > 0, "empty Hunyuan input image");
    let has_transparency = rgba.pixels().any(|p| p[3] != 255);
    let mut rgb = RgbImage::new(w, h);
    let mut min = [w, h];
    let mut max = [0, 0];
    for (x, y, p) in rgba.enumerate_pixels() {
        let alpha = u32::from(p[3]);
        // Composite on white before filtering so transparent RGB does not bleed.
        let composed = [p[0], p[1], p[2]]
            .map(|c| ((u32::from(c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8);
        rgb.put_pixel(x, y, Rgb(composed));
        let foreground = if has_transparency {
            p[3] > 0
        } else {
            composed.iter().any(|c| *c < 250)
        };
        if foreground {
            min = [min[0].min(x), min[1].min(y)];
            max = [max[0].max(x), max[1].max(y)];
        }
    }
    ensure!(
        min[0] < w,
        "Hunyuan input has no visible foreground; use an object on white or on transparency"
    );
    let subject_w = max[0] - min[0] + 1;
    let subject_h = max[1] - min[1] + 1;
    let subject = imageops::crop_imm(&rgb, min[0], min[1], subject_w, subject_h).to_image();
    let span = (output_side as f32 * 0.85).round().max(1.);
    let ratio = span / subject_w.max(subject_h) as f32;
    let dst_w = (subject_w as f32 * ratio).round().max(1.) as u32;
    let dst_h = (subject_h as f32 * ratio).round().max(1.) as u32;
    let scaled = imageops::resize(&subject, dst_w, dst_h, imageops::FilterType::CatmullRom);
    let mut square = RgbImage::from_pixel(output_side, output_side, Rgb([255; 3]));
    imageops::replace(
        &mut square,
        &scaled,
        ((output_side - dst_w) / 2).into(),
        ((output_side - dst_h) / 2).into(),
    );
    let pixels = output_side as usize * output_side as usize;
    let mut chw = vec![0.; 3 * pixels];
    for (i, pixel) in square.pixels().enumerate() {
        for channel in 0..3 {
            chw[channel * pixels + i] = f32::from(pixel[channel]) / 255.;
        }
    }
    Ok(chw)
}

fn grid_point(index: usize, side: usize, bound: f32) -> [f32; 3] {
    let axis = |i| -bound + (i as f32 / (side - 1) as f32) * (2. * bound);
    [
        axis(index % side),
        axis(index / side % side),
        axis(index / (side * side)),
    ]
}

fn extract_bounded_surface(
    grid: Vec<f32>,
    progress: &mut Progress<'_, impl FnMut(&str) -> Result<()>>,
) -> Result<Mesh> {
    let mut side = GRID_SIDE;
    progress.report("Sealing gaps and smoothing the Hunyuan occupancy field")?;
    let mut grid = field::watertight(grid, side)?;
    loop {
        field::seal_boundary(&mut grid, side);
        let mesh = extract_surface(&grid, side, GRID_BOUND, |z| {
            progress.report(&format!(
                "Extracting the Hunyuan surface: {side}³ grid, layer {z}/{}",
                side - 1
            ))
        })?;
        if mesh.positions.len() <= MAX_VERTICES && mesh.indices.len() / 3 <= MAX_TRIANGLES {
            return Ok(mesh);
        }
        ensure!(side > 17, "the Hunyuan mesh exceeded Studio's mesh budget");
        progress.report("Reducing Hunyuan grid resolution to meet Studio's mesh budget")?;
        let coarse = side.div_ceil(2);
        grid = (0..coarse.pow(3))
            .map(|i| {
                let [x, y, z] = [i % coarse, i / coarse % coarse, i / (coarse * coarse)];
                grid[(z * side * side + y * side + x) * 2]
            })
            .collect();
        side = coarse;
    }
}

// Every grid cube uses the same body diagonal and face triangulation. Sharing
// edge intersections by their grid indices produces one indexed surface even
// across cube boundaries, without relying on float-position welding.
const TETS: [[usize; 4]; 6] = [
    [0, 1, 3, 7],
    [0, 3, 2, 7],
    [0, 2, 6, 7],
    [0, 6, 4, 7],
    [0, 4, 5, 7],
    [0, 5, 1, 7],
];

fn extract_surface(
    grid: &[f32],
    side: usize,
    bound: f32,
    mut update: impl FnMut(usize) -> Result<()>,
) -> Result<Mesh> {
    ensure!(
        side >= 2 && grid.len() == side.pow(3),
        "invalid Hunyuan occupancy grid"
    );
    let mut mesh = Mesh {
        positions: Vec::new(),
        indices: Vec::new(),
    };
    let mut edges = HashMap::new();
    let plane = side * side;
    for z in 0..side - 1 {
        update(z + 1)?;
        for y in 0..side - 1 {
            for x in 0..side - 1 {
                let base = z * plane + y * side + x;
                let corner = [
                    base,
                    base + 1,
                    base + side,
                    base + side + 1,
                    base + plane,
                    base + plane + 1,
                    base + plane + side,
                    base + plane + side + 1,
                ];
                let mask = corner.iter().filter(|i| grid[**i] > 0.).count();
                if mask == 0 || mask == 8 {
                    continue;
                }
                for tet in TETS {
                    let mut inside = [0; 4];
                    let mut outside = [0; 4];
                    let (mut ni, mut no) = (0, 0);
                    for i in tet.map(|i| corner[i]) {
                        if grid[i] > 0. {
                            inside[ni] = i;
                            ni += 1;
                        } else {
                            outside[no] = i;
                            no += 1;
                        }
                    }
                    if ni == 0 || no == 0 {
                        continue;
                    }
                    let outward = sub(
                        studio_point(outside[0], side, bound),
                        studio_point(inside[0], side, bound),
                    );
                    let mut edge = |i, o| -> u32 {
                        let (a, b) = if i < o { (i, o) } else { (o, i) };
                        // The intersection can lie exactly on a grid point.
                        let key = if grid[o] == 0. { (o, o) } else { (a, b) };
                        *edges.entry(key).or_insert_with(|| {
                            let p = studio_point(a, side, bound);
                            let q = studio_point(b, side, bound);
                            let t = ((grid[a] as f64) / (grid[a] as f64 - grid[b] as f64)) as f32;
                            let index = mesh.positions.len() as u32;
                            mesh.positions.push(std::array::from_fn(|axis| {
                                p[axis] + (q[axis] - p[axis]) * t
                            }));
                            index
                        })
                    };
                    let a = edge(inside[0], outside[0]);
                    let b = if ni == 1 {
                        edge(inside[0], outside[1])
                    } else {
                        edge(inside[1], outside[0])
                    };
                    if ni == 2 {
                        let c = edge(inside[1], outside[1]);
                        let d = edge(inside[0], outside[1]);
                        triangle(&mut mesh, [a, b, c], outward);
                        triangle(&mut mesh, [a, c, d], outward);
                    } else {
                        let c = if ni == 1 {
                            edge(inside[0], outside[2])
                        } else {
                            edge(inside[2], outside[0])
                        };
                        triangle(&mut mesh, [a, b, c], outward);
                    }
                }
            }
        }
    }
    ensure!(
        !mesh.indices.is_empty(),
        "the Hunyuan occupancy grid contained no extractable surface"
    );
    Ok(mesh)
}

fn studio_point(index: usize, side: usize, bound: f32) -> [f32; 3] {
    // Proper rotation from Y-up to Z-up; GLB's +Z viewing side becomes -Y.
    let [x, y, z] = grid_point(index, side, bound);
    [x, -z, y]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn triangle(mesh: &mut Mesh, mut indices: [u32; 3], outward: [f32; 3]) {
    if indices[0] == indices[1] || indices[1] == indices[2] || indices[2] == indices[0] {
        return;
    }
    let [a, b, c] = indices.map(|i| mesh.positions[i as usize]);
    let [ux, uy, uz] = sub(b, a);
    let [vx, vy, vz] = sub(c, a);
    let normal = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    let facing: f32 = normal.iter().zip(outward).map(|(n, o)| n * o).sum();
    if facing == 0. {
        return;
    }
    if facing < 0. {
        indices.swap(1, 2);
    }
    mesh.indices.extend(indices);
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn preprocess_crops_and_composites_rgba_in_chw_order() {
        let mut image = RgbaImage::from_pixel(5, 6, Rgba([0, 0, 0, 0]));
        image.put_pixel(0, 4, Rgba([255, 0, 0, 128]));
        let tensor = prepare_image(image.into(), 13).unwrap();
        let plane = 13 * 13;
        assert_eq!(tensor.len(), 3 * plane);
        let center = 6 * 13 + 6;
        assert_eq!(tensor[center], 1.);
        assert_eq!(tensor[plane + center], 127. / 255.);
        assert_eq!(tensor[2 * plane + center], 127. / 255.);
        assert_eq!([tensor[0], tensor[plane], tensor[2 * plane]], [1.; 3]);
    }

    #[test]
    fn preprocess_centers_an_opaque_subject_without_stretching() {
        let mut image = RgbImage::from_pixel(10, 10, Rgb([255; 3]));
        image.put_pixel(2, 0, Rgb([0; 3]));
        image.put_pixel(2, 1, Rgb([0; 3]));
        let tensor = prepare_image(image.into(), 7).unwrap();
        assert_eq!(tensor[7 + 3], 0.);
        assert_eq!(tensor[3 * 7 + 1], 1.);
        assert_eq!(tensor[3 * 7 + 5], 1.);
        assert!(prepare_image(RgbImage::from_pixel(2, 2, Rgb([255; 3])).into(), 7).is_err());
    }

    #[test]
    fn decoder_grid_and_studio_axes_match() {
        assert_eq!(grid_point(0, 3, 1.), [-1., -1., -1.]);
        assert_eq!(grid_point(2, 3, 1.), [1., -1., -1.]);
        assert_eq!(grid_point(26, 3, 1.), [1., 1., 1.]);
        assert_eq!(studio_point(16, 3, 1.), [0., -0., 1.]);
        assert_eq!(studio_point(22, 3, 1.), [0., -1., 0.]);
    }

    #[test]
    fn extracts_watertight_indexed_sphere_with_outward_normals() {
        let side = 9_usize;
        let grid = (0..side.pow(3_u32))
            .map(|i| {
                let p = grid_point(i, side, 1.);
                0.5625 - p.iter().map(|x| x * x).sum::<f32>()
            })
            .collect::<Vec<_>>();
        let mesh = extract_surface(&grid, side, 1., |_| Ok(())).unwrap();
        assert_closed(&mesh);
        for triangle in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
            let [a, b, c] = [a, b, c].map(|i| mesh.positions[i as usize]);
            let [ux, uy, uz] = sub(b, a);
            let [vx, vy, vz] = sub(c, a);
            let normal = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
            assert!(a.into_iter().zip(normal).map(|(a, n)| a * n).sum::<f32>() > 0.);
        }
        assert!(mesh.positions.len() < mesh.indices.len() / 2);
    }

    fn assert_closed(mesh: &Mesh) {
        let mut edge_counts = HashMap::new();
        for triangle in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
            for (i, j) in [(a, b), (b, c), (c, a)] {
                let count = edge_counts.entry((i.min(j), i.max(j))).or_insert([0, 0]);
                count[usize::from(i > j)] += 1;
            }
        }
        assert!(!edge_counts.is_empty());
        assert!(edge_counts.values().all(|count| *count == [1, 1]));
    }

    #[test]
    fn watertight_pass_repairs_gaps_cavities_and_boundary_contacts() {
        let side = GRID_SIDE;
        let at = |x, y, z| x + side * (y + side * z);
        let mut field = vec![-5.; side.pow(3)];
        for z in 20..45 {
            for y in 20..45 {
                for x in 0..25 {
                    let cavity =
                        (9..15).contains(&x) && (29..35).contains(&y) && (29..35).contains(&z);
                    if z != 26 && !cavity {
                        field[at(x, y, z)] = 5.;
                    }
                }
            }
        }
        for z in 70..75 {
            for y in 70..75 {
                for x in 70..75 {
                    field[at(x, y, z)] = 5.;
                }
            }
        }
        let repaired = field::watertight(field.clone(), side).unwrap();
        assert!(repaired[at(12, 32, 32)] > 0., "cavity filled");
        assert!(repaired[at(12, 32, 26)] > 0., "gap sealed");
        assert!(repaired[at(72, 72, 72)] < 0., "debris removed");
        assert!(repaired[at(0, 32, 32)] > 0., "touches grid boundary");
        let mesh = extract_bounded_surface(
            field,
            &mut Progress {
                update: &mut |_: &str| Ok(()),
                stopped: false,
            },
        )
        .unwrap();
        assert_closed(&mesh);
    }

    #[test]
    fn reports_cancellation_and_empty_surface() {
        let error = extract_surface(&[-1.; 8], 2, 1., |_| bail!("stop"))
            .err()
            .unwrap();
        assert_eq!(error.to_string(), "stop");
        assert!(extract_surface(&[-1.; 8], 2, 1., |_| Ok(())).is_err());
    }

    #[test]
    #[ignore = "requires the Hunyuan checkpoint, a GPU ONNX Runtime and a reference image"]
    fn real_checkpoint_reaches_sculta() {
        use arcana_studio::session::{GeneratedModels, SeedMesh};
        use std::sync::Arc;

        let model_dir = crate::hunyuan_model::directory();
        assert!(crate::hunyuan_model::is_installed(&model_dir));
        let reference = std::env::var_os("ARCANA_HUNYUAN_SMOKE_IMAGE").unwrap();
        let mesh = generate(&model_dir, Path::new(&reference), |stage| {
            eprintln!("{stage}");
            Ok(())
        })
        .unwrap();
        assert_closed(&mesh);
        let seed = SeedMesh::new(mesh.positions, mesh.indices).unwrap();
        let (vertices, triangles, _) = seed.summary();
        assert!(vertices > 100 && triangles > 100);
        let id = "hunyuan-smoke".to_owned();
        let candidate = GeneratedModels::bake_seeded_candidate(
            id.clone(),
            "-- arcana:mesh\npart(.4,.2,.6,.8); seed_part(1,1,1.1,0,0,0)".into(),
            Arc::new(seed),
        )
        .unwrap();
        assert_eq!(&candidate[&id].0.bytes[..4], b"glTF");
        eprintln!("Hunyuan: {vertices} vertices, {triangles} triangles; Sculta: valid GLB");
    }
}
