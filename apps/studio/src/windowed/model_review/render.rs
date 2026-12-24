//! CPU contact sheet: front (+Z), right side (+X), back (−Z), and perspective
//! (+X/+Y/+Z), in reading order. The first three panels share an orthographic
//! scale. GLB coordinates are +Y up; world extents are reported in meters.

use arcana_content::{validate, ContentFormat};
use bevy::math::{DMat4, DVec3};
use serde_json::{json, Value};

const PANEL: usize = 224;
const GUTTER: usize = 4;
const SHEET: usize = 2 * PANEL + 3 * GUTTER;
const BACKGROUND: [u8; 3] = [28, 34, 44];
// Worst-case pixel candidates per view (before depth/coverage tests).
const PIXEL_BUDGET: usize = 8_000_000;

struct Vertex {
    position: DVec3,
    color: [f32; 4],
}

struct Face {
    indices: [usize; 3],
    material: [f32; 4],
    alpha: gltf::material::AlphaMode,
    cutoff: f32,
}

struct Mesh {
    vertices: Vec<Vertex>,
    faces: Vec<Face>,
    min: DVec3,
    max: DVec3,
}

/// Count triangle and POSITION entries in the selected scene, including
/// instances. Bounds cover the transformed, referenced positions only.
pub(super) fn render(bytes: &[u8]) -> Result<(Vec<u8>, Value), String> {
    let mut mesh = read_mesh(bytes)?;
    let dimensions = mesh.max - mesh.min;
    let metrics = json!({
        "triangles": mesh.faces.len(),
        "vertices": mesh.vertices.len(),
        "dimensions": dimensions.to_array(),
        "bounds_min": mesh.min.to_array(),
        "bounds_max": mesh.max.to_array(),
    });
    let center = mesh.min + dimensions * 0.5;
    let span = dimensions.max_element();
    if span <= 0.0 {
        return Err("GLB scene has no spatial extent".into());
    }
    for vertex in &mut mesh.vertices {
        vertex.position = (vertex.position - center) / span;
    }

    let mut pixels = vec![16; SHEET * SHEET * 3];
    let cameras = [
        (DVec3::Z, false),
        (DVec3::X, false),
        (DVec3::NEG_Z, false),
        (DVec3::new(1.5, 1.05, 2.0).normalize(), true),
    ];
    let srgb = std::array::from_fn(|i| {
        let linear = i as f64 / 1024.0;
        let encoded = if linear <= 0.003_130_8 {
            12.92 * linear
        } else {
            1.055 * linear.powf(1.0 / 2.4) - 0.055
        };
        (255.0 * encoded).round() as u8
    });
    for (view, (camera, perspective)) in cameras.into_iter().enumerate() {
        let (panel, resolution) = draw_view(&mesh, camera, perspective, &srgb);
        let x0 = GUTTER + (view % 2) * (PANEL + GUTTER);
        let y0 = GUTTER + (view / 2) * (PANEL + GUTTER);
        for y in 0..PANEL {
            for x in 0..PANEL {
                let dst = ((y0 + y) * SHEET + x0 + x) * 3;
                let src = (y * resolution / PANEL) * resolution + (x * resolution / PANEL);
                pixels[dst..dst + 3].copy_from_slice(&panel[src]);
            }
        }
    }

    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, SHEET as u32, SHEET as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let encode_error = |error: png::EncodingError| format!("encode contact sheet: {error}");
    let mut writer = encoder.write_header().map_err(encode_error)?;
    writer.write_image_data(&pixels).map_err(encode_error)?;
    writer.finish().map_err(encode_error)?;
    Ok((png, metrics))
}

fn read_mesh(bytes: &[u8]) -> Result<Mesh, String> {
    // The shared validator checks all buffer/accessor ranges, limits geometry
    // and scene instances, and rejects external resources and cyclic hierarchies.
    validate(ContentFormat::Glb, bytes).map_err(|error| error.to_string())?;
    let glb = gltf::Gltf::from_slice(bytes).map_err(|error| format!("read GLB: {error}"))?;
    let scene = glb
        .default_scene()
        .or_else(|| glb.scenes().next())
        .ok_or("GLB has no scene")?;
    let blob = glb.blob.as_deref().ok_or("GLB has no binary buffer")?;
    let mut mesh = Mesh {
        vertices: Vec::new(),
        faces: Vec::new(),
        min: DVec3::splat(f64::INFINITY),
        max: DVec3::splat(f64::NEG_INFINITY),
    };
    for node in scene.nodes() {
        read_node(node, DMat4::IDENTITY, blob, &mut mesh)?;
    }
    if mesh.faces.is_empty() {
        return Err("GLB scene has no triangles".into());
    }
    if !(mesh.max - mesh.min).is_finite() {
        return Err("GLB scene bounds exceed the supported numeric range".into());
    }
    Ok(mesh)
}

fn read_node(
    node: gltf::Node<'_>,
    parent: DMat4,
    blob: &[u8],
    mesh: &mut Mesh,
) -> Result<(), String> {
    let matrix = node
        .transform()
        .matrix()
        .map(|column| column.map(f64::from));
    if matrix.map(|column| column[3]) != [0.0, 0.0, 0.0, 1.0] {
        return Err("GLB node transform is not affine".into());
    }
    let world = parent * DMat4::from_cols_array_2d(&matrix);
    if let Some(model) = node.mesh() {
        for primitive in model.primitives() {
            let reader = primitive.reader(|_| Some(blob));
            let positions = reader.read_positions().ok_or("GLB is missing positions")?;
            let mut colors = reader.read_colors(0).map(|colors| colors.into_rgba_f32());
            let base = mesh.vertices.len();
            for position in positions {
                let position = world.transform_point3(DVec3::from_array(position.map(f64::from)));
                if !position.is_finite() {
                    return Err("GLB has a non-finite world-space position".into());
                }
                mesh.vertices.push(Vertex {
                    position,
                    color: colors.as_mut().and_then(Iterator::next).unwrap_or([1.0; 4]),
                });
            }

            let material = primitive.material();
            // Sculta colors are exported as linear base-color factors. Honor
            // COLOR_0 as a multiplier; this preview does not sample textures.
            let factor = if material.index().is_some() {
                material.pbr_metallic_roughness().base_color_factor()
            } else if colors.is_some() {
                [1.0; 4]
            } else {
                [0.46, 0.53, 0.65, 1.0]
            };
            let len = mesh.vertices.len() - base;
            if let Some(indices) = reader.read_indices() {
                let mut indices = indices.into_u32();
                while let Some(a) = indices.next() {
                    let b = indices.next().ok_or("incomplete GLB triangle")?;
                    let c = indices.next().ok_or("incomplete GLB triangle")?;
                    if [a, b, c].into_iter().any(|index| index as usize >= len) {
                        return Err("GLB triangle index is out of range".into());
                    }
                    add_face(
                        mesh,
                        [a, b, c].map(|index| base + index as usize),
                        &material,
                        factor,
                    );
                }
            } else {
                for a in (base..mesh.vertices.len()).step_by(3) {
                    add_face(mesh, [a, a + 1, a + 2], &material, factor);
                }
            }
        }
    }
    for child in node.children() {
        read_node(child, world, blob, mesh)?;
    }
    Ok(())
}

fn add_face(mesh: &mut Mesh, indices: [usize; 3], material: &gltf::Material<'_>, factor: [f32; 4]) {
    for index in indices {
        let position = mesh.vertices[index].position;
        mesh.min = mesh.min.min(position);
        mesh.max = mesh.max.max(position);
    }
    mesh.faces.push(Face {
        indices,
        material: factor,
        alpha: material.alpha_mode(),
        cutoff: material.alpha_cutoff().unwrap_or(0.5),
    });
}

#[derive(Clone, Copy)]
struct Rect {
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
}

impl Rect {
    fn for_triangle([a, b, c]: [DVec3; 3], resolution: usize) -> Option<Self> {
        let min = a.min(b).min(c);
        let max = a.max(b).max(c);
        let last = (resolution - 1) as f64;
        let left = (min.x - 0.5).ceil().max(0.0);
        let right = (max.x - 0.5).floor().min(last);
        let top = (min.y - 0.5).ceil().max(0.0);
        let bottom = (max.y - 0.5).floor().min(last);
        (left <= right && top <= bottom).then_some(Self {
            left: left as usize,
            right: right as usize,
            top: top as usize,
            bottom: bottom as usize,
        })
    }

    fn area(self) -> usize {
        (self.right - self.left + 1) * (self.bottom - self.top + 1)
    }
}

fn draw_view(
    mesh: &Mesh,
    camera: DVec3,
    perspective: bool,
    srgb: &[u8; 1025],
) -> (Vec<[u8; 3]>, usize) {
    let right = DVec3::Y.cross(camera).normalize();
    let up = camera.cross(right);
    let mut projected = Vec::with_capacity(mesh.vertices.len());
    let mut resolution = PANEL;
    loop {
        let scale = resolution as f64 * 0.84;
        let center = resolution as f64 * 0.5;
        projected.clear();
        projected.extend(mesh.vertices.iter().map(|vertex| {
            let position = vertex.position;
            let z = position.dot(camera);
            let (zoom, depth) = if perspective {
                let inv_z = 1.0 / (2.6 - z);
                (1.95 * inv_z, inv_z)
            } else {
                (1.0, z)
            };
            DVec3::new(
                center + position.dot(right) * zoom * scale,
                center - position.dot(up) * zoom * scale,
                depth,
            )
        }));
        let mut work = 0;
        for face in &mesh.faces {
            if let Some(rect) = Rect::for_triangle(face.indices.map(|i| projected[i]), resolution) {
                work += rect.area();
                if work > PIXEL_BUDGET {
                    break;
                }
            }
        }
        if work <= PIXEL_BUDGET {
            break;
        }
        // Preserve the entire scene at lower resolution instead of dropping
        // geometry based on triangle ordering when triangles heavily overlap.
        resolution /= 2;
    }

    let light = (camera + up * 0.55 - right * 0.35).normalize();
    let mut pixels = vec![BACKGROUND; resolution * resolution];
    let mut depth = vec![f64::NEG_INFINITY; pixels.len()];
    for face in &mesh.faces {
        let points = face.indices.map(|i| projected[i]);
        let Some(rect) = Rect::for_triangle(points, resolution) else {
            continue;
        };
        let [a, b, c] = points;
        let area = edge(a, b, c.x, c.y);
        if area.abs() < 1e-12 {
            continue;
        }
        let [p, q, r] = face.indices.map(|i| mesh.vertices[i].position);
        let mut normal = (q - p).cross(r - p).normalize_or_zero();
        if normal.dot(camera) < 0.0 {
            normal = -normal;
        }
        let shade = 0.42 + 0.58 * normal.dot(light).max(0.0);
        let colors = face.indices.map(|i| mesh.vertices[i].color);
        for y in rect.top..=rect.bottom {
            for x in rect.left..=rect.right {
                let px = x as f64 + 0.5;
                let py = y as f64 + 0.5;
                let w = [
                    edge(b, c, px, py) / area,
                    edge(c, a, px, py) / area,
                    edge(a, b, px, py) / area,
                ];
                if w.iter().any(|weight| *weight < -1e-9) {
                    continue;
                }
                let z = w[0] * a.z + w[1] * b.z + w[2] * c.z;
                let index = y * resolution + x;
                if z <= depth[index] {
                    continue;
                }
                let w = if perspective {
                    [w[0] * a.z / z, w[1] * b.z / z, w[2] * c.z / z]
                } else {
                    w
                };
                let channel = |i| {
                    f64::from(face.material[i])
                        * (w[0] * f64::from(colors[0][i])
                            + w[1] * f64::from(colors[1][i])
                            + w[2] * f64::from(colors[2][i]))
                };
                use gltf::material::AlphaMode;
                let opacity = match face.alpha {
                    AlphaMode::Opaque => 1.0,
                    AlphaMode::Mask if channel(3) < f64::from(face.cutoff) => continue,
                    AlphaMode::Mask => 1.0,
                    // Approximate transparent materials against the panel
                    // background; this preview does not sort transparent faces.
                    AlphaMode::Blend => channel(3).clamp(0.0, 1.0),
                };
                if opacity <= 0.0 {
                    continue;
                }
                pixels[index] = std::array::from_fn(|i| {
                    let linear = (shade * channel(i)).clamp(0.0, 1.0);
                    let lit = f64::from(srgb[(linear * 1024.0).round() as usize]);
                    (lit * opacity + f64::from(BACKGROUND[i]) * (1.0 - opacity)).round() as u8
                });
                depth[index] = z;
            }
        }
    }
    (pixels, resolution)
}

fn edge(a: DVec3, b: DVec3, x: f64, y: f64) -> f64 {
    (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn fixture() -> Vec<u8> {
        let points: [[f32; 3]; 4] = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        let mut bin = Vec::new();
        for component in points.into_iter().flatten() {
            bin.extend(component.to_le_bytes());
        }
        bin.extend([255, 12, 0, 255].repeat(4));
        // Four indexed faces.
        bin.extend([0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3]);
        let mut doc = serde_json::to_vec(&json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [
                {"translation": [10, -2, 5], "children": [1, 2]},
                {"mesh": 0, "translation": [1, 0, 0], "scale": [2, 3, 4]},
                {"mesh": 0, "translation": [-1, 0, 0], "scale": [-1, 1, 1]}
            ],
            "meshes": [{"primitives": [{
                "attributes": {"POSITION": 0, "COLOR_0": 1}, "indices": 2, "material": 0
            }]}],
            "materials": [{"pbrMetallicRoughness": {"baseColorFactor": [0.5, 1, 1, 1]}}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 48},
                {"buffer": 0, "byteOffset": 48, "byteLength": 16},
                {"buffer": 0, "byteOffset": 64, "byteLength": 12}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3",
                 "min": [0, 0, 0], "max": [1, 1, 1]},
                {"bufferView": 1, "componentType": 5121, "normalized": true,
                 "count": 4, "type": "VEC4"},
                {"bufferView": 2, "componentType": 5121, "count": 12, "type": "SCALAR"}
            ]
        }))
        .unwrap();
        doc.resize(doc.len().next_multiple_of(4), b' ');
        let mut glb = b"glTF".to_vec();
        glb.extend(2u32.to_le_bytes());
        glb.extend(((28 + doc.len() + bin.len()) as u32).to_le_bytes());
        glb.extend((doc.len() as u32).to_le_bytes());
        glb.extend(b"JSON");
        glb.extend(doc);
        glb.extend((bin.len() as u32).to_le_bytes());
        glb.extend(b"BIN\0");
        glb.extend(bin);
        glb
    }

    #[test]
    fn renders_four_colored_views_and_reports_world_space_instances() {
        let bytes = fixture();
        let (png, metrics) = render(&bytes).unwrap();
        assert_eq!(render(&bytes).unwrap(), (png.clone(), metrics.clone()));
        assert_eq!(
            metrics,
            json!({
                "triangles": 8, "vertices": 8,
                "dimensions": [5.0, 3.0, 4.0],
                "bounds_min": [8.0, -2.0, 5.0],
                "bounds_max": [13.0, 1.0, 9.0]
            })
        );

        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (SHEET as u32, SHEET as u32));
        let mut views = Vec::new();
        for view in 0..4 {
            let x0 = GUTTER + (view % 2) * (PANEL + GUTTER);
            let y0 = GUTTER + (view / 2) * (PANEL + GUTTER);
            let panel: Vec<_> = (y0..y0 + PANEL)
                .flat_map(|y| pixels[(y * SHEET + x0) * 3..][..PANEL * 3].chunks_exact(3))
                .collect();
            assert!(
                panel.iter().filter(|rgb| rgb[0] > 2 * rgb[1]).count() > 500,
                "view {view} needs visible, vertex-colored geometry"
            );
            assert!(views.iter().all(|other| other != &panel));
            views.push(panel);
        }
    }

    #[test]
    fn rejects_bad_glb() {
        assert!(render(b"wrong").is_err());
        let bytes = fixture();
        assert!(render(&bytes[..bytes.len() - 1]).is_err());
    }
}
