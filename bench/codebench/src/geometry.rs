use crate::dataset::{json, read_file, validate_ids, TaskList, TASK_SCHEMA};
use anyhow::{ensure, Context, Result};
use gltf::{
    accessor::DataType, accessor::Dimensions, buffer::Source, mesh::Mode, Accessor, Document, Glb,
};
use serde::Serialize;
use std::{fs, io, path::Path};

const MAX_GLB: usize = 128 * 1024 * 1024;
const MAX_VERTICES: usize = 2_000_000;
const MAX_INDICES: usize = 6_000_000;
const MAX_NODES: usize = 100_000;
type Vec3 = [f64; 3];
type Matrix = [[f64; 4]; 4];
const IDENTITY: Matrix = [
    [1., 0., 0., 0.],
    [0., 1., 0., 0.],
    [0., 0., 1., 0.],
    [0., 0., 0., 1.],
];

#[derive(Debug, Serialize)]
struct Geometry {
    mesh_instances: usize,
    primitives: usize,
    skipped_non_triangle_primitives: usize,
    stored_triangle_vertices: usize,
    triangles: usize,
    degenerate_triangles: usize,
    surface_area: f64,
    bounds: Bounds,
}

#[derive(Debug, Serialize)]
struct Bounds {
    min: Vec3,
    max: Vec3,
}

impl Bounds {
    fn add(&mut self, p: Vec3) {
        for ((min, max), p) in self.min.iter_mut().zip(&mut self.max).zip(p) {
            *min = min.min(p);
            *max = max.max(p);
        }
    }

    fn extent(&self) -> Vec3 {
        sub(self.max, self.min)
    }

    fn center(&self) -> Vec3 {
        std::array::from_fn(|i| (self.max[i] + self.min[i]) * 0.5)
    }
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            mesh_instances: 0,
            primitives: 0,
            skipped_non_triangle_primitives: 0,
            stored_triangle_vertices: 0,
            triangles: 0,
            degenerate_triangles: 0,
            surface_area: 0.,
            bounds: Bounds {
                min: [f64::INFINITY; 3],
                max: [f64::NEG_INFINITY; 3],
            },
        }
    }
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] - b[i])
}

fn length([x, y, z]: Vec3) -> f64 {
    x.hypot(y).hypot(z)
}

fn cross([x, y, z]: Vec3, [a, b, c]: Vec3) -> Vec3 {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}

fn compose(a: Matrix, b: Matrix) -> Matrix {
    std::array::from_fn(|col| {
        std::array::from_fn(|row| (0..4).map(|k| a[k][row] * b[col][k]).sum())
    })
}

fn transform(m: Matrix, p: [f32; 3]) -> Vec3 {
    std::array::from_fn(|i| {
        m[0][i] * f64::from(p[0]) + m[1][i] * f64::from(p[1]) + m[2][i] * f64::from(p[2]) + m[3][i]
    })
}

fn check_access(access: &Accessor<'_>, blob: &[u8]) -> Result<()> {
    ensure!(
        access.sparse().is_none(),
        "sparse accessors are unsupported"
    );
    let view = access.view().context("missing accessor buffer view")?;
    let buffer = view.buffer();
    ensure!(
        matches!(buffer.source(), Source::Bin),
        "buffer is not embedded"
    );
    let end = view
        .offset()
        .checked_add(view.length())
        .context("buffer range overflow")?;
    ensure!(
        end <= buffer.length() && end <= blob.len(),
        "view exceeds embedded buffer"
    );
    let size = access.size();
    let stride = view.stride().unwrap_or(size);
    ensure!(stride >= size, "invalid accessor stride");
    let count = access.count().checked_sub(1).context("empty accessor")?;
    let end = count
        .checked_mul(stride)
        .and_then(|bytes| bytes.checked_add(size))
        .and_then(|bytes| bytes.checked_add(access.offset()))
        .context("accessor range overflow")?;
    ensure!(end <= view.length(), "accessor exceeds buffer view");
    Ok(())
}

// Only read embedded, validated accessors: no URI resolution, image decoding or GPU.
fn inspect(bytes: &[u8]) -> Result<Geometry> {
    ensure!(
        bytes.len() >= 12 && bytes.starts_with(b"glTF"),
        "not a binary GLB"
    );
    // Validate the header length before calling the library (it subtracts the
    // header size from this untrusted field).
    let declared_length = u32::from_le_bytes(bytes[8..12].try_into()?);
    ensure!(
        declared_length as usize == bytes.len(),
        "incorrect GLB file length"
    );
    let glb = Glb::from_slice(bytes)?;
    let model = Document::from_json(gltf::json::deserialize::from_slice(&glb.json)?)?;
    ensure!(
        model.extensions_required().next().is_none(),
        "required GLB extensions are unsupported"
    );
    let blob = glb.bin.as_deref().context("no embedded GLB buffer")?;
    let mut buffers = model.buffers();
    let buffer = buffers.next().context("no buffer declared")?;
    ensure!(
        matches!(buffer.source(), Source::Bin)
            && buffers.next().is_none()
            && buffer.length() <= blob.len()
            && blob.len() - buffer.length() <= 3,
        "expected a single embedded GLB buffer with at most three padding bytes"
    );
    let scene = model
        .default_scene()
        .or_else(|| model.scenes().next())
        .context("GLB has no scene")?;
    let node_count = model.nodes().len();
    ensure!(node_count <= MAX_NODES, "too many nodes");
    let mut visited = vec![false; node_count];
    let mut stack: Vec<_> = scene
        .nodes()
        .take(MAX_NODES + 1)
        .map(|n| (n, IDENTITY))
        .collect();
    ensure!(stack.len() <= MAX_NODES, "too many scene roots");
    let mut data = Geometry::default();
    let mut index_count = 0;

    while let Some((node, parent)) = stack.pop() {
        ensure!(!visited[node.index()], "cyclic or repeated node in scene");
        visited[node.index()] = true;
        let matrix = compose(
            parent,
            node.transform().matrix().map(|col| col.map(f64::from)),
        );
        ensure!(
            matrix.into_iter().flatten().all(f64::is_finite),
            "non-finite node transform"
        );
        if let Some(mesh) = node.mesh() {
            ensure!(node.skin().is_none(), "skinned nodes are unsupported");
            data.mesh_instances += 1;
            for primitive in mesh.primitives() {
                data.primitives += 1;
                let mode = primitive.mode();
                if !matches!(
                    mode,
                    Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan
                ) {
                    data.skipped_non_triangle_primitives += 1;
                    continue;
                }
                ensure!(
                    primitive.morph_targets().next().is_none(),
                    "morph targets are unsupported"
                );
                let position = primitive
                    .get(&gltf::Semantic::Positions)
                    .context("missing POSITION accessor")?;
                ensure!(
                    position.data_type() == DataType::F32
                        && position.dimensions() == Dimensions::Vec3,
                    "expected float VEC3 POSITION"
                );
                ensure!(
                    position.count() <= MAX_VERTICES - data.stored_triangle_vertices,
                    "too many vertices"
                );
                check_access(&position, blob)?;
                data.stored_triangle_vertices += position.count();
                let reader = primitive
                    .reader(|buffer| matches!(buffer.source(), Source::Bin).then_some(blob));
                let vertices: Vec<_> = reader
                    .read_positions()
                    .context("unreadable POSITION accessor")?
                    .map(|vertex| transform(matrix, vertex))
                    .collect();
                ensure!(
                    vertices.iter().flatten().copied().all(f64::is_finite),
                    "non-finite vertex"
                );
                let indices = if let Some(access) = primitive.indices() {
                    ensure!(
                        matches!(
                            access.data_type(),
                            DataType::U8 | DataType::U16 | DataType::U32
                        ) && access.dimensions() == Dimensions::Scalar,
                        "expected an unsigned scalar index accessor"
                    );
                    ensure!(
                        access.count() <= MAX_INDICES - index_count,
                        "too many indices"
                    );
                    check_access(&access, blob)?;
                    reader
                        .read_indices()
                        .context("unreadable index accessor")?
                        .into_u32()
                        .collect()
                } else {
                    ensure!(
                        vertices.len() <= MAX_INDICES - index_count,
                        "too many indices"
                    );
                    (0..vertices.len() as u32).collect::<Vec<_>>()
                };
                index_count += indices.len();
                ensure!(
                    indices
                        .iter()
                        .all(|&index| (index as usize) < vertices.len()),
                    "triangle index is out of range"
                );

                let mut triangle = |[a, b, c]: [u32; 3]| -> Result<()> {
                    let [a, b, c] = [a, b, c].map(|index| vertices[index as usize]);
                    let area = 0.5 * length(cross(sub(b, a), sub(c, a)));
                    data.surface_area += area;
                    ensure!(data.surface_area.is_finite(), "surface area is not finite");
                    data.triangles += 1;
                    if area == 0. {
                        data.degenerate_triangles += 1;
                    } else {
                        for p in [a, b, c] {
                            data.bounds.add(p);
                        }
                    }
                    Ok(())
                };
                ensure!(indices.len() >= 3, "fewer than three indices");
                match mode {
                    Mode::Triangles => {
                        let (triangles, tail) = indices.as_chunks::<3>();
                        ensure!(tail.is_empty(), "incomplete triangle");
                        for &tri in triangles {
                            triangle(tri)?;
                        }
                    }
                    Mode::TriangleStrip => {
                        for tri in indices.windows(3) {
                            triangle([tri[0], tri[1], tri[2]])?;
                        }
                    }
                    Mode::TriangleFan => {
                        for edge in indices[1..].windows(2) {
                            triangle([indices[0], edge[0], edge[1]])?;
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        for child in node.children() {
            ensure!(stack.len() < MAX_NODES, "too many queued scene nodes");
            stack.push((child, matrix));
        }
    }
    ensure!(
        data.surface_area > 0.0,
        "no non-degenerate triangle surface"
    );
    ensure!(
        length(data.bounds.extent()).is_finite(),
        "scene bounds are not finite"
    );
    Ok(data)
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Ok { geometry: Geometry },
    Missing,
    Invalid { error: String },
}

fn load(path: &Path) -> Outcome {
    if let Err(error) = fs::symlink_metadata(path) {
        if error.kind() == io::ErrorKind::NotFound {
            return Outcome::Missing;
        }
    }
    match read_file(path, MAX_GLB).and_then(|bytes| inspect(&bytes)) {
        Ok(geometry) => Outcome::Ok { geometry },
        Err(error) => Outcome::Invalid {
            error: format!("{error:#}"),
        },
    }
}

#[derive(Serialize)]
struct Comparison {
    /// World-space volumetric intersection/union; null for undefined or out-of-range results.
    aabb_iou: Option<f64>,
    center_distance_over_reference_diagonal: Option<f64>,
    candidate_to_reference_diagonal_ratio: Option<f64>,
    candidate_to_reference_surface_area_ratio: Option<f64>,
}

fn finite_ratio(numerator: f64, denominator: f64) -> Option<f64> {
    let ratio = numerator / denominator;
    ratio.is_finite().then_some(ratio)
}

fn compare(candidate: &Geometry, reference: &Geometry) -> Comparison {
    let a = &candidate.bounds;
    let b = &reference.bounds;
    let extent_a = a.extent();
    let extent_b = b.extent();
    let overlap: Vec3 =
        std::array::from_fn(|i| (a.max[i].min(b.max[i]) - a.min[i].max(b.min[i])).max(0.0));
    let volume = |extent: Vec3| extent.into_iter().product::<f64>();
    let intersection = volume(overlap);
    let union = volume(extent_a) + volume(extent_b) - intersection;
    let diagonal = length(extent_b);
    Comparison {
        aabb_iou: if union.is_finite() && union > 0.0 {
            finite_ratio(intersection, union)
        } else {
            None
        },
        center_distance_over_reference_diagonal: finite_ratio(
            length(sub(a.center(), b.center())),
            diagonal,
        ),
        candidate_to_reference_diagonal_ratio: finite_ratio(length(extent_a), diagonal),
        candidate_to_reference_surface_area_ratio: finite_ratio(
            candidate.surface_area,
            reference.surface_area,
        ),
    }
}

#[derive(Serialize)]
struct Row {
    id: String,
    candidate: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference: Option<Outcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comparison: Option<Comparison>,
}

#[derive(Serialize)]
struct Report {
    schema: &'static str,
    metric_scope: &'static str,
    tasks: usize,
    valid_candidates: usize,
    missing_candidates: usize,
    invalid_candidates: usize,
    compared_pairs: usize,
    rows: Vec<Row>,
}

pub fn report(manifest: &Path, candidates: &Path, references: Option<&Path>) -> Result<()> {
    let manifest: TaskList = serde_json::from_slice(&read_file(manifest, 1024 * 1024)?)?;
    ensure!(manifest.schema == TASK_SCHEMA, "unsupported tasks schema");
    let ids: Vec<_> = manifest.tasks.into_iter().map(|task| task.id).collect();
    validate_ids(&ids, true)?;
    ensure!(candidates.is_dir(), "candidate directory does not exist");
    if let Some(path) = references {
        ensure!(path.is_dir(), "reference directory does not exist");
    }
    let mut report = Report {
        schema: "arcana-codebench-report-v1",
        metric_scope: "Native static triangle geometry diagnostics; not paper-equivalent",
        tasks: ids.len(),
        valid_candidates: 0,
        missing_candidates: 0,
        invalid_candidates: 0,
        compared_pairs: 0,
        rows: Vec::new(),
    };
    for id in ids {
        let name = format!("{id}.glb");
        let candidate = load(&candidates.join(&name));
        match candidate {
            Outcome::Ok { .. } => report.valid_candidates += 1,
            Outcome::Missing => report.missing_candidates += 1,
            Outcome::Invalid { .. } => report.invalid_candidates += 1,
        }
        let reference = references.map(|path| load(&path.join(&name)));
        let comparison = match (&candidate, &reference) {
            (
                Outcome::Ok {
                    geometry: candidate,
                },
                Some(Outcome::Ok {
                    geometry: reference,
                }),
            ) => {
                report.compared_pairs += 1;
                Some(compare(candidate, reference))
            }
            _ => None,
        };
        report.rows.push(Row {
            id,
            candidate,
            reference,
            comparison,
        });
    }
    json(io::stdout().lock(), &report)
}
