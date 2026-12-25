//! Geometry-only postprocessing for the local TRELLIS.2 and TripoSG generators.

use autoremesher::{Options, PolyMesh, TriMesh, Vec2, Vec3};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::atomic::{AtomicBool, Ordering},
};

const INPUT_TRIANGLES: usize = 180_000;
const TARGET_QUADS: usize = 25_000;

pub(super) struct Geometry {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

pub(super) struct Retopology {
    pub geometry: Geometry,
    pub polygons: PolyMesh,
}

/// Simplify on the original surface, without voxel clustering or quad retopology.
pub(super) fn preserve_detail(
    vertices: &[[f32; 3]],
    triangles: &[[u32; 3]],
    cancel: &AtomicBool,
    mut progress: impl FnMut(&str),
) -> io::Result<Option<Geometry>> {
    use meshoptimizer::{
        simplify, SIMPLIFY_ERROR_ABSOLUTE, SIMPLIFY_LOCK_BORDER, SIMPLIFY_PRESERVE_FOLDS,
        SIMPLIFY_SPARSE,
    };

    const FLOOR: usize = 400_000;
    const CHUNK: usize = 500_000;
    const GRID: usize = 8;
    // Aim for a compact preview without sanding down fine relief and thin edges.
    const REDUCTION: usize = 16;
    const RELATIVE_ERROR: f32 = 0.000075;
    check_cancel(cancel)?;
    if triangles.len() <= FLOOR {
        return Ok(None);
    }
    progress("Partitioning surface");
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    for &vertex in vertices {
        if !vertex.iter().all(|v| v.is_finite()) {
            return Err(io::Error::other("non-finite generated vertex"));
        }
        for axis in 0..3 {
            low[axis] = low[axis].min(vertex[axis]);
            high[axis] = high[axis].max(vertex[axis]);
        }
    }
    let extent = (0..3).map(|i| high[i] - low[i]).fold(0.0, f32::max);
    if !extent.is_finite() || extent <= 0.0 {
        return Err(io::Error::other("invalid generated mesh bounds"));
    }
    // Locked borders keep independently simplified chunks joined at their original edges.
    let tile_count = if triangles.len() <= CHUNK {
        1
    } else {
        GRID.pow(3)
    };
    let mut tiles = vec![Vec::<[u32; 3]>::new(); tile_count];
    for (i, &tri) in triangles.iter().enumerate() {
        if i % CHUNK == 0 {
            check_cancel(cancel)?;
        }
        let [a, b, c] = tri.map(|index| vertices.get(index as usize));
        let [Some(a), Some(b), Some(c)] = [a, b, c] else {
            return Err(io::Error::other("invalid generated triangle index"));
        };
        if tri[0] == tri[1] || tri[1] == tri[2] || tri[2] == tri[0] {
            continue;
        }
        let tile = if tiles.len() == 1 {
            0
        } else {
            (0..3).fold(0, |tile, axis| {
                let center =
                    ((a[axis] - low[axis]) + (b[axis] - low[axis]) + (c[axis] - low[axis])) / 3.;
                tile * GRID + ((center / extent * GRID as f32) as usize).min(GRID - 1)
            })
        };
        tiles[tile].push(tri);
    }
    let target = triangles.len().div_ceil(REDUCTION).max(FLOOR);
    let mut processed = 0;
    let mut percent = 0;
    let mut indices = Vec::<[u32; 3]>::new();
    let mut output = Vec::new();
    for tile in tiles {
        for chunk in tile.chunks(CHUNK) {
            check_cancel(cancel)?;
            indices.resize(chunk.len(), [0; 3]);
            let desired = ((chunk.len() as u64 * target as u64).div_ceil(triangles.len() as u64)
                as usize)
                .max(1);
            let count = simplify(
                indices.as_flattened_mut(),
                chunk.as_flattened(),
                chunk.len() * 3,
                vertices.as_flattened(),
                vertices.len(),
                12,
                desired * 3,
                extent * RELATIVE_ERROR,
                SIMPLIFY_SPARSE
                    | SIMPLIFY_LOCK_BORDER
                    | SIMPLIFY_ERROR_ABSOLUTE
                    | SIMPLIFY_PRESERVE_FOLDS,
                None,
            )
            .map_err(io::Error::other)?;
            output.extend_from_slice(&indices[..count / 3]);
            processed += chunk.len();
            let current = processed * 100 / triangles.len();
            if current != percent {
                percent = current;
                progress(&format!("Preserving detail · {percent}%"));
            }
        }
    }
    check_cancel(cancel)?;
    if output.is_empty() || output.len() >= triangles.len() {
        return Ok(None);
    }
    let mut remap = vec![u32::MAX; vertices.len()];
    let mut points = Vec::new();
    for tri in &mut output {
        for index in tri {
            let id = *index as usize;
            if remap[id] == u32::MAX {
                remap[id] = points.len() as u32;
                points.push(vertices[id]);
            }
            *index = remap[id];
        }
    }
    Ok(Some(Geometry {
        vertices: points,
        triangles: output,
    }))
}

pub(super) fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
    }
    Ok(())
}

fn nondegenerate(points: &[Vec3], [a, b, c]: [usize; 3]) -> bool {
    if a == b || b == c || c == a {
        return false;
    }
    let area = (points[b] - points[a]).cross(points[c] - points[a]);
    area.is_finite() && area.length_squared() > 0.0
}

fn point(p: [f32; 3]) -> Vec3 {
    Vec3::from_array(p.map(f64::from))
}

pub(super) fn recombine(vertices: &[[f32; 3]], triangles: &[[u32; 3]]) -> io::Result<PolyMesh> {
    let vertices: Vec<_> = vertices.iter().copied().map(point).collect();
    let mut faces = Vec::with_capacity(triangles.len());
    for tri in triangles {
        let tri = tri.map(|i| i as usize);
        if tri.iter().any(|&i| i >= vertices.len()) {
            return Err(io::Error::other("invalid generated triangle index"));
        }
        // Marching cubes can emit zero-area faces at coincident samples.
        if nondegenerate(&vertices, tri) {
            faces.push(tri);
        }
    }
    autoremesher::recombine(TriMesh {
        vertices,
        triangles: faces,
    })
    .map_err(io::Error::other)
}

// Collapse edges rather than welding nearby surfaces across a thin shell.
// If the error bound prevents reaching the budget, use the tiled fallback.
fn condition(
    vertices: &[[f32; 3]],
    triangles: &[[u32; 3]],
    cancel: &AtomicBool,
    budget: usize,
) -> io::Result<TriMesh> {
    let mut low = Vec3::splat(f64::INFINITY);
    let mut high = Vec3::splat(f64::NEG_INFINITY);
    for (i, &p) in vertices.iter().enumerate() {
        if i % 65536 == 0 {
            check_cancel(cancel)?;
        }
        let p = point(p);
        if !p.is_finite() {
            return Err(io::Error::other("non-finite generated vertex"));
        }
        low = low.min(p);
        high = high.max(p);
    }
    let extent = (high - low).max_element();
    if !extent.is_finite() || extent <= 0.0 {
        return Err(io::Error::other("empty or flat bounds"));
    }
    if triangles.len() > INPUT_TRIANGLES * 16 {
        return Err(io::Error::other("mesh requires tiled simplification"));
    }
    for (i, tri) in triangles.iter().enumerate() {
        if i % 65536 == 0 {
            check_cancel(cancel)?;
        }
        if tri.iter().any(|&v| v as usize >= vertices.len()) {
            return Err(io::Error::other("invalid generated triangle index"));
        }
    }
    let mut reduced;
    let triangles = if triangles.len() > budget {
        use meshoptimizer::{simplify, SIMPLIFY_LOCK_BORDER, SIMPLIFY_PRESERVE_FOLDS};
        reduced = vec![[0; 3]; triangles.len()];
        let count = simplify(
            reduced.as_flattened_mut(),
            triangles.as_flattened(),
            triangles.len() * 3,
            vertices.as_flattened(),
            vertices.len(),
            12,
            budget * 3,
            0.001,
            SIMPLIFY_LOCK_BORDER | SIMPLIFY_PRESERVE_FOLDS,
            None,
        )
        .map_err(io::Error::other)?;
        if count > budget * 3 {
            return Err(io::Error::other("cannot safely reach remesher budget"));
        }
        &reduced[..count / 3]
    } else {
        triangles
    };
    check_cancel(cancel)?;
    let mut input = TriMesh::default();
    let mut remap = HashMap::new();
    let mut unique = HashSet::new();
    for &tri in triangles {
        let tri = tri.map(|v| {
            *remap.entry(v).or_insert_with(|| {
                let id = input.vertices.len();
                input.vertices.push(point(vertices[v as usize]));
                id
            })
        });
        let mut key = tri;
        key.sort_unstable();
        if nondegenerate(&input.vertices, tri) && unique.insert(key) {
            input.triangles.push(tri);
        }
    }
    Ok(input)
}

fn clip_polygon(points: &[Vec3], face: &[usize], out: &mut Vec<[u32; 3]>) -> io::Result<()> {
    // Use the dominant projection and preserve winding. Some remesher cleanup
    // passes emit concave n-gons, for which a triangle fan can overlap.
    let origin = points[face[0]];
    let normal: Vec3 = face[1..]
        .windows(2)
        .map(|p| (points[p[0]] - origin).cross(points[p[1]] - origin))
        .sum();
    let axis = normal.abs().max_position();
    let sign = normal[axis].signum();
    let project = |i| {
        let p: Vec3 = points[i] - origin;
        Vec2::new(p[(axis + 1) % 3], p[(axis + 2) % 3])
    };
    let turn = |a: Vec2, b: Vec2, c: Vec2| sign * (b - a).perp_dot(c - a);
    let mut face = face.to_vec();
    while face.len() > 3 {
        let n = face.len();
        let ear = (0..n).find_map(|i| {
            let tri = [face[i], face[(i + 1) % n], face[(i + 2) % n]];
            let [a, b, c] = tri.map(project);
            (turn(a, b, c) > 0.0
                && !face.iter().copied().any(|j| {
                    let p = project(j);
                    !tri.contains(&j)
                        && turn(a, b, p) >= 0.0
                        && turn(b, c, p) >= 0.0
                        && turn(c, a, p) >= 0.0
                }))
            .then_some(((i + 1) % n, tri))
        });
        let Some((middle, tri)) = ear else {
            return Err(io::Error::other("could not triangulate remeshed polygon"));
        };
        out.push(tri.map(|i| i as u32));
        face.remove(middle);
    }
    let tri = [face[0], face[1], face[2]];
    if nondegenerate(points, tri) {
        out.push(tri.map(|i| i as u32));
    }
    Ok(())
}

fn triangulate(mut poly: PolyMesh) -> io::Result<Retopology> {
    poly.validate().map_err(io::Error::other)?;
    let mut triangles = Vec::with_capacity(poly.faces.len() * 2);
    let mut rejected = 0;
    poly.faces.retain(|face| {
        let old_len = triangles.len();
        let pair = match face.as_slice() {
            &[a, b, c] => [[a, b, c], [a, a, a]],
            &[a, b, c, d] => {
                let diagonal_ac = [[a, b, c], [a, c, d]];
                let diagonal_bd = [[a, b, d], [b, c, d]];
                let score = |pair: [[usize; 3]; 2]| {
                    pair.map(|[a, b, c]| {
                        let p = &poly.vertices;
                        (p[b] - p[a]).cross(p[c] - p[a]).length_squared()
                    })
                    .into_iter()
                    .fold(f64::INFINITY, f64::min)
                };
                if score(diagonal_ac) >= score(diagonal_bd) {
                    diagonal_ac
                } else {
                    diagonal_bd
                }
            }
            face => {
                if clip_polygon(&poly.vertices, face, &mut triangles).is_err()
                    || triangles.len() - old_len != face.len() - 2
                {
                    // A malformed n-gon must not discard the other islands.
                    triangles.truncate(old_len);
                    rejected += 1;
                    return false;
                }
                return true;
            }
        };
        triangles.extend(
            pair.into_iter()
                .filter(|&tri| nondegenerate(&poly.vertices, tri))
                .map(|tri| tri.map(|i| i as u32)),
        );
        if triangles.len() - old_len != face.len() - 2 {
            triangles.truncate(old_len);
            rejected += 1;
            return false;
        }
        true
    });
    if rejected != 0 {
        return Err(io::Error::other(format!(
            "AutoRemesher returned {rejected} untriangulable polygons"
        )));
    }
    Ok(Retopology {
        geometry: compact(&poly.vertices, triangles),
        polygons: poly,
    })
}

fn compact(points: &[Vec3], mut triangles: Vec<[u32; 3]>) -> Geometry {
    let mut vertices = Vec::new();
    let mut remap = vec![u32::MAX; points.len()];
    for tri in &mut triangles {
        for i in tri {
            let id = *i as usize;
            if remap[id] == u32::MAX {
                remap[id] = vertices.len() as u32;
                vertices.push(points[id].to_array().map(|v| v as f32));
            }
            *i = remap[id];
        }
    }
    Geometry {
        vertices,
        triangles,
    }
}

fn solve(
    input: &TriMesh,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(&str),
) -> io::Result<Retopology> {
    let options = Options {
        target_quads: TARGET_QUADS.min((input.triangles.len() / 3).max(1)),
        ..Options::default()
    };
    check_cancel(cancel)?;
    let mut last = String::new();
    let output = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        autoremesher::remesh_preserving(input, &options, &mut |fraction: f64, name: &str| {
            let message = format!("{name} · {}%", (fraction * 100.).round() as u32);
            if message != last && !cancel.load(Ordering::Relaxed) {
                progress(&message);
                last = message;
            }
        })
    }))
    .map_err(|_| io::Error::other("AutoRemesher panicked in its solver"));
    let output = output.and_then(|result| result.map_err(io::Error::other));
    check_cancel(cancel)?;
    triangulate(output?.mesh)
}

struct Surface<'a> {
    low: Vec3,
    high: Vec3,
    faces: SurfaceFaces<'a>,
}

enum SurfaceFaces<'a> {
    Leaf(&'a [[Vec3; 3]]),
    Branch(Box<[Surface<'a>; 2]>),
}

impl<'a> Surface<'a> {
    fn new(faces: &'a mut [[Vec3; 3]]) -> Self {
        let (low, high) = faces.iter().flatten().fold(
            (Vec3::splat(f64::INFINITY), Vec3::splat(f64::NEG_INFINITY)),
            |(low, high), &p| (low.min(p), high.max(p)),
        );
        let faces = if faces.len() <= 8 {
            SurfaceFaces::Leaf(faces)
        } else {
            let extent = (high - low).to_array();
            let axis = (0..3)
                .max_by(|&a, &b| extent[a].total_cmp(&extent[b]))
                .unwrap();
            let middle = faces.len() / 2;
            faces.select_nth_unstable_by(middle, |a, b| {
                let center = |face: &[Vec3; 3]| face.iter().map(|p| p[axis]).sum::<f64>();
                center(a).total_cmp(&center(b))
            });
            let (left, right) = faces.split_at_mut(middle);
            SurfaceFaces::Branch(Box::new([Self::new(left), Self::new(right)]))
        };
        Self { low, high, faces }
    }

    fn covers(&self, point: Vec3, tolerance_squared: f64) -> bool {
        if point.distance_squared(point.clamp(self.low, self.high)) > tolerance_squared {
            return false;
        }
        match &self.faces {
            SurfaceFaces::Branch(children) => children
                .iter()
                .any(|child| child.covers(point, tolerance_squared)),
            SurfaceFaces::Leaf(faces) => faces.iter().any(|&[a, b, c]| {
                let normal = (b - a).cross(c - a);
                let height = (point - a).dot(normal);
                let inside = [(a, b), (b, c), (c, a)]
                    .iter()
                    .all(|&(u, v)| (v - u).cross(point - u).dot(normal) >= 0.);
                if inside && normal.length_squared() > 0. {
                    height * height <= tolerance_squared * normal.length_squared()
                } else {
                    [(a, b), (b, c), (c, a)].iter().any(|&(u, v)| {
                        let edge = v - u;
                        let t = ((point - u).dot(edge) / edge.length_squared()).clamp(0., 1.);
                        point.distance_squared(u + t * edge) <= tolerance_squared
                    })
                }
            }),
        }
    }
}

fn check_surface(
    vertices: &[[f32; 3]],
    triangles: &[[u32; 3]],
    candidate: &Geometry,
    cancel: &AtomicBool,
) -> io::Result<()> {
    // A smaller valid mesh is not necessarily the same surface. Compare against the
    // untouched input, not the simplified mesh that went into the solver.
    let as_face = |vertices: &[[f32; 3]], tri: [u32; 3]| {
        tri.map(|i| Vec3::from_array(vertices[i as usize].map(f64::from)))
    };
    let mut faces: Vec<_> = candidate
        .triangles
        .iter()
        .map(|&tri| as_face(&candidate.vertices, tri))
        .collect();
    let double_area = |[a, b, c]: [Vec3; 3]| (b - a).cross(c - a).length();
    let candidate_area: f64 = faces.iter().copied().map(double_area).sum();
    let mut source_area = 0.;
    let mut low = Vec3::splat(f64::INFINITY);
    let mut high = Vec3::splat(f64::NEG_INFINITY);
    for chunk in triangles.chunks(16_384) {
        check_cancel(cancel)?;
        for &tri in chunk {
            let face = as_face(vertices, tri);
            source_area += double_area(face);
            for p in face {
                low = low.min(p);
                high = high.max(p);
            }
        }
    }
    let area_ratio = candidate_area / source_area;
    if !(0.95..=1.05).contains(&area_ratio) {
        return Err(io::Error::other(format!(
            "AutoRemesher changed surface area ({:.1}% of input)",
            area_ratio * 100.
        )));
    }
    let surface = Surface::new(&mut faces);
    let tolerance_squared = ((high - low).max_element() * 0.0025).powi(2);
    // Probe original face interiors as well as their corners so holes cannot hide
    // behind a matching bounding box or surviving isolated vertices.
    for chunk in triangles.chunks(triangles.len().div_ceil(100_000).max(1)) {
        check_cancel(cancel)?;
        let [a, b, c] = as_face(vertices, chunk[chunk.len() / 2]);
        if double_area([a, b, c]) > 0.
            && [a, b, c, (a + b + c) / 3.]
                .into_iter()
                .any(|point| !surface.covers(point, tolerance_squared))
        {
            return Err(io::Error::other("AutoRemesher lost input surface coverage"));
        }
    }
    Ok(())
}

pub(super) fn remesh(
    vertices: &[[f32; 3]],
    triangles: &[[u32; 3]],
    cancel: &AtomicBool,
    mut progress: impl FnMut(&str),
) -> io::Result<Retopology> {
    check_cancel(cancel)?;
    progress("Preparing geometry");
    let input = condition(vertices, triangles, cancel, INPUT_TRIANGLES)?;
    let result = solve(&input, cancel, &mut progress)?;
    if result.geometry.triangles.is_empty() {
        return Err(io::Error::other("AutoRemesher returned no faces"));
    }
    check_cancel(cancel)?;
    // Both positions and triangle indices occupy 12 bytes per element.
    if result.geometry.vertices.len() + result.geometry.triangles.len()
        >= vertices.len() + triangles.len()
    {
        return Err(io::Error::other("quad reconstruction increased mesh size"));
    }
    progress("Checking surface coverage");
    check_surface(vertices, triangles, &result.geometry, cancel)?;
    if !result.polygons.faces.iter().any(|face| face.len() == 4) {
        return Err(io::Error::other("AutoRemesher returned no quads"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_skips_collapsed_samples_without_welding_thin_shells() {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for z in [0.0, 0.000001] {
            let i = vertices.len() as u32;
            vertices.extend([[0., 0., z], [1., 0., z], [1., 1., z], [0., 1., z]]);
            triangles.extend([[i, i + 1, i + 2], [i, i + 2, i + 3], [i, i, i + 1]]);
        }
        let mesh = recombine(&vertices, &triangles).unwrap();
        assert_eq!(mesh.faces, [[0, 1, 2, 3], [4, 5, 6, 7]]);
    }

    #[test]
    fn cleanup_discards_duplicate_and_degenerate_faces() {
        let vertices = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let faces = [[0, 1, 2], [2, 1, 0], [1, 1, 2]];
        let input = condition(&vertices, &faces, &AtomicBool::new(false), INPUT_TRIANGLES).unwrap();
        assert_eq!(input.triangles, [[0, 1, 2]]);
        assert!(condition(
            &vertices,
            &[[0, 1, 3]],
            &AtomicBool::new(false),
            INPUT_TRIANGLES
        )
        .is_err());
    }

    #[test]
    fn thin_layers_are_not_welded_to_meet_budget() {
        let mut vertices = Vec::new();
        let mut faces = Vec::new();
        for z in [0., 0.00001] {
            let i = vertices.len() as u32;
            vertices.extend([
                [0., 0., z],
                [1., 0., z],
                [1., 1., z],
                [0., 1., z],
                [0.5, 0.5, z],
            ]);
            for j in 0..4 {
                faces.push([i + j, i + (j + 1) % 4, i + 4]);
            }
        }
        let input = condition(&vertices, &faces, &AtomicBool::new(false), 4).unwrap();
        assert_eq!(input.triangles.len(), 4);
        assert_eq!(input.vertices.len(), 8);
        assert_eq!(input.vertices.iter().filter(|p| p.z == 0.).count(), 4);
    }

    #[test]
    fn conflicting_faces_reject_the_whole_solve() {
        let input = TriMesh {
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            triangles: vec![[0, 1, 2], [0, 1, 3]],
        };
        assert!(solve(&input, &AtomicBool::new(false), &mut |_| {}).is_err());
    }

    #[test]
    fn cleanup_honors_cancellation_before_starting() {
        let error = remesh(&[], &[], &AtomicBool::new(true), |_| panic!("started"))
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn surface_check_rejects_missing_panels_even_with_matching_area_and_bounds() {
        let vertices = vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [0.5, 0.5, 0.],
        ];
        let input = [[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]];
        let mut candidate = Geometry {
            vertices: vertices.clone(),
            triangles: vec![[0, 1, 2], [2, 3, 0]],
        };
        let cancel = AtomicBool::new(false);
        check_surface(&vertices, &input, &candidate, &cancel).unwrap();

        candidate.triangles = vec![[0, 1, 2], [0, 1, 2]];
        assert!(check_surface(&vertices, &input, &candidate, &cancel)
            .unwrap_err()
            .to_string()
            .contains("coverage"));

        candidate.triangles.pop();
        assert!(check_surface(&vertices, &input, &candidate, &cancel)
            .unwrap_err()
            .to_string()
            .contains("area"));
    }

    #[test]
    fn concave_polygon_triangulates_without_overlap() {
        let vertices = [
            Vec3::new(0., 0., 0.),
            Vec3::new(2., 0., 0.),
            Vec3::new(2., 2., 0.),
            Vec3::new(1., 1., 0.),
            Vec3::new(0., 2., 0.),
        ];
        let mut triangles = Vec::new();
        clip_polygon(&vertices, &[0, 1, 2, 3, 4], &mut triangles).unwrap();
        assert_eq!(triangles.len(), 3);
        let double_area: f64 = triangles
            .into_iter()
            .map(|tri| {
                let [a, b, c] = tri.map(|i| vertices[i as usize]);
                let area = (b - a).cross(c - a).z;
                assert!(area > 0.);
                area
            })
            .sum();
        assert_eq!(double_area, 6.);
    }

    #[test]
    fn untriangulable_face_rejects_partial_output() {
        let poly = PolyMesh {
            vertices: vec![
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                Vec3::X * 2.,
                Vec3::X * 3.,
                Vec3::X * 4.,
            ],
            faces: vec![vec![0, 1, 3, 4, 5], vec![0, 1, 2]],
        };
        assert!(triangulate(poly).is_err());
    }

    #[test]
    fn triangulation_keeps_quad_topology_for_export() {
        let result = triangulate(PolyMesh {
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y],
            faces: vec![vec![0, 1, 2, 3]],
        })
        .unwrap();
        assert_eq!(result.geometry.triangles, [[0, 1, 2], [0, 2, 3]]);
        assert_eq!(result.polygons.faces, [vec![0, 1, 2, 3]]);
    }

    #[test]
    fn cleanup_rejects_excessive_deviation_on_a_closed_surface() {
        use std::f32::consts::TAU;
        let n = 40u32;
        let mut vertices = Vec::new();
        let mut faces = Vec::new();
        let index = |x, y| (x % n) * n + y % n;
        for x in 0..n {
            for y in 0..n {
                let (sa, ca) = (TAU * x as f32 / n as f32).sin_cos();
                let (sb, cb) = (TAU * y as f32 / n as f32).sin_cos();
                vertices.push([(2. + cb) * ca, (2. + cb) * sa, sb]);
                let [a, b, c, d] = [
                    index(x, y),
                    index(x + 1, y),
                    index(x + 1, y + 1),
                    index(x, y + 1),
                ];
                faces.extend([[a, b, c], [a, c, d]]);
            }
        }
        let mut progress = Vec::new();
        let error = remesh(&vertices, &faces, &AtomicBool::new(false), |label| {
            progress.push(label.to_owned());
        })
        .err()
        .expect("the coarse retopology should not pass the fidelity check");
        assert_eq!(
            error.to_string(),
            "AutoRemesher lost input surface coverage"
        );
        assert_eq!(progress.last().unwrap(), "Checking surface coverage");
    }

    #[test]
    #[ignore = "requires ARCANA_TEST_OVERSIZED_TRIPOSG pointing to a large local TripoSG GLB"]
    fn cleanup_reduces_an_actual_export() {
        let path = std::env::var_os("ARCANA_TEST_OVERSIZED_TRIPOSG").unwrap();
        let bytes = std::fs::read(path).unwrap();
        let byte_count = bytes.len();
        let glb = gltf::binary::Glb::from_slice(&bytes).unwrap();
        let doc = gltf::Gltf::from_slice(&glb.json).unwrap();
        let mesh = doc.meshes().next().unwrap();
        let primitive = mesh.primitives().next().unwrap();
        let reader = primitive.reader(|_| glb.bin.as_deref());
        let vertices: Vec<_> = reader.read_positions().unwrap().collect();
        let mut indices = reader.read_indices().unwrap().into_u32();
        let faces: Vec<_> =
            std::iter::from_fn(|| Some([indices.next()?, indices.next()?, indices.next()?]))
                .collect();
        drop(bytes);

        let start = std::time::Instant::now();
        let mut latest = String::new();
        let cleaned = preserve_detail(&vertices, &faces, &AtomicBool::new(false), |label| {
            let stage = label.split(" · ").next().unwrap();
            if latest != stage {
                eprintln!("{:.1?}: {label}", start.elapsed());
                latest = stage.to_owned();
            }
        })
        .unwrap()
        .expect("smaller cleaned mesh");
        let cleaned = triposg::mesh::Mesh {
            vertices: cleaned.vertices,
            triangles: cleaned.triangles,
        };
        let mut exported = Vec::new();
        triposg::mesh::write_glb_to(&mut exported, &cleaned).unwrap();
        let exported = super::super::trellis_mesh::smooth_generated_glb(&exported).unwrap();
        eprintln!(
            "{} → {} triangles, {} → {} bytes in {:.1?}",
            faces.len(),
            cleaned.triangles.len(),
            byte_count,
            exported.len(),
            start.elapsed()
        );
        assert!(exported.len() < byte_count / 5);
        assert!(cleaned.triangles.len() >= faces.len().div_ceil(16));
        let glb = gltf::Gltf::from_slice(&exported).unwrap();
        let primitive = glb.meshes().next().unwrap().primitives().next().unwrap();
        let normals = primitive
            .reader(|_| glb.blob.as_deref())
            .read_normals()
            .unwrap();
        assert_eq!(normals.len(), cleaned.vertices.len());
        assert!(normals.into_iter().all(|normal| {
            (bevy::math::Vec3::from_array(normal).length_squared() - 1.).abs() < 1e-5
        }));
        if let Some(path) = std::env::var_os("ARCANA_TEST_REMESH_OUTPUT") {
            use std::io::Write as _;

            std::fs::File::create_new(path)
                .unwrap()
                .write_all(&exported)
                .unwrap();
        }
    }
}
