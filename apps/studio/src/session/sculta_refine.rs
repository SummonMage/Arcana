use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

use arcana_content::{
    validate, ContentFormat, ValidatedAsset, MAX_GLB_BYTES, MAX_GLB_TRIANGLES, MAX_GLB_VERTICES,
};
use bevy::math::{DMat4, DVec3};
use mlua::{chunk::ChunkMode, HookTriggers, VmState};
use serde_json::json;

use super::{
    check_source_length, error,
    mesh::{invalid, sandbox},
    StudioError,
};

const MAX_COORDINATE: f64 = 1_000_000.0;
const LUA_TIME: Duration = Duration::from_secs(30);
const LUA_HOOK_INTERVAL: u32 = 10_000;
const LUA_HOOK_LIMIT: u32 = 80_000;
// Charge bounds() separately: a Rust callback does not run Lua instructions.
const BOUNDS_WORK_LIMIT: usize = 80_000_000;

type Point = [f32; 3];
type Face = [u32; 3];

#[derive(Default)]
struct Mesh {
    // Deleted slots are tombstones so IDs don't change during the script.
    vertices: Vec<Option<Point>>,
    triangles: Vec<Option<Face>>,
}

/// Edit the active GLB scene with text-only, sandboxed Lua. The output is an
/// indexed geometry-only GLB in the input scene's coordinate basis, scale and
/// origin. Node transforms are baked; materials and other vertex attributes
/// are not carried into the new mesh. Geometry is not simplified or welded.
///
/// IDs are global and one-based. `vertex_count()` and `triangle_count()` return
/// the highest assigned ID (including removed slots); `get_vertex(i)` returns
/// `x,y,z` and `get_triangle(i)` returns `a,b,c`, or `nil` for a missing slot.
/// `bounds()` returns `min_x,min_y,min_z,max_x,max_y,max_z`, or `nil` if empty.
/// Use `set_vertex(i,x,y,z)`, `add_vertex(x,y,z)`, `remove_vertex(i)`,
/// `set_triangle(i,a,b,c)`, `add_triangle(a,b,c)`, `remove_triangle(i)` or
/// `clear_mesh()`. Additions return the new ID; clearing resets the IDs.
/// Before returning, remove or rewrite all triangles that reference deleted
/// vertices. The input is never changed, including when a script fails.
pub fn refine_model_mesh(input: &[u8], source: &str) -> Result<ValidatedAsset, StudioError> {
    check_source_length(source)?;
    validate(ContentFormat::Glb, input).map_err(error)?;
    edit_mesh(read_mesh(input)?, source, "refinement")
}

/// Create geometry from an empty mesh with the same sandboxed Lua API and
/// limits as [`refine_model_mesh`]. Coordinates are right-handed with Y up.
/// Successful scripts must produce a nonempty triangle mesh.
pub fn create_model_mesh(source: &str) -> Result<ValidatedAsset, StudioError> {
    check_source_length(source)?;
    edit_mesh(Mesh::default(), source, "creation")
}

fn edit_mesh(mut mesh: Mesh, source: &str, operation: &str) -> Result<ValidatedAsset, StudioError> {
    run(&mut mesh, source, LUA_HOOK_LIMIT)
        .map_err(|err| error(format!("mesh {operation}: {err}")))?;
    ValidatedAsset::from_bytes(ContentFormat::Glb, mesh.into_glb()?).map_err(error)
}

fn valid_point(point: [f64; 3]) -> bool {
    point
        .iter()
        .all(|v| (-MAX_COORDINATE..=MAX_COORDINATE).contains(v))
}

fn read_mesh(input: &[u8]) -> Result<Mesh, StudioError> {
    // The shared validator has checked references, the graph, accessor ranges,
    // and the GLB container. Borrow its BIN chunk rather than copying geometry.
    let glb = gltf::binary::Glb::from_slice(input).map_err(error)?;
    let document = gltf::Document::from_json(serde_json::from_slice(&glb.json).map_err(error)?)
        .map_err(error)?;
    let blob = glb
        .bin
        .as_deref()
        .ok_or_else(|| error("GLB has no BIN chunk"))?;
    let scene = document
        .default_scene()
        .or_else(|| document.scenes().next())
        .ok_or_else(|| error("GLB has no active scene"))?;
    let mut mesh = Mesh::default();
    for node in scene.nodes() {
        read_node(node, DMat4::IDENTITY, blob, &mut mesh)?;
    }
    if mesh.triangles.is_empty() {
        return Err(error("GLB active scene has no triangles"));
    }
    Ok(mesh)
}

fn read_node(
    node: gltf::Node<'_>,
    parent: DMat4,
    blob: &[u8],
    mesh: &mut Mesh,
) -> Result<(), StudioError> {
    let matrix = node
        .transform()
        .matrix()
        .map(|column| column.map(f64::from));
    if matrix.map(|column| column[3]) != [0.0, 0.0, 0.0, 1.0] {
        return Err(error("GLB node transform must be affine"));
    }
    let world = parent * DMat4::from_cols_array_2d(&matrix);
    if !world.is_finite() {
        return Err(error("GLB node transform is not finite"));
    }
    let reflected = world.determinant() < 0.0;
    if let Some(model) = node.mesh() {
        for primitive in model.primitives() {
            let reader = primitive.reader(|_| Some(blob));
            let positions = reader
                .read_positions()
                .ok_or_else(|| error("GLB primitive has no readable positions"))?;
            let indices = reader.read_indices();
            if primitive.indices().is_some() && indices.is_none() {
                return Err(error("GLB primitive has no readable indices"));
            }
            let vertex_count = positions.len();
            let index_count = indices
                .as_ref()
                .map(|indices| indices.clone().into_u32().len())
                .unwrap_or(vertex_count);
            if index_count % 3 != 0 {
                return Err(error("GLB has an incomplete triangle"));
            }
            let base = mesh.vertices.len();
            if base + vertex_count > MAX_GLB_VERTICES
                || mesh.triangles.len() + index_count / 3 > MAX_GLB_TRIANGLES
            {
                return Err(error("GLB exceeds the refinement geometry budget"));
            }
            mesh.vertices.reserve(vertex_count);
            mesh.triangles.reserve(index_count / 3);
            for position in positions {
                let point = world
                    .transform_point3(DVec3::from_array(position.map(f64::from)))
                    .to_array();
                if !valid_point(point) {
                    return Err(error("GLB scene positions exceed the refinement bounds"));
                }
                mesh.vertices.push(Some(point.map(|v| v as f32)));
            }
            if let Some(indices) = indices {
                let mut indices = indices.into_u32();
                while let Some(a) = indices.next() {
                    let b = indices
                        .next()
                        .ok_or_else(|| error("GLB has an incomplete triangle"))?;
                    let c = indices
                        .next()
                        .ok_or_else(|| error("GLB has an incomplete triangle"))?;
                    if a.max(b).max(c) as usize >= vertex_count {
                        return Err(error(
                            "GLB triangle index exceeds its primitive vertex count",
                        ));
                    }
                    mesh.triangles
                        .push(Some(global_face([a, b, c], base, reflected)));
                }
            } else {
                for a in (0..vertex_count as u32).step_by(3) {
                    mesh.triangles
                        .push(Some(global_face([a, a + 1, a + 2], base, reflected)));
                }
            }
        }
    }
    for child in node.children() {
        read_node(child, world, blob, mesh)?;
    }
    Ok(())
}

fn global_face(mut face: Face, base: usize, reflected: bool) -> Face {
    if reflected {
        // After baking a mirrored node, preserve its original facing.
        face.swap(1, 2);
    }
    face.map(|index| index + base as u32)
}

fn slot(id: usize) -> usize {
    // 0 maps to an invalid Rust index, just as any oversized Lua ID does.
    id.wrapping_sub(1)
}

fn edit_slot<'a, T>(
    slots: &'a mut [Option<T>],
    id: usize,
    message: &str,
) -> mlua::Result<&'a mut Option<T>> {
    slots
        .get_mut(slot(id))
        .filter(|item| item.is_some())
        .ok_or_else(|| invalid(message))
}

fn lua_point(x: f64, y: f64, z: f64) -> mlua::Result<Point> {
    let point = [x, y, z];
    if !valid_point(point) {
        return Err(invalid(
            "vertex must be finite and within ±1000000 on each axis",
        ));
    }
    Ok(point.map(|v| v as f32))
}

fn lua_face(mesh: &Mesh, a: usize, b: usize, c: usize) -> mlua::Result<Face> {
    let slots = [a, b, c].map(slot);
    if slots
        .iter()
        .any(|&index| mesh.vertices.get(index).is_none_or(Option::is_none))
    {
        return Err(invalid("triangle references a missing vertex ID"));
    }
    Ok(slots.map(|index| index as u32))
}

fn bounds(points: impl Iterator<Item = Point>) -> Option<(Point, Point)> {
    let mut points = points;
    let first = points.next()?;
    Some(points.fold((first, first), |(mut min, mut max), point| {
        for (axis, value) in point.into_iter().enumerate() {
            min[axis] = min[axis].min(value);
            max[axis] = max[axis].max(value);
        }
        (min, max)
    }))
}

fn run(mesh: &mut Mesh, source: &str, tick_limit: u32) -> mlua::Result<()> {
    let (lua, env) = sandbox()?;
    let start = Instant::now();
    let ticks = Cell::new(0);
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(LUA_HOOK_INTERVAL),
        move |_, _| {
            ticks.set(ticks.get() + 1);
            if ticks.get() >= tick_limit || start.elapsed() >= LUA_TIME {
                return Err(invalid("mesh refinement exceeded its execution budget"));
            }
            Ok(VmState::Continue)
        },
    )?;

    let mesh = &RefCell::new(mesh);
    let bounds_work = &Cell::new(0);
    lua.scope(|scope| {
        env.set(
            "vertex_count",
            scope.create_function(move |_, ()| Ok(mesh.borrow().vertices.len()))?,
        )?;
        env.set(
            "triangle_count",
            scope.create_function(move |_, ()| Ok(mesh.borrow().triangles.len()))?,
        )?;
        env.set(
            "bounds",
            scope.create_function(move |_, ()| {
                let mesh = mesh.borrow();
                let work = bounds_work.get() + mesh.vertices.len();
                if work > BOUNDS_WORK_LIMIT || start.elapsed() >= LUA_TIME {
                    return Err(invalid("mesh refinement exceeded its execution budget"));
                }
                bounds_work.set(work);
                Ok(
                    if let Some(([x0, y0, z0], [x1, y1, z1])) =
                        bounds(mesh.vertices.iter().flatten().copied())
                    {
                        (Some(x0), Some(y0), Some(z0), Some(x1), Some(y1), Some(z1))
                    } else {
                        (None, None, None, None, None, None)
                    },
                )
            })?,
        )?;
        env.set(
            "get_vertex",
            scope.create_function(move |_, id: usize| {
                Ok(
                    match mesh.borrow().vertices.get(slot(id)).copied().flatten() {
                        Some([x, y, z]) => (Some(x), Some(y), Some(z)),
                        None => (None, None, None),
                    },
                )
            })?,
        )?;
        env.set(
            "set_vertex",
            scope.create_function(move |_, (id, x, y, z)| {
                *edit_slot(&mut mesh.borrow_mut().vertices, id, "missing vertex ID")? =
                    Some(lua_point(x, y, z)?);
                Ok(())
            })?,
        )?;
        env.set(
            "add_vertex",
            scope.create_function(move |_, (x, y, z)| {
                let mut mesh = mesh.borrow_mut();
                if mesh.vertices.len() >= MAX_GLB_VERTICES {
                    return Err(invalid("too many vertex slots"));
                }
                mesh.vertices.push(Some(lua_point(x, y, z)?));
                Ok(mesh.vertices.len())
            })?,
        )?;
        env.set(
            "remove_vertex",
            scope.create_function(move |_, id: usize| {
                *edit_slot(&mut mesh.borrow_mut().vertices, id, "missing vertex ID")? = None;
                Ok(())
            })?,
        )?;
        env.set(
            "get_triangle",
            scope.create_function(move |_, id: usize| {
                Ok(
                    match mesh.borrow().triangles.get(slot(id)).copied().flatten() {
                        Some([a, b, c]) => (Some(a + 1), Some(b + 1), Some(c + 1)),
                        None => (None, None, None),
                    },
                )
            })?,
        )?;
        env.set(
            "set_triangle",
            scope.create_function(move |_, (id, a, b, c)| {
                let mut mesh = mesh.borrow_mut();
                let face = lua_face(&mesh, a, b, c)?;
                *edit_slot(&mut mesh.triangles, id, "missing triangle ID")? = Some(face);
                Ok(())
            })?,
        )?;
        env.set(
            "add_triangle",
            scope.create_function(move |_, (a, b, c)| {
                let mut mesh = mesh.borrow_mut();
                if mesh.triangles.len() >= MAX_GLB_TRIANGLES {
                    return Err(invalid("too many triangle slots"));
                }
                let face = lua_face(&mesh, a, b, c)?;
                mesh.triangles.push(Some(face));
                Ok(mesh.triangles.len())
            })?,
        )?;
        env.set(
            "remove_triangle",
            scope.create_function(move |_, id: usize| {
                *edit_slot(&mut mesh.borrow_mut().triangles, id, "missing triangle ID")? = None;
                Ok(())
            })?,
        )?;
        env.set(
            "clear_mesh",
            scope.create_function(move |_, ()| {
                let mut mesh = mesh.borrow_mut();
                mesh.vertices.clear();
                mesh.triangles.clear();
                Ok(())
            })?,
        )?;
        lua.load(source)
            .set_name("mesh refinement")
            .set_mode(ChunkMode::Text)
            .set_environment(env)
            .exec()
    })
}

impl Mesh {
    fn into_glb(self) -> Result<Vec<u8>, StudioError> {
        let (min, max) = bounds(self.vertices.iter().flatten().copied())
            .ok_or_else(|| error("mesh has no vertices"))?;
        let vertex_count = self.vertices.iter().flatten().count();
        let triangle_count = self.triangles.iter().flatten().count();
        if triangle_count == 0 {
            return Err(error("mesh has no triangles"));
        }
        let position_bytes = vertex_count * 12;
        let index_bytes = triangle_count * 12;
        let json = json!({
            "asset": {"version": "2.0", "generator": "Arcana Studio mesh editor"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{
                "attributes": {"POSITION": 0}, "indices": 1, "mode": 4
            }]}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": vertex_count,
                    "type": "VEC3", "min": min, "max": max},
                {"bufferView": 1, "componentType": 5125, "count": triangle_count * 3,
                    "type": "SCALAR"}
            ],
            "bufferViews": [
                {"buffer": 0, "byteLength": position_bytes, "target": 34962},
                {"buffer": 0, "byteOffset": position_bytes, "byteLength": index_bytes,
                    "target": 34963}
            ],
            "buffers": [{"byteLength": position_bytes + index_bytes}]
        });
        let mut output = glb_header(&json, position_bytes + index_bytes)?;

        // Only build a remap if a vertex was actually removed.
        let mut remap =
            (vertex_count != self.vertices.len()).then(|| Vec::with_capacity(self.vertices.len()));
        let mut next_id = 0u32;
        for position in self.vertices {
            if let Some(id_map) = &mut remap {
                id_map.push(if position.is_some() {
                    next_id
                } else {
                    u32::MAX
                });
            }
            if let Some(position) = position {
                for value in position {
                    output.extend_from_slice(&value.to_le_bytes());
                }
                next_id += 1;
            }
        }
        for index in self.triangles.into_iter().flatten().flatten() {
            let compact = remap.as_ref().map_or(index, |ids| ids[index as usize]);
            if compact == u32::MAX {
                return Err(error("triangle references a removed vertex"));
            }
            output.extend_from_slice(&compact.to_le_bytes());
        }
        Ok(output)
    }
}

fn glb_header(json: &serde_json::Value, bin_len: usize) -> Result<Vec<u8>, StudioError> {
    let mut json = serde_json::to_vec(json).map_err(error)?;
    json.resize(json.len().next_multiple_of(4), b' ');
    let size = 28 + json.len() + bin_len;
    if size > MAX_GLB_BYTES {
        return Err(error("GLB exceeds the output byte budget"));
    }
    let mut output = Vec::with_capacity(size);
    output.extend_from_slice(b"glTF");
    output.extend_from_slice(&2u32.to_le_bytes());
    output.extend_from_slice(&(size as u32).to_le_bytes());
    output.extend_from_slice(&(json.len() as u32).to_le_bytes());
    output.extend_from_slice(b"JSON");
    output.extend_from_slice(&json);
    output.extend_from_slice(&(bin_len as u32).to_le_bytes());
    output.extend_from_slice(b"BIN\0");
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_content::AssetInfo;

    fn quad() -> Mesh {
        Mesh {
            vertices: vec![
                Some([10.0, 20.0, 30.0]),
                Some([13.0, 20.0, 30.0]),
                Some([10.0, 25.0, 30.0]),
                Some([13.0, 25.0, 30.0]),
            ],
            triangles: vec![Some([0, 1, 2]), Some([1, 3, 2])],
        }
    }

    #[test]
    fn creates_only_the_triangle_geometry_added_to_an_empty_mesh() {
        let result = create_model_mesh(
            r#"
            assert(vertex_count() == 0 and triangle_count() == 0 and bounds() == nil)
            assert(get_vertex(1) == nil and get_triangle(1) == nil and seed_part == nil)
            local a = add_vertex(0, 0, 0)
            local b = add_vertex(4, 0, 0)
            local c = add_vertex(0, 3, 0)
            assert(a == 1 and b == 2 and c == 3)
            assert(add_triangle(a,b,c) == 1)
        "#,
        )
        .unwrap();
        let mesh = read_mesh(&result.bytes).unwrap();
        assert_eq!(
            mesh.vertices,
            vec![
                Some([0.0, 0.0, 0.0]),
                Some([4.0, 0.0, 0.0]),
                Some([0.0, 3.0, 0.0])
            ]
        );
        assert_eq!(mesh.triangles, vec![Some([0, 1, 2])]);
    }

    #[test]
    fn cannot_create_an_empty_mesh_or_use_external_tools() {
        for (source, message) in [
            (" ", "bytes of source"),
            ("clear_mesh()", "no vertices"),
            ("add_vertex(0, 0, 0)", "no triangles"),
            ("os.execute('true')", "mesh creation"),
        ] {
            let err = create_model_mesh(source).unwrap_err();
            assert!(err.to_string().contains(message), "{err}");
        }
    }

    #[test]
    fn edits_arbitrary_topology_and_compacts_deleted_ids_only_on_export() {
        let input = quad().into_glb().unwrap();
        let result = refine_model_mesh(
            &input,
            r#"
            -- arcana:mesh
            assert(vertex_count() == 4 and triangle_count() == 2)
            local x0,y0,z0,x1,y1,z1 = bounds()
            assert(x0 == 10 and y0 == 20 and z0 == 30 and x1 == 13 and y1 == 25 and z1 == 30)
            local a,b,c = get_triangle(2)
            assert(a == 2 and b == 4 and c == 3)
            local x,y,z = get_vertex(3)
            set_vertex(3,x,y,z+7)
            local n = add_vertex(x+1,y,z-4)
            assert(n == 5)
            set_triangle(1,1,n,3)
            remove_vertex(2)
            assert(get_vertex(2) == nil and vertex_count() == 5)
            remove_triangle(2)
            assert(get_triangle(2) == nil and triangle_count() == 2)
            assert(add_triangle(3,n,4) == 3)
        "#,
        )
        .unwrap();
        let mesh = read_mesh(&result.bytes).unwrap();
        assert_eq!(
            mesh.vertices,
            vec![
                Some([10.0, 20.0, 30.0]),
                Some([10.0, 25.0, 37.0]),
                Some([13.0, 25.0, 30.0]),
                Some([11.0, 25.0, 26.0]),
            ]
        );
        assert_eq!(mesh.triangles, vec![Some([0, 3, 1]), Some([1, 3, 2])]);
        assert_eq!(read_mesh(&input).unwrap().vertices, quad().vertices);
    }

    #[test]
    fn can_replace_all_geometry() {
        let input = quad().into_glb().unwrap();
        let result = refine_model_mesh(
            &input,
            r#"
            clear_mesh()
            assert(vertex_count() == 0 and triangle_count() == 0 and bounds() == nil)
            local a = add_vertex(100, 0, 0)
            local b = add_vertex(200, 1, 0)
            local c = add_vertex(210, 0, 2)
            assert(a == 1 and b == 2 and c == 3)
            add_triangle(a,b,c)
        "#,
        )
        .unwrap();
        let mesh = read_mesh(&result.bytes).unwrap();
        assert_eq!(mesh.vertices[2], Some([210.0, 0.0, 2.0]));
        assert_eq!(mesh.triangles, vec![Some([0, 1, 2])]);
    }

    #[test]
    fn instanced_geometry_uses_scene_transforms_and_global_ids() {
        let input = quad().into_glb().unwrap();
        let glb = gltf::binary::Glb::from_slice(&input).unwrap();
        let mut json: serde_json::Value = serde_json::from_slice(&glb.json).unwrap();
        json["nodes"] = json!([
            {"children": [1,2], "translation": [100,0,0]},
            {"mesh": 0, "translation": [0,-1,-2]},
            {"mesh": 0, "scale": [-2,3,1]}
        ]);
        let bin = glb.bin.unwrap();
        let mut input = glb_header(&json, bin.len()).unwrap();
        input.extend_from_slice(&bin);
        let result = refine_model_mesh(
            &input,
            r#"
            assert(vertex_count() == 8 and triangle_count() == 4)
            local x,y,z = get_vertex(1)
            assert(x == 110 and y == 19 and z == 28)
            x,y,z = get_vertex(5)
            assert(x == 80 and y == 60 and z == 30)
            local a,b,c = get_triangle(3)
            assert(a == 5 and b == 7 and c == 6)
            set_triangle(3,1,7,6)
        "#,
        )
        .unwrap();
        assert_eq!(
            read_mesh(&result.bytes).unwrap().triangles[2],
            Some([0, 6, 5])
        );
    }

    #[test]
    fn generated_mesh_scale_does_not_require_simplification() {
        const VERTICES: usize = 620_000;
        const TRIANGLES: usize = 1_400_000;
        let input = Mesh {
            vertices: (0..VERTICES)
                .map(|i| Some([i as f32, (i % 2) as f32, (i % 3) as f32]))
                .collect(),
            triangles: (0..TRIANGLES)
                .map(|i| {
                    let a = (i % (VERTICES - 2)) as u32;
                    Some([a, a + 1, a + 2])
                })
                .collect(),
        }
        .into_glb()
        .unwrap();
        let refined = refine_model_mesh(
            &input,
            r#"
            local n = vertex_count()
            for i = 1, n do
                local x,y,z = get_vertex(i)
                set_vertex(i,x,y+4,z)
            end
                local v = add_vertex(91,92,93)
                local a,b,c
                for i = 1, triangle_count() do
                    a,b,c = get_triangle(i)
                end
                add_triangle(a,b,v)
        "#,
        )
        .unwrap();
        assert_eq!(
            refined.info,
            AssetInfo::Glb {
                meshes: 1,
                vertices: VERTICES + 1,
                triangles: TRIANGLES + 1,
                textures: 0,
            }
        );
        let mesh = read_mesh(&refined.bytes).unwrap();
        assert_eq!(mesh.vertices[VERTICES - 1], Some([619_999.0, 5.0, 1.0]));
        assert_eq!(mesh.vertices[VERTICES], Some([91.0, 92.0, 93.0]));
        assert_eq!(mesh.triangles[TRIANGLES].unwrap()[2], VERTICES as u32);
    }

    #[test]
    fn malformed_glb_or_invalid_edits_never_produce_an_asset() {
        let input = quad().into_glb().unwrap();
        assert!(refine_model_mesh(&input[..24], "assert(false)").is_err());
        for (source, message) in [
            (" ", "bytes of source"),
            ("remove_vertex(1)", "references a removed vertex"),
            ("clear_mesh()", "no vertices"),
            ("set_vertex(2, 0/0, 0, 0)", "must be finite"),
            ("add_vertex(1000001, 0, 0)", "must be finite"),
            ("add_triangle(1, 2, 5)", "missing vertex ID"),
            ("set_triangle(0, 1, 2, 4)", "missing triangle ID"),
        ] {
            let err = refine_model_mesh(&input, source).unwrap_err();
            assert!(err.to_string().contains(message), "{err}");
        }
    }

    #[test]
    fn sandbox_omits_external_tools_and_interrupts_loops() {
        let input = quad().into_glb().unwrap();
        refine_model_mesh(
            &input,
            r#"
            assert(io == nil and os == nil and package == nil and require == nil
                and load == nil and loadfile == nil and dofile == nil and debug == nil
                and pcall == nil and coroutine == nil and _G == nil and seed_part == nil)
        "#,
        )
        .unwrap();
        let err = run(&mut quad(), "while true do end", 1).unwrap_err();
        assert!(err.to_string().contains("execution budget"), "{err}");
    }
}
