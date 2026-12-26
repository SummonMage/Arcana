//! The Modeling canvas is a separate 3D view of the active project-local GLB.

mod meshopt;
mod triposg;

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex};

use bevy::asset::io::memory::{Dir, MemoryAssetReader};
use bevy::asset::io::AssetSourceBuilder;
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::SystemParam;
use bevy::gizmos::config::{GizmoConfigGroup, GizmoConfigStore};
use bevy::gltf::{Gltf, GltfLoaderSettings};
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::render::renderer::RenderDevice;
use bevy::ui::FocusPolicy;
use bevy::world_serialization::{WorldAssetRoot, WorldInstanceReady, WorldInstanceSpawner};

use super::preferences::InteractionPreferences;
use super::viewport_navigation::{self as navigation, Command, Modifiers, Navigation};
use super::*;
use arcana_studio::input::camera::CameraPose;

const SOURCE: &str = "model-preview";
const LAYER: usize = 28;
pub(super) const MAX_MODEL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub(super) fn simplified_model(file: std::fs::File) -> Result<Vec<u8>, String> {
    triposg::proxy(file).map(|(bytes, _)| bytes)
}

#[derive(Component)]
pub(super) struct PreviewCamera;

#[derive(Default, Reflect, GizmoConfigGroup)]
pub(super) struct PreviewGrid;

#[derive(Component)]
pub(super) struct PreviewStatus;

#[derive(Resource, Clone, Default)]
struct PreviewFiles(Dir);

pub(super) struct ModelPreviewPlugin;

impl Plugin for ModelPreviewPlugin {
    fn build(&self, app: &mut App) {
        let files = PreviewFiles::default();
        let directory = files.0.clone();
        app.register_asset_source(
            SOURCE,
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: directory.clone(),
                })
            }),
        )
        .insert_resource(files)
        .add_systems(Startup, setup)
        .add_systems(Update, orbit.after(viewport::resize));
    }

    fn finish(&self, app: &mut App) {
        app.init_gizmo_group::<PreviewGrid>();
        let mut configs = app.world_mut().resource_mut::<GizmoConfigStore>();
        configs.config_mut::<PreviewGrid>().0.render_layers = preview_layer();
    }
}

fn preview_layer() -> RenderLayers {
    RenderLayers::layer(LAYER)
}

#[derive(Component)]
struct Orbit {
    center: Vec3,
    frame_distance: f32,
    pose: CameraPose,
    navigation: Navigation,
    last_cursor: Option<Vec2>,
    preset: Option<super::preferences::NavigationPreset>,
}

impl Orbit {
    fn new(center: Vec3, radius: f32, aspect: f32) -> Self {
        let radius = radius.max(0.0001);
        let vertical_half_fov = std::f32::consts::FRAC_PI_8;
        let horizontal_half_fov = (vertical_half_fov.tan() * aspect.max(0.05)).atan();
        let distance = 1.15 * radius / vertical_half_fov.min(horizontal_half_fov).sin();
        let mut orbit = Self {
            center,
            frame_distance: distance,
            pose: CameraPose {
                position: center.to_array(),
                yaw: 0.62,
                pitch: -0.42,
            },
            navigation: Navigation::default(),
            last_cursor: None,
            preset: None,
        };
        orbit.frame();
        orbit
    }

    fn frame(&mut self) {
        self.navigation
            .frame(&mut self.pose, self.center, self.frame_distance);
    }

    fn transform(&self) -> Transform {
        Transform::from_translation(Vec3::from(self.pose.position))
            .with_rotation(self.navigation.view_rotation(self.pose))
    }
}

fn preview_perspective() -> PerspectiveProjection {
    PerspectiveProjection {
        near: 0.001,
        far: 10_000.0,
        ..default()
    }
}

impl Default for Orbit {
    fn default() -> Self {
        Self::new(Vec3::ZERO, 3.0, 1.0)
    }
}

fn setup(mut commands: Commands) {
    let orbit = Orbit::default();
    commands.spawn((
        PreviewCamera,
        Camera3d::default(),
        Camera {
            is_active: false,
            ..default()
        },
        Projection::Perspective(preview_perspective()),
        orbit.transform(),
        orbit,
        preview_layer(),
        AmbientLight {
            brightness: 350.0,
            ..default()
        },
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 6500.0,
            ..default()
        },
        Transform::from_rotation(Quat::from_euler(EulerRot::YXZ, -0.55, -0.95, 0.0)),
        preview_layer(),
    ));
}

fn orbit(
    layout: Res<super::DockLayout>,
    mut cameras: Query<(&Camera, &mut Orbit, &mut Transform, &mut Projection), With<PreviewCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    overlays: viewport::PointerOverlays,
    mouse: Res<ButtonInput<MouseButton>>,
    scroll: Res<AccumulatedMouseScroll>,
    prefs: Res<InteractionPreferences>,
    keys: Res<ButtonInput<KeyCode>>,
    mut keyboard: MessageReader<KeyboardInput>,
    settings: Res<settings::SettingsView>,
    file_menu: Res<project_lifecycle::FileMenu>,
) {
    let (Ok((camera, mut orbit, mut transform, mut projection)), Ok(window)) =
        (cameras.single_mut(), windows.single())
    else {
        return;
    };
    let enabled = camera.is_active
        && window.focused
        && layout.drag.is_none()
        && !settings.is_open()
        && !file_menu.active();
    let rect = camera.logical_viewport_rect();
    let cursor = window.cursor_position();
    let over = enabled
        && !overlays.mouse_over()
        && cursor
            .zip(rect)
            .is_some_and(|(cursor, rect)| rect.contains(cursor));
    let mods = Modifiers::read(&keys);
    // A modeling drag follows the cursor, even on backends without raw mouse
    // motion. Re-anchor when a drag starts or the navigation preset changes.
    let same_preset = orbit.preset == Some(prefs.navigation);
    let delta = if enabled && same_preset && orbit.navigation.drag.is_some() {
        cursor
            .zip(orbit.last_cursor)
            .map_or(Vec2::ZERO, |(now, last)| now - last)
    } else {
        Vec2::ZERO
    };
    orbit.last_cursor = if enabled { cursor } else { None };
    orbit.preset = Some(prefs.navigation);
    if !same_preset {
        orbit
            .navigation
            .update_drag(false, false, prefs.navigation, &mouse, mods);
    }
    orbit
        .navigation
        .update_drag(enabled, over, prefs.navigation, &mouse, mods);
    let mut pose = orbit.pose;
    let drag = orbit.navigation.drag.map(|(_, drag)| drag);
    let (pan, wheel) = if over {
        navigation::wheel_binding(prefs.navigation, mods, scroll.unit, scroll.delta)
    } else {
        (None, 0.0)
    };
    orbit.navigation.move_pointer(
        &mut pose,
        drag,
        delta,
        wheel,
        rect.map_or(1.0, |r| r.height()),
    );
    if let Some(pan) = pan {
        orbit.navigation.apply(&mut pose, pan);
    }
    orbit.pose = pose;
    for event in keyboard.read() {
        if !over || !event.state.is_pressed() {
            continue;
        }
        let Some(command) = navigation::key_binding(prefs.navigation, event.key_code, mods) else {
            continue;
        };
        if event.repeat && !command.repeats() {
            continue;
        }
        match command {
            Command::FrameAll | Command::FrameSelected => orbit.frame(),
            _ => {
                let Orbit {
                    navigation, pose, ..
                } = &mut *orbit;
                navigation.apply(pose, command);
            }
        }
    }
    orbit
        .navigation
        .apply_projection(&mut projection, preview_perspective(), enabled);
    transform.set_if_neq(orbit.transform());
}

pub(super) fn build(parent: &mut ChildSpawnerCommands, style: &chat::Style) {
    parent
        .spawn((
            FocusPolicy::Pass,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(14.0),
                bottom: Val::Px(10.0),
                ..default()
            },
        ))
        .with_child((PreviewStatus, style.quiet("", 12.0), FocusPolicy::Pass));
}

#[derive(SystemParam)]
pub(super) struct PreviewUpdate<'w, 's> {
    files: Res<'w, PreviewFiles>,
    assets: Res<'w, AssetServer>,
    device: Res<'w, RenderDevice>,
    gltfs: Res<'w, Assets<Gltf>>,
    camera: Query<
        'w,
        's,
        (&'static Camera, &'static mut Orbit, &'static mut Transform),
        With<PreviewCamera>,
    >,
    labels: Query<'w, 's, &'static mut Text, With<PreviewStatus>>,
    work: Local<'s, Work>,
    commands: Commands<'w, 's>,
}

#[derive(Default)]
struct Work {
    target: Option<PathBuf>,
    job: Option<Job>,
    serial: u64,
    loading: Option<(Handle<Gltf>, Bounds, bool)>,
    memory_path: Option<PathBuf>,
    entity: Option<Entity>,
    settled: bool,
    status: String,
}

struct Job {
    receiver: Mutex<mpsc::Receiver<Result<Prepared, String>>>,
    stale: bool,
}

struct Prepared {
    bytes: Vec<u8>,
    bounds: Bounds,
    proxy: bool,
}

#[derive(Clone, Copy)]
struct Bounds {
    min: Vec3,
    max: Vec3,
}

impl Bounds {
    fn frame(self) -> OrbitFrame {
        let size = self.max - self.min;
        OrbitFrame {
            offset: -Vec3::new(
                self.min.x + size.x * 0.5,
                self.min.y,
                self.min.z + size.z * 0.5,
            ),
            target: Vec3::Y * size.y * 0.5,
            radius: size.length() * 0.5,
            size,
        }
    }
}

struct OrbitFrame {
    offset: Vec3,
    target: Vec3,
    radius: f32,
    size: Vec3,
}

// Estimate the uncompressed Bevy vertex and index uploads from accessor counts.
// In particular, flat normals expand an indexed triangle list to one vertex per index.
fn mesh_fits_device(doc: &gltf::Document, max_buffer_bytes: u64) -> bool {
    use gltf::mesh::{Mode, Semantic};
    doc.meshes().all(|mesh| {
        mesh.primitives().all(|primitive| {
            let Some(positions) = primitive.get(&Semantic::Positions) else {
                return true;
            };
            let mut vertices = positions.count() as u64;
            let mut indices = primitive.indices().map_or(0, |a| a.count() as u64);
            let flat =
                primitive.mode() == Mode::Triangles && primitive.get(&Semantic::Normals).is_none();
            if flat && indices != 0 {
                vertices = indices;
                indices = 0;
            }

            let mut stride: u64 = primitive
                .attributes()
                .map(|(semantic, _)| match semantic {
                    Semantic::Positions | Semantic::Normals => 12,
                    Semantic::Tangents | Semantic::Colors(0) | Semantic::Weights(0) => 16,
                    Semantic::TexCoords(0 | 1) | Semantic::Joints(0) => 8,
                    _ => 0,
                })
                .sum();
            if flat {
                stride += 12;
            }
            // Leave room for generated tangents on textured meshes.
            if primitive.get(&Semantic::TexCoords(0)).is_some()
                && primitive.get(&Semantic::Tangents).is_none()
            {
                stride += 16;
            }
            let limit = max_buffer_bytes & !3; // GPU copies are four-byte aligned.
            vertices.saturating_mul(stride) <= limit && indices.saturating_mul(4) <= limit
        })
    })
}

fn prepare(path: &Path, max_model_bytes: u64, max_buffer_bytes: u64) -> Result<Prepared, String> {
    use std::io::Read;
    let open_error = |error| format!("Could not open the active GLB: {error}");
    let file = std::fs::File::open(path).map_err(open_error)?;
    let triposg = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("triposg-"));
    let buffer_error = "The active GLB needs a mesh buffer larger than this GPU allows.";
    let proxy = |file| {
        let (bytes, [min, max]) = triposg::proxy(file)?;
        let doc = gltf::Gltf::from_slice(&bytes).map_err(|error| error.to_string())?;
        if !mesh_fits_device(&doc.document, max_buffer_bytes) {
            return Err(buffer_error.into());
        }
        let bytes = super::trellis_mesh::two_sided_glb(&bytes)
            .map_err(|error| error.to_string())?
            .unwrap_or(bytes);
        Ok(Prepared {
            bytes,
            bounds: Bounds {
                min: Vec3::from_array(min),
                max: Vec3::from_array(max),
            },
            proxy: true,
        })
    };
    if file.metadata().map_err(open_error)?.len() > max_model_bytes {
        return if triposg {
            proxy(file)
        } else {
            Err("The active GLB is too large to preview.".into())
        };
    }
    // Local TripoSG exports can blow the upload limit without coming close to
    // the file limit. Check the JSON chunk before reading the full mesh into RAM.
    if triposg
        && triposg::document(std::fs::File::open(path).map_err(open_error)?)
            .is_ok_and(|doc| !mesh_fits_device(&doc.document, max_buffer_bytes))
    {
        return proxy(file);
    }
    let mut bytes = Vec::new();
    file.take(max_model_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(open_error)?;
    if bytes.len() as u64 > max_model_bytes {
        return Err("The active GLB is too large to preview.".into());
    }
    let bytes = meshopt::decode(bytes)?;
    let bytes =
        match super::trellis_mesh::two_sided_glb(&bytes).map_err(|error| error.to_string())? {
            Some(repaired) => repaired,
            None => bytes,
        };
    let gltf = gltf::Gltf::from_slice(&bytes).map_err(|error| error.to_string())?;
    if !mesh_fits_device(&gltf.document, max_buffer_bytes) {
        return if triposg {
            proxy(std::fs::File::open(path).map_err(open_error)?)
        } else {
            Err(buffer_error.into())
        };
    }
    let scene = gltf
        .default_scene()
        .or_else(|| gltf.scenes().next())
        .ok_or("The active GLB has no scene.")?;
    let mut bounds = Bounds {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };
    let mut nodes: Vec<_> = scene.nodes().map(|node| (node, Mat4::IDENTITY)).collect();
    let mut visits = 0;
    while let Some((node, parent)) = nodes.pop() {
        // A malformed graph must not hang the worker.
        visits += 1;
        if visits > 100_000 {
            return Err("The active GLB has too many scene nodes.".into());
        }
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        nodes.extend(node.children().map(|child| (child, world)));
        if let Some(mesh) = node.mesh() {
            for primitive in mesh.primitives() {
                let reader = primitive.reader(|buffer| match buffer.source() {
                    gltf::buffer::Source::Bin => gltf.blob.as_deref(),
                    gltf::buffer::Source::Uri(_) => None,
                });
                for position in reader.read_positions().into_iter().flatten() {
                    let position = world.transform_point3(Vec3::from_array(position));
                    bounds.min = bounds.min.min(position);
                    bounds.max = bounds.max.max(position);
                }
            }
        }
    }
    if !bounds.min.is_finite()
        || !bounds.max.is_finite()
        || !(bounds.max - bounds.min).length().is_finite()
    {
        return Err("The active GLB has no previewable geometry.".into());
    }
    Ok(Prepared {
        bytes,
        bounds,
        proxy: false,
    })
}

/// Before the render world can extract a spawned preview, isolate every child
/// (RenderLayers is not inherited). Imported cameras and lights are disabled
/// at load time, so only this viewport supplies those.
fn isolate(
    event: On<WorldInstanceReady>,
    spawner: Res<WorldInstanceSpawner>,
    mut commands: Commands,
) {
    for entity in spawner.iter_instance_entities(event.instance_id) {
        commands.entity(entity).insert(preview_layer());
    }
}

pub(super) fn update(mut preview: PreviewUpdate, editor: Res<Editor>) {
    let target = editor
        .modeling
        .mesh_open()
        .then(|| editor.modeling.active().model.as_deref())
        .flatten();
    let work = &mut *preview.work;
    if target != work.target.as_deref() {
        work.target = target.map(Path::to_path_buf);
        work.settled = false;
        work.status.clear();
        work.loading = None;
        if let Some(entity) = work.entity.take() {
            preview.commands.entity(entity).try_despawn();
        }
        if let Some(path) = work.memory_path.take() {
            preview.files.0.remove_asset(&path);
        }
        if let Some(job) = &mut work.job {
            job.stale = true;
        }
        if let Ok((_, mut orbit, mut transform)) = preview.camera.single_mut() {
            *orbit = Orbit::default();
            *transform = orbit.transform();
        }
    }
    let result = work.job.as_mut().and_then(|job| {
        let result = match job.receiver.get_mut().expect("preview receiver").try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("The preview worker stopped.".into()),
        };
        Some((job.stale, result))
    });
    if let Some((stale, result)) = result {
        work.job = None;
        if !stale {
            match result {
                Ok(Prepared {
                    bytes,
                    bounds,
                    proxy,
                }) => {
                    work.serial += 1;
                    let path = format!("preview-{}.glb", work.serial);
                    preview.files.0.insert_asset(Path::new(&path), bytes);
                    let gltf = preview
                        .assets
                        .load_builder()
                        .with_settings(|settings: &mut GltfLoaderSettings| {
                            settings.load_cameras = false;
                            settings.load_lights = false;
                            settings.load_animations = false;
                        })
                        .load(format!("{SOURCE}://{path}"));
                    work.memory_path = Some(PathBuf::from(path));
                    work.loading = Some((gltf, bounds, proxy));
                }
                Err(error) => {
                    work.status = error;
                    work.settled = true;
                }
            }
        }
    }
    if let Some((handle, bounds, proxy)) = &work.loading {
        if let Some(gltf) = preview.gltfs.get(handle) {
            if let Some(scene) = gltf.default_scene.as_ref().or(gltf.scenes.first()) {
                let frame = bounds.frame();
                work.entity = Some(
                    preview
                        .commands
                        .spawn((
                            WorldAssetRoot(scene.clone()),
                            Transform::from_translation(frame.offset),
                        ))
                        .observe(isolate)
                        .id(),
                );
                if let Ok((camera, mut orbit, mut transform)) = preview.camera.single_mut() {
                    let aspect = camera
                        .physical_viewport_size()
                        .map_or(1.0, |size| size.x as f32 / size.y.max(1) as f32);
                    *orbit = Orbit::new(frame.target, frame.radius, aspect);
                    *transform = orbit.transform();
                }
                work.status = format!(
                    "{}{:.2} × {:.2} × {:.2} m  •  Scroll to zoom",
                    if *proxy {
                        "Simplified preview  •  "
                    } else {
                        ""
                    },
                    frame.size.x,
                    frame.size.y,
                    frame.size.z
                );
            } else {
                work.status = "The active GLB has no scene.".into();
            }
            work.loading = None;
            work.settled = true;
        } else if let Some(bevy::asset::LoadState::Failed(error)) =
            preview.assets.get_load_state(handle.id())
        {
            work.status = format!("Could not load the active GLB: {error}");
            work.loading = None;
            work.settled = true;
        }
    }
    if work.job.is_none() && work.loading.is_none() && !work.settled {
        if let Some(path) = work.target.clone() {
            let (sender, receiver) = mpsc::channel();
            let max_buffer_bytes = preview.device.limits().max_buffer_size;
            match std::thread::Builder::new()
                .name("arcana-model-preview".into())
                .spawn(move || {
                    let _ = sender.send(prepare(&path, MAX_MODEL_BYTES, max_buffer_bytes));
                }) {
                Ok(_) => {
                    work.job = Some(Job {
                        receiver: Mutex::new(receiver),
                        stale: false,
                    })
                }
                Err(error) => {
                    work.status = format!("Could not start the model preview: {error}");
                    work.settled = true;
                }
            }
        }
    }
    let status = match (work.target.is_some(), work.status.is_empty()) {
        (false, _) => "No active model",
        (true, true) => "Loading model preview…",
        (true, false) => &work.status,
    };
    for mut label in &mut preview.labels {
        if label.0 != status {
            label.0 = status.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexed_mesh_without_normals_uses_expanded_vertex_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("triposg-test.glb");
        ::triposg::mesh::write_glb(
            &path,
            &::triposg::mesh::Mesh {
                vertices: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                triangles: vec![[0, 1, 2]; 3],
            },
        )
        .unwrap();
        // Three triangles expand to nine 24-byte vertices; the proxy deduplicates them.
        assert!(!prepare(&path, MAX_MODEL_BYTES, 216).unwrap().proxy);
        assert!(prepare(&path, MAX_MODEL_BYTES, 215).unwrap().proxy);
        assert!(prepare(&path, MAX_MODEL_BYTES, 71).is_err());
        assert!(prepare(&path, 0, 216).unwrap().proxy);
        let imported = dir.path().join("imported.glb");
        std::fs::rename(path, &imported).unwrap();
        assert!(prepare(&imported, MAX_MODEL_BYTES, 215).is_err());
    }

    #[test]
    #[ignore = "requires a real oversized TripoSG GLB"]
    fn oversized_triposg_export_loads_a_bounded_preview() {
        const DEVICE_LIMIT: u64 = 2_147_483_647;
        let path = std::env::var_os("ARCANA_TEST_OVERSIZED_TRIPOSG")
            .expect("set ARCANA_TEST_OVERSIZED_TRIPOSG to a real TripoSG GLB");
        let path = Path::new(&path);
        let before = path.metadata().unwrap();
        assert!(before.len() <= MAX_MODEL_BYTES);
        let doc = triposg::document(std::fs::File::open(path).unwrap()).unwrap();
        assert!(!mesh_fits_device(&doc.document, DEVICE_LIMIT));
        let start = std::time::Instant::now();
        let preview = prepare(path, MAX_MODEL_BYTES, DEVICE_LIMIT).unwrap();
        assert!(preview.proxy);
        assert!((preview.bytes.len() as u64) < before.len());
        let glb = gltf::Gltf::from_slice(&preview.bytes).unwrap();
        assert!(mesh_fits_device(&glb.document, DEVICE_LIMIT));
        let primitive = glb.meshes().next().unwrap().primitives().next().unwrap();
        let triangles = primitive.indices().unwrap().count() / 3;
        assert!((1..=800_000).contains(&triangles));
        let after = path.metadata().unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());
        eprintln!(
            "{} source bytes -> {} preview bytes, {triangles} triangles in {:.2}s",
            before.len(),
            preview.bytes.len(),
            start.elapsed().as_secs_f64()
        );
    }

    #[test]
    fn framing_centers_and_grounds_model_without_scaling() {
        let bounds = Bounds {
            min: Vec3::new(4.0, -5.0, 16.0),
            max: Vec3::new(6.0, 3.0, 20.0),
        };
        let frame = bounds.frame();
        assert_eq!(frame.size, Vec3::new(2.0, 8.0, 4.0));
        assert_eq!(bounds.min + frame.offset, Vec3::new(-1.0, 0.0, -2.0));
        assert_eq!(bounds.max + frame.offset, Vec3::new(1.0, 8.0, 2.0));
        let narrow = Orbit::new(frame.target, frame.radius, 0.5);
        let wide = Orbit::new(frame.target, frame.radius, 2.0);
        assert!(narrow.frame_distance > wide.frame_distance);
    }
}
