//! The Modeling canvas is a separate 3D view of the active project-local GLB.

mod meshopt;

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex};

use bevy::asset::io::memory::{Dir, MemoryAssetReader};
use bevy::asset::io::AssetSourceBuilder;
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::SystemParam;
use bevy::gizmos::config::{GizmoConfigGroup, GizmoConfigStore};
use bevy::gltf::{Gltf, GltfLoaderSettings};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::ui::FocusPolicy;
use bevy::world_serialization::{WorldAssetRoot, WorldInstanceReady, WorldInstanceSpawner};

use super::*;

const SOURCE: &str = "model-preview";
const LAYER: usize = 28;
const MAX_MODEL_BYTES: u64 = 128 * 1024 * 1024;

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
    radius: f32,
    distance: f32,
    yaw: f32,
    pitch: f32,
    dragging: bool,
}

impl Orbit {
    fn new(center: Vec3, radius: f32, aspect: f32) -> Self {
        let radius = radius.max(0.0001);
        let vertical_half_fov = std::f32::consts::FRAC_PI_8;
        let horizontal_half_fov = (vertical_half_fov.tan() * aspect.max(0.05)).atan();
        let distance = 1.15 * radius / vertical_half_fov.min(horizontal_half_fov).sin();
        Self {
            center,
            radius,
            distance,
            yaw: 0.62,
            pitch: 0.42,
            dragging: false,
        }
    }

    fn transform(&self) -> Transform {
        let rotation = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch);
        let position = self.center + rotation * Vec3::Z * self.distance;
        Transform::from_translation(position).looking_at(self.center, Vec3::Y)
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
        Projection::Perspective(PerspectiveProjection {
            near: 0.001,
            far: 10_000.0,
            ..default()
        }),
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
    mut cameras: Query<(&Camera, &mut Orbit, &mut Transform), With<PreviewCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    overlays: viewport::PointerOverlays,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
) {
    let (Ok((camera, mut orbit, mut transform)), Ok(window)) =
        (cameras.single_mut(), windows.single())
    else {
        return;
    };
    let over = camera.is_active
        && !overlays.mouse_over()
        && window.cursor_position().is_some_and(|mouse| {
            camera
                .logical_viewport_rect()
                .is_some_and(|rect| rect.contains(mouse))
        });
    let pressed = mouse.pressed(MouseButton::Right) || mouse.pressed(MouseButton::Middle);
    if !camera.is_active || !pressed {
        orbit.dragging = false;
    } else if over
        && (mouse.just_pressed(MouseButton::Right) || mouse.just_pressed(MouseButton::Middle))
    {
        orbit.dragging = true;
    }
    if orbit.dragging && motion.delta != Vec2::ZERO {
        orbit.yaw -= motion.delta.x * 0.008;
        orbit.pitch = (orbit.pitch + motion.delta.y * 0.008).clamp(-1.5, 1.5);
        *transform = orbit.transform();
    }
    if over && scroll.delta.y != 0.0 {
        let scale = match scroll.unit {
            bevy::input::mouse::MouseScrollUnit::Line => 0.15,
            bevy::input::mouse::MouseScrollUnit::Pixel => 0.002,
        };
        orbit.distance = (orbit.distance * (-scroll.delta.y * scale).exp())
            .clamp(orbit.radius * 0.25, orbit.radius * 100.0);
        *transform = orbit.transform();
    }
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
    loading: Option<(Handle<Gltf>, Bounds)>,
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

fn prepare(path: &Path) -> Result<Prepared, String> {
    let bytes = std::fs::File::open(path)
        .and_then(|file| {
            use std::io::Read;
            let mut bytes = Vec::new();
            file.take(MAX_MODEL_BYTES + 1).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .map_err(|error| format!("Could not open the active GLB: {error}"))?;
    if bytes.len() as u64 > MAX_MODEL_BYTES {
        return Err("The active GLB is too large to preview.".into());
    }
    let bytes = meshopt::decode(bytes)?;
    let gltf = gltf::Gltf::from_slice(&bytes).map_err(|error| error.to_string())?;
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
    Ok(Prepared { bytes, bounds })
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
        .open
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
                Ok(Prepared { bytes, bounds }) => {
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
                    work.loading = Some((gltf, bounds));
                }
                Err(error) => {
                    work.status = error;
                    work.settled = true;
                }
            }
        }
    }
    if let Some((handle, bounds)) = &work.loading {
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
                    "{:.2} × {:.2} × {:.2} m  •  Right-drag to orbit  •  Scroll to zoom",
                    frame.size.x, frame.size.y, frame.size.z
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
            match std::thread::Builder::new()
                .name("arcana-model-preview".into())
                .spawn(move || {
                    let _ = sender.send(prepare(&path));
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
        assert!(narrow.distance > wide.distance);
    }
}
