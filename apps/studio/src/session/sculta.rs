use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use arcana_content::{ContentFormat, ValidatedAsset, MAX_ASSET_BYTES};

use super::{terrain::read_limited, StudioError};

#[path = "sculta_mesh.rs"]
mod mesh;
#[path = "sculta_refine.rs"]
mod refine;
pub use mesh::SeedMesh;
pub use refine::{create_model_mesh, refine_model_mesh};

pub(super) const MAX_SOURCE_BYTES: u64 = 32 * 1024;
const VERSION: &str = env!("ARCANA_SCULTA_VERSION");
const EXECUTABLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sculta"));

fn error(message: impl std::fmt::Display) -> StudioError {
    StudioError::Assets(format!("Sculta: {message}"))
}

fn check_source_length(source: &str) -> Result<(), StudioError> {
    if source.trim().is_empty() || source.len() as u64 > MAX_SOURCE_BYTES {
        return Err(error(format!(
            "expected 1–{MAX_SOURCE_BYTES} bytes of source"
        )));
    }
    Ok(())
}

fn write_executable(path: &Path) -> Result<(), StudioError> {
    std::fs::write(path, EXECUTABLE)
        .and_then(|()| std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)))
        .map_err(|err| error(format!("could not prepare bundled {VERSION}: {err}")))
}

fn run(command: &mut Command, timeout: Duration) -> Result<(bool, String), StudioError> {
    // Capture bounded diagnostics without waiting for EOF on a pipe or buffering
    // unlimited process output in Studio's memory.
    let temp = tempfile::tempdir()?;
    let log_path = temp.path().join("sculta.log");
    let log = std::fs::File::create(&log_path)?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
        .map_err(|err| error(format!("could not start bundled {VERSION}: {err}")))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                use std::io::Read;
                let mut bytes = Vec::new();
                std::fs::File::open(log_path)?
                    .take(4096)
                    .read_to_end(&mut bytes)?;
                return Ok((
                    status.success(),
                    String::from_utf8_lossy(&bytes).trim().to_owned(),
                ));
            }
            Ok(None) if start.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match result {
                    Err(err) => error(err),
                    _ => error("process timed out"),
                });
            }
        }
    }
}

pub(super) fn require() -> Result<(), StudioError> {
    let temp = workspace()?;
    let path = temp.path().join("sculta");
    write_executable(&path)?;
    let (ok, found) = run(Command::new(&path).arg("--version"), Duration::from_secs(5))?;
    if !ok || found != VERSION {
        return Err(error(format!("expected {VERSION}, got {found:?}")));
    }
    Ok(())
}

fn workspace() -> Result<tempfile::TempDir, StudioError> {
    tempfile::tempdir().map_err(|err| error(format!("could not prepare bundled {VERSION}: {err}")))
}

pub(super) fn bake(source: &str) -> Result<ValidatedAsset, StudioError> {
    bake_with_seed(source, None)
}

pub(super) fn bake_with_seed(
    source: &str,
    seed: Option<&SeedMesh>,
) -> Result<ValidatedAsset, StudioError> {
    check_source_length(source)?;
    let temp = workspace()?;
    let executable = temp.path().join("sculta");
    write_executable(&executable)?;
    let input = temp.path().join("model.sculta");
    let output = temp.path().join("model.glb");
    let generated = source.lines().next() == Some(mesh::HEADER);
    if seed.is_some() && !generated {
        return Err(error(
            "Hunyuan refinement needs a -- arcana:mesh Lua source with seed_part",
        ));
    }
    if generated {
        // Sculta's filesystem access is only enabled for the recipe Studio
        // writes itself; neither Lua nor a user-supplied Sculta recipe has it.
        let recipe = mesh::generate(source, temp.path(), seed)?;
        std::fs::write(&input, recipe)?;
    } else {
        std::fs::write(&input, source)?;
    }
    let (ok, diagnostics) = run(
        Command::new(executable)
            .current_dir(temp.path())
            .args(["eval", "--dialect", "pipe", "--unit", "m"])
            .args(if generated {
                // Separate garment, hair and accessory shells may overlap.
                &["--no-strict"][..]
            } else {
                &["--strict", "--no-fs"][..]
            })
            .args(["--scene", "--out"])
            .arg(&output)
            .arg(&input),
        Duration::from_secs(15),
    )?;
    if !ok {
        return Err(error(format!("model generation failed: {diagnostics}")));
    }
    let bytes = read_limited(&output, MAX_ASSET_BYTES as u64)
        .map_err(|err| error(format!("could not read generated GLB: {err}")))?;
    ValidatedAsset::from_bytes(ContentFormat::Glb, bytes).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_empty_or_oversized_source_without_starting_sculta() {
        for source in [" \n".to_owned(), "x".repeat(MAX_SOURCE_BYTES as usize + 1)] {
            let Err(err) = bake(&source) else {
                panic!("expected a source length error");
            };
            assert!(err.to_string().contains("bytes of source"));
        }
    }

    #[test]
    fn bundled_cli_bakes_a_cutout_and_rejects_invalid_source_and_imports() {
        require().unwrap();
        let asset = bake("bracket = box(1,1,0.25,z0=0) | cut(cyl(0.2,1,z0=-0.5))").unwrap();
        assert_eq!(&asset.bytes[..4], b"glTF");
        assert!(bake("bracket = box(").is_err());

        let temp = tempfile::tempdir().unwrap();
        let model = temp.path().join("input.glb");
        std::fs::write(&model, asset.bytes).unwrap();
        let path = serde_json::to_string(model.to_str().unwrap()).unwrap();
        let Err(err) = bake(&format!("bracket = load({path})")) else {
            panic!("Sculta read a file referenced by the model source");
        };
        assert!(err.to_string().contains("filesystem"), "{err}");
    }

    #[test]
    fn bundled_cli_bakes_generator_parts_with_distinct_materials() {
        let source = r#"-- arcana:mesh
for i = 0, 1 do
    part(0.25 + i * 0.5, 0.1, 0.6, 0.8, 0, i * 52)
    local a = vertex(i * 0.8, 0, 0)
    local b = vertex(i * 0.8 + 1, 0, 0)
    local c = vertex(i * 0.8, 1, 0)
    local d = vertex(i * 0.8, 0, 1)
    triangle(a, c, b)
    triangle(a, b, d)
    triangle(b, c, d)
    triangle(c, a, d)
end"#;
        let asset = bake(source).unwrap();
        let glb = gltf::Gltf::from_slice(&asset.bytes).unwrap();
        assert_eq!(glb.meshes().count(), 2);
        let mut colors = glb
            .meshes()
            .flat_map(|mesh| mesh.primitives())
            .map(|primitive| {
                primitive
                    .material()
                    .pbr_metallic_roughness()
                    .base_color_factor()[0]
            })
            .collect::<Vec<_>>();
        colors.sort_by(f32::total_cmp);
        // Sculta accepts sRGB and stores linear base-color factors in glTF.
        for (actual, srgb) in colors.into_iter().zip([0.25_f32, 0.75]) {
            let expected = ((srgb + 0.055) / 1.055).powf(2.4);
            assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
        }
    }
}
