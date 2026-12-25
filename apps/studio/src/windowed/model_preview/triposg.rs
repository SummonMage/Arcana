//! Bounded, geometry-only preview for oversized local TripoSG exports.
use std::{
    collections::HashSet,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
};

use gltf::accessor::{DataType, Dimensions};
use triposg::mesh::{write_glb_to, Mesh};

const TRIANGLE_LIMIT: usize = 800_000;
const MAX_JSON_BYTES: usize = 64 * 1024;

fn read_document(file: &mut BufReader<File>, len: u64) -> Result<(gltf::Gltf, u64), String> {
    let mut header = [0; 20];
    read(file, &mut header)?;
    let json_len = word(&header[12..]) as usize;
    let unsupported = || "The oversized GLB is not a supported TripoSG export.".to_string();
    if &header[..8] != b"glTF\x02\0\0\0"
        || u64::from(word(&header[8..])) != len
        || &header[16..] != b"JSON"
        || !(1..=MAX_JSON_BYTES).contains(&json_len)
    {
        return Err(unsupported());
    }
    let mut json = vec![0; json_len];
    read(file, &mut json)?;
    let mut doc =
        gltf::Gltf::from_slice_without_validation(&json).map_err(|error| error.to_string())?;
    // gltf's validator reads POSITION before checking its accessor index.
    let json = doc.document.into_json();
    let position = gltf::json::validation::Checked::Valid(gltf::Semantic::Positions);
    if json
        .meshes
        .iter()
        .flat_map(|mesh| &mesh.primitives)
        .any(|primitive| {
            primitive
                .attributes
                .get(&position)
                .is_some_and(|index| index.value() >= json.accessors.len())
        })
    {
        return Err(unsupported());
    }
    doc.document = gltf::Document::from_json(json).map_err(|error| error.to_string())?;
    Ok((doc, 28 + json_len as u64))
}

pub(super) fn document(file: File) -> Result<gltf::Gltf, String> {
    let len = file.metadata().map_err(|error| error.to_string())?.len();
    read_document(&mut BufReader::new(file), len).map(|(doc, _)| doc)
}

pub(super) fn proxy(file: File) -> Result<(Vec<u8>, [[f32; 3]; 2]), String> {
    let len = file.metadata().map_err(|error| error.to_string())?.len();
    let mut file = BufReader::new(file);
    let (doc, start) = read_document(&mut file, len)?;
    let unsupported = || "The oversized GLB is not a supported TripoSG export.".to_string();
    let mut bin_header = [0; 8];
    read(&mut file, &mut bin_header)?;
    let bin_len = u64::from(word(&bin_header));
    if &bin_header[4..] != b"BIN\0" || start + bin_len != len {
        return Err(unsupported());
    }
    let mut meshes = doc.meshes();
    let mesh = meshes.next().ok_or_else(unsupported)?;
    let mut primitives = mesh.primitives();
    let primitive = primitives.next().ok_or_else(unsupported)?;
    if meshes.next().is_some()
        || primitives.next().is_some()
        || primitive.mode() != gltf::mesh::Mode::Triangles
    {
        return Err(unsupported());
    }
    let positions = primitive
        .get(&gltf::Semantic::Positions)
        .ok_or_else(unsupported)?;
    let indices = primitive.indices().ok_or_else(unsupported)?;
    let layout = |accessor: &gltf::Accessor<'_>, ty, dim, stride| {
        let view = accessor.view()?;
        let offset = view.offset().checked_add(accessor.offset())?;
        let bytes = accessor.count().checked_mul(stride)?;
        (accessor.data_type() == ty
            && accessor.dimensions() == dim
            && accessor.sparse().is_none()
            && !accessor.normalized()
            && matches!(view.buffer().source(), gltf::buffer::Source::Bin)
            && view.stride().unwrap_or(stride) == stride
            && accessor.offset().checked_add(bytes)? <= view.length()
            && offset.checked_add(bytes)? as u64 <= bin_len)
            .then_some(start + offset as u64)
    };
    let pos = layout(&positions, DataType::F32, Dimensions::Vec3, 12).ok_or_else(unsupported)?;
    let idx = layout(&indices, DataType::U32, Dimensions::Scalar, 4).ok_or_else(unsupported)?;
    if positions.count() == 0 || indices.count() % 3 != 0 {
        return Err(unsupported());
    }
    let bbox = primitive.bounding_box();
    let [min, max] = [bbox.min, bbox.max];
    let extent = std::array::from_fn::<_, 3, _>(|i| max[i] - min[i]);
    let span = extent.into_iter().fold(0.0f32, f32::max);
    if extent.iter().any(|d| !d.is_finite() || *d < 0.0) || span == 0.0 {
        return Err(unsupported());
    }

    // Try progressively coarser spatial clusters if the triangle budget is
    // exceeded. Only the viewport proxy changes; the original stays on disk.
    for grid in [96, 48, 24, 12] {
        let mut clusters = vec![[0.0f32; 4]; grid * grid * grid];
        let mut remap = Vec::with_capacity(positions.count());
        seek(&mut file, pos)?;
        let mut invalid = false;
        triples(&mut file, positions.count(), |words| {
            let point = words.map(f32::from_bits);
            if point.iter().any(|v| !v.is_finite()) {
                invalid = true;
                return false;
            }
            let [x, y, z] = std::array::from_fn(|i| {
                (((point[i] - min[i]) / span * grid as f32) as usize).min(grid - 1)
            });
            let id = x + grid * (y + grid * z);
            let sum = &mut clusters[id];
            for i in 0..3 {
                sum[i] += point[i];
            }
            sum[3] += 1.0;
            remap.push(id as u32);
            true
        })?;
        if invalid {
            return Err(unsupported());
        }

        seek(&mut file, idx)?;
        let mut mesh = Mesh::default();
        let mut seen = HashSet::new();
        let mut vertex_ids = vec![u32::MAX; clusters.len()];
        let completed = triples(&mut file, indices.count() / 3, |[a, b, c]| {
            let (Some(&a), Some(&b), Some(&c)) = (
                remap.get(a as usize),
                remap.get(b as usize),
                remap.get(c as usize),
            ) else {
                invalid = true;
                return false;
            };
            if a == b || b == c || a == c {
                return true;
            }
            let mut key = [a, b, c];
            key.sort_unstable();
            if seen.insert(key) {
                if mesh.triangles.len() == TRIANGLE_LIMIT {
                    return false;
                }
                mesh.triangles.push([a, b, c].map(|id| {
                    let id = id as usize;
                    let vertex = &mut vertex_ids[id];
                    if *vertex == u32::MAX {
                        let [x, y, z, n] = clusters[id];
                        *vertex = mesh.vertices.len() as u32;
                        mesh.vertices.push([x / n, y / n, z / n]);
                    }
                    *vertex
                }));
            }
            true
        })?;
        if invalid {
            return Err(unsupported());
        }
        if completed && !mesh.triangles.is_empty() {
            let mut bytes = Vec::new();
            write_glb_to(&mut bytes, &mesh).map_err(|error| error.to_string())?;
            return Ok((bytes, [min, max]));
        }
    }
    Err("Could not build a viewport preview. The full GLB is still on disk.".into())
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

fn read(file: &mut impl Read, bytes: &mut [u8]) -> Result<(), String> {
    file.read_exact(bytes).map_err(|error| error.to_string())
}

fn seek(file: &mut impl Seek, offset: u64) -> Result<(), String> {
    file.seek(SeekFrom::Start(offset))
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn triples(
    file: &mut impl Read,
    count: usize,
    mut visit: impl FnMut([u32; 3]) -> bool,
) -> Result<bool, String> {
    let mut buffer = [0; 4096 * 12];
    for chunk in (0..count).step_by(4096) {
        let bytes = &mut buffer[..(count - chunk).min(4096) * 12];
        read(file, bytes)?;
        for triple in bytes.chunks_exact(12) {
            if !visit([word(triple), word(&triple[4..]), word(&triple[8..])]) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_deduplicates_and_drops_collapsed_triangles() {
        let mut file = tempfile::tempfile().unwrap();
        let source = Mesh {
            vertices: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0.001, 0., 0.]],
            triangles: vec![[0, 1, 2], [3, 1, 2], [0, 1, 3]],
        };
        write_glb_to(&mut file, &source).unwrap();
        file.rewind().unwrap();
        let (bytes, bounds) = proxy(file).unwrap();
        assert_eq!(bounds, [[0., 0., 0.], [1., 1., 0.]]);
        let glb = gltf::Gltf::from_slice(&bytes).unwrap();
        let mesh = glb.meshes().next().unwrap();
        let primitive = mesh.primitives().next().unwrap();
        let reader = primitive.reader(|_| glb.blob.as_deref());
        assert_eq!(
            reader.read_positions().unwrap().collect::<Vec<_>>(),
            [[0.0005, 0., 0.], [1., 0., 0.], [0., 1., 0.]]
        );
        assert_eq!(
            reader
                .read_indices()
                .unwrap()
                .into_u32()
                .collect::<Vec<_>>(),
            [0, 1, 2]
        );
    }

    #[test]
    fn proxy_rejects_out_of_range_triangle_indices() {
        use std::io::Write;

        let mut file = tempfile::tempfile().unwrap();
        let source = Mesh {
            vertices: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            triangles: vec![[0, 1, 2]],
        };
        write_glb_to(&mut file, &source).unwrap();
        file.seek(SeekFrom::End(-4)).unwrap();
        file.write_all(&3u32.to_le_bytes()).unwrap();
        file.rewind().unwrap();
        assert!(proxy(file).is_err());
    }
}
