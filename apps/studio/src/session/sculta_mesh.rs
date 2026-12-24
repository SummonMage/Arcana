use std::{
    cell::{Cell, RefCell},
    fmt::Write as _,
    io::{BufWriter, Write as _},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use mlua::{chunk::ChunkMode, Error, HookTriggers, Lua, LuaOptions, StdLib, VmState};

use super::{error, StudioError};

pub(super) const HEADER: &str = "-- arcana:mesh";
const MAX_PARTS: usize = 96;
const MAX_VERTICES: usize = 150_000;
const MAX_TRIANGLES: usize = 200_000;

/// Bounded in-memory input to the sandbox. Coordinates use the Sculta z-up basis.
pub struct SeedMesh {
    positions: Vec<[f32; 3]>,
    indices: Vec<[u32; 3]>,
    size: [f32; 3],
}

impl SeedMesh {
    pub fn new(mut positions: Vec<[f32; 3]>, triangles: Vec<u32>) -> Result<Self, StudioError> {
        if positions.is_empty()
            || positions.len() > MAX_VERTICES
            || triangles.len() > MAX_TRIANGLES * 3
            || triangles.is_empty()
            || !triangles.len().is_multiple_of(3)
        {
            return Err(error("invalid or oversized seed mesh"));
        }
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in &positions {
            for axis in 0..3 {
                if !(-1000.0..=1000.0).contains(&p[axis]) {
                    return Err(error("seed mesh contains invalid positions"));
                }
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
        }
        let size: [f32; 3] = std::array::from_fn(|axis| hi[axis] - lo[axis]);
        let scale = size.into_iter().fold(0.0, f32::max);
        if scale <= f32::EPSILON {
            return Err(error("seed mesh has no extent"));
        }
        // Avoid feeding Lua an arbitrary origin/scale from the generator.
        let origin = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, lo[2]];
        for p in &mut positions {
            for axis in 0..3 {
                p[axis] = (p[axis] - origin[axis]) / scale;
            }
        }
        let mut indices = Vec::with_capacity(triangles.len() / 3);
        for face in triangles.chunks_exact(3) {
            let [a, b, c] = [face[0], face[1], face[2]];
            if [a, b, c].iter().any(|&i| i as usize >= positions.len()) {
                return Err(error("seed mesh has an out-of-range vertex index"));
            }
            let points = [a, b, c].map(|i| positions[i as usize].map(f64::from));
            if has_area(points) {
                indices.push([a, b, c]);
            }
        }
        if indices.is_empty() {
            return Err(error("seed mesh has no nondegenerate triangles"));
        }
        Ok(Self {
            positions,
            indices,
            size: size.map(|d| d / scale),
        })
    }

    pub fn summary(&self) -> (usize, usize, [f32; 3]) {
        (self.positions.len(), self.indices.len(), self.size)
    }

    /// Save plain, interoperable OBJ data, not a script with filesystem access.
    pub(crate) fn obj(&self) -> Result<Vec<u8>, StudioError> {
        let mut obj = Vec::new();
        for [x, y, z] in &self.positions {
            writeln!(obj, "v {x} {y} {z}")?;
        }
        for [a, b, c] in &self.indices {
            writeln!(obj, "f {} {} {}", a + 1, b + 1, c + 1)?;
        }
        Ok(obj)
    }
}

fn has_area([p, q, r]: [[f64; 3]; 3]) -> bool {
    let [x, y, z] = std::array::from_fn(|i| q[i] - p[i]);
    let [u, v, w] = std::array::from_fn(|i| r[i] - p[i]);
    [y * w - z * v, z * u - x * w, x * v - y * u] != [0.0; 3]
}

struct Part {
    color: [f64; 3],
    roughness: f64,
    metallic: f64,
    smoothing: f64,
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[usize; 3]>,
}

#[derive(Default)]
struct Model {
    parts: Vec<Part>,
    vertices: usize,
    triangles: usize,
    used_seed: bool,
}

pub(super) fn invalid(message: &str) -> Error {
    Error::RuntimeError(message.to_owned())
}

pub(super) fn sandbox() -> mlua::Result<(Lua, mlua::Table)> {
    let lua = Lua::new_with(StdLib::MATH, LuaOptions::default())?;
    lua.set_memory_limit(32 * 1024 * 1024)?;
    let environment = lua.create_table()?;
    let globals = lua.globals();
    for name in [
        "assert", "error", "ipairs", "pairs", "next", "type", "tonumber", "math",
    ] {
        environment.set(name, globals.get::<mlua::Value>(name)?)?;
    }
    let math = environment.get::<mlua::Table>("math")?;
    math.get::<mlua::Function>("randomseed")?
        .call::<()>((0, 0))?;
    Ok((lua, environment))
}

fn run(source: &str, seed: Option<&SeedMesh>) -> mlua::Result<Rc<RefCell<Model>>> {
    let (lua, environment) = sandbox()?;
    let started = Instant::now();
    let ticks = Cell::new(0);
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(10_000),
        move |_, _| {
            ticks.set(ticks.get() + 1);
            if ticks.get() >= 2_000 || started.elapsed() >= Duration::from_secs(2) {
                return Err(invalid("mesh generator exceeded its execution budget"));
            }
            Ok(VmState::Continue)
        },
    )?;

    let model = Rc::new(RefCell::new(Model::default()));
    let output = model.clone();
    environment.set(
        "part",
        lua.create_function(move |_, (r, g, b, roughness, metallic, smoothing): (f64, f64, f64, f64, Option<f64>, Option<f64>)| {
            let metallic = metallic.unwrap_or(0.0);
            let smoothing = smoothing.unwrap_or(52.0);
            if ![r, g, b, roughness, metallic].into_iter().all(|x| (0.0..=1.0).contains(&x))
                || !(0.0..=180.0).contains(&smoothing)
            {
                return Err(invalid("part expects RGB, roughness and metalness in [0,1], and a smoothing angle in [0,180]"));
            }
            let mut model = output.borrow_mut();
            if model.parts.len() >= MAX_PARTS {
                return Err(invalid("too many mesh parts"));
            }
            model.parts.push(Part {
                color: [r, g, b],
                roughness,
                metallic,
                smoothing,
                vertices: Vec::new(),
                triangles: Vec::new(),
            });
            Ok(())
        })?,
    )?;
    let output = model.clone();
    environment.set(
        "vertex",
        lua.create_function(move |_, (x, y, z): (f64, f64, f64)| {
            if ![x, y, z]
                .into_iter()
                .all(|x| (-1000.0..=1000.0).contains(&x))
            {
                return Err(invalid(
                    "vertex expects finite coordinates within ±1000 meters",
                ));
            }
            let mut model = output.borrow_mut();
            if model.vertices >= MAX_VERTICES {
                return Err(invalid("too many mesh vertices"));
            }
            let part = model
                .parts
                .last_mut()
                .ok_or_else(|| invalid("call part before vertex"))?;
            part.vertices.push([x, y, z]);
            let index = part.vertices.len();
            model.vertices += 1;
            Ok(index)
        })?,
    )?;
    let output = model.clone();
    environment.set(
        "triangle",
        lua.create_function(move |_, (a, b, c): (usize, usize, usize)| {
            let mut model = output.borrow_mut();
            if model.triangles >= MAX_TRIANGLES {
                return Err(invalid("too many mesh triangles"));
            }
            let part = model
                .parts
                .last_mut()
                .ok_or_else(|| invalid("call part before triangle"))?;
            if ![a, b, c]
                .into_iter()
                .all(|i| (1..=part.vertices.len()).contains(&i))
                || a == b
                || b == c
                || a == c
            {
                return Err(invalid(
                    "triangle expects three distinct vertex indices in the current part",
                ));
            }
            if !has_area([a, b, c].map(|i| part.vertices[i - 1])) {
                return Err(invalid("triangle has zero area"));
            }
            part.triangles.push([a, b, c]);
            model.triangles += 1;
            Ok(())
        })?,
    )?;
    lua.scope(|scope| {
        if let Some(seed) = seed {
            let output = model.clone();
            type Transform = (f64, f64, f64, f64, f64, f64, Option<mlua::Function>);
            environment.set(
                "seed_part",
                scope.create_function(
                    move |_, (sx, sy, sz, dx, dy, dz, remap): Transform| {
                        if ![sx, sy, sz].iter().all(|v| (0.00001..=1000.0).contains(v)) {
                            return Err(invalid("seed_part expects positive finite axis scales"));
                        }
                        {
                            let mut model = output.borrow_mut();
                            if model.used_seed {
                                return Err(invalid("call seed_part once per mesh draft"));
                            }
                            if model.parts.is_empty() {
                                return Err(invalid("call part before seed_part"));
                            }
                            // Mark before invoking the remap, preventing recursive
                            // calls from allocating another full seed.
                            model.used_seed = true;
                        }
                        let mut positions = Vec::with_capacity(seed.positions.len());
                        // Optional pure Lua point mapper for silhouette edits; the
                        // instruction, memory and output budgets still apply.
                        for &[x, y, z] in &seed.positions {
                            let (x, y, z) = (f64::from(x), f64::from(y), f64::from(z));
                            let (x, y, z) = if let Some(map) = &remap {
                                map.call::<(f64, f64, f64)>((x, y, z))?
                            } else {
                                (x, y, z)
                            };
                            let p = [x * sx + dx, y * sy + dy, z * sz + dz];
                            if !p.iter().all(|v| (-1000.0..=1000.0).contains(v)) {
                                return Err(invalid("seed_part expects finite transformed coordinates within ±1000 meters"));
                            }
                            positions.push(p);
                        }
                        let mut model = output.borrow_mut();
                        if model.vertices + positions.len() > MAX_VERTICES
                            || model.triangles + seed.indices.len() > MAX_TRIANGLES
                        {
                            return Err(invalid("seed_part exceeds the mesh output budget"));
                        }
                        let part = model.parts.last_mut()
                            .ok_or_else(|| invalid("call part before seed_part"))?;
                        let offset = part.vertices.len() + 1;
                        let triangles = seed.indices.iter().filter_map(|face| {
                            let [a,b,c] = face.map(|i| i as usize);
                            has_area([positions[a], positions[b], positions[c]])
                                .then_some([a + offset, b + offset, c + offset])
                        }).collect::<Vec<_>>();
                        if triangles.is_empty() {
                            return Err(invalid("seed_part remapping collapsed all seed triangles"));
                        }
                        let num_faces = triangles.len();
                        let num_vertices = positions.len();
                        part.vertices.extend(positions);
                        part.triangles.extend(triangles);
                        model.vertices += num_vertices;
                        model.triangles += num_faces;
                        Ok(())
                    },
                )?,
            )?;
        }
        lua.load(source)
            .set_name("mesh generator")
            .set_mode(ChunkMode::Text)
            .set_environment(environment)
            .exec()
    })?;
    if seed.is_some() && !model.borrow().used_seed {
        return Err(invalid(
            "the Lua refinement must emit its Hunyuan seed with seed_part",
        ));
    }
    Ok(model)
}

pub(super) fn generate(
    source: &str,
    directory: &Path,
    seed: Option<&SeedMesh>,
) -> Result<String, StudioError> {
    let model = run(source, seed).map_err(|err| error(format!("mesh generator: {err}")))?;
    let model = model.borrow();
    if model.parts.is_empty() || model.parts.iter().any(|part| part.triangles.is_empty()) {
        return Err(error("mesh generator must emit triangles in every part"));
    }
    let mut recipe = String::new();
    for (i, part) in model.parts.iter().enumerate() {
        let filename = format!("part_{i}.obj");
        let mut obj = BufWriter::new(std::fs::File::create(directory.join(&filename))?);
        for [x, y, z] in &part.vertices {
            writeln!(obj, "v {x} {y} {z}")?;
        }
        for [a, b, c] in &part.triangles {
            writeln!(obj, "f {a} {b} {c}")?;
        }
        obj.flush()?;
        let [r, g, b] = part.color;
        let Part {
            roughness,
            metallic,
            smoothing,
            ..
        } = part;
        let shading = if *smoothing == 0.0 {
            "flat()".into()
        } else {
            format!("smooth(angle={smoothing})")
        };
        writeln!(
            recipe,
            "part_{i} = load(\"{filename}\") | mat(\"Part {i}\", color=({r},{g},{b}), roughness={roughness}, metallic={metallic}) | {shading}"
        )
        .expect("writing to String cannot fail");
    }
    Ok(recipe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_sandbox_requires_seed_geometry_and_allows_bounded_deformation() {
        let seed = SeedMesh::new(
            vec![[0., 0., 1.], [2., 0., 1.], [0., 2., 3.]],
            vec![0, 1, 2],
        )
        .unwrap();
        assert_eq!(seed.summary(), (3, 1, [1.; 3]));
        let source =
            "part(0.5,0.5,0.5,0.7)\nseed_part(2,3,4,1,1,1, function(x,y,z) return x,y,z * 0.5 end)";
        let model = run(source, Some(&seed)).unwrap();
        assert_eq!(model.borrow().parts[0].vertices[2], [0., 2.5, 3.]);
        assert!(run(source, None).is_err());
        for draft in [
            "part(0.5,0.5,0.5,0.7)",
            "part(0.5,0.5,0.5,0.7)\nseed_part(1,1,1,0,0,0, function() return 0,0,0 end)",
            "part(0.5,0.5,0.5,0.7)\nseed_part(1,1,1,0,0,0, function() seed_part(1,1,1,0,0,0) end)",
        ] {
            assert!(run(draft, Some(&seed)).is_err());
        }
    }

    #[test]
    fn generator_has_no_file_or_process_api_and_stops_infinite_loops() {
        assert!(run(
            "assert(io == nil and os == nil and package == nil and require == nil \
             and load == nil and loadfile == nil and dofile == nil and debug == nil \
             and pcall == nil and coroutine == nil)",
            None,
        )
        .is_ok());
        let err = run("while true do end", None).err().unwrap();
        assert!(err.to_string().contains("execution budget"), "{err}");
    }

    #[test]
    fn generator_rejects_empty_invalid_and_degenerate_geometry() {
        let directory = tempfile::tempdir().unwrap();
        for (source, message) in [
            ("part(1,0,0,.5)", "must emit triangles"),
            ("part(1,0,0,.5); vertex(0/0,0,0)", "finite coordinates"),
            ("part(1,0,0,.5); triangle(1,2,3)", "distinct vertex indices"),
            (
                "part(1,0,0,.5); for i=1,3 do vertex(i,0,0) end; triangle(1,2,3)",
                "zero area",
            ),
        ] {
            let err = generate(source, directory.path(), None).unwrap_err();
            assert!(err.to_string().contains(message), "{err}");
        }
        assert_eq!(directory.path().read_dir().unwrap().count(), 0);
    }
}
