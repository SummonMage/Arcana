//! Opt-in, single-file hot reload. No file watcher or network asset sources.
use crate::bevy_lab::large::local_scene;
use bevy::{
    asset::AssetPlugin,
    camera::{primitives::Aabb, visibility::RenderLayers, RenderTarget},
    gltf::GltfLoaderSettings,
    prelude::*,
    render::render_resource::TextureFormat,
    transform::helper::TransformHelper,
    ui::FocusPolicy,
    world_serialization::WorldInstanceReady,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const STAGE: RenderLayers = RenderLayers::layer(58);
const ENV: &str = "ARCANA_HOT_GLTF";

#[derive(Component)]
#[require(Transform, Visibility)]
struct Preview(Option<String>);

#[derive(PartialEq)]
enum Load {
    Idle,
    Reloading,
    Loading,
}

#[derive(Component)]
struct Watch {
    path: String,
    modified: Option<SystemTime>,
    file: Option<Handle<Gltf>>,
    next_check: Duration,
    load: Load,
    sample: Entity,
    label: Entity,
}

#[derive(Resource)]
struct AssetDirectory(PathBuf);

pub(crate) fn plugin(app: &mut App) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let plugins = app.get_added_plugins::<AssetPlugin>();
        let path = plugins.first().map_or("assets", |plugin| &plugin.file_path);
        let root = bevy::asset::io::file::FileAssetReader::get_base_path().join(path);
        app.insert_resource(AssetDirectory(root));
    }
    app.add_systems(
        Update,
        (
            setup,
            poll.run_if(any_with_component::<Watch>)
                .run_if(resource_exists::<Messages<AssetEvent<Gltf>>>),
        )
            .chain(),
    );
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "hot_asset_reloading" {
        return false;
    }
    commands.entity(root).insert(Preview(
        std::env::var(ENV).ok().filter(|path| local_scene(path)),
    ));
    true
}

fn setup(
    mut commands: Commands,
    roots: Query<(Entity, &Preview), Added<Preview>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    directory: Option<Res<AssetDirectory>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials)
    else {
        return;
    };
    for (root, preview) in &roots {
        let screen = images.add(Image::new_target_texture(
            1280,
            720,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ));
        commands.spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ImageNode::new(screen.clone()),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
        commands.spawn((
            ChildOf(root),
            Camera3d::default(),
            Camera {
                order: -15,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.04, 0.09, 0.16)),
                ..default()
            },
            RenderTarget::Image(screen.into()),
            STAGE,
            Msaa::Off,
            Transform::from_xyz(3., 2., 6.).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        commands.spawn((
            ChildOf(root),
            DirectionalLight::default(),
            Transform::from_xyz(5., 9., 4.).looking_at(Vec3::ZERO, Vec3::Y),
            STAGE,
        ));
        let sample = commands
            .spawn((ChildOf(root), Transform::default(), Visibility::Inherited))
            .id();
        commands.spawn((
            ChildOf(sample),
            Mesh3d(meshes.add(Sphere::new(1.))),
            MeshMaterial3d(materials.add(Color::srgb(0.13, 0.71, 0.85))),
            STAGE,
        ));
        commands.spawn((
            ChildOf(sample),
            Mesh3d(meshes.add(Torus::new(1.3, 1.65))),
            MeshMaterial3d(materials.add(Color::srgb(1., 0.59, 0.21))),
            Transform::from_rotation(Quat::from_rotation_z(-0.4)),
            STAGE,
        ));
        let label = commands
            .spawn((
                ChildOf(root),
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(6),
                    bottom: percent(4),
                    padding: UiRect::all(px(8)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.95)),
                Text::new(format!(
                    "Procedural fallback • set {ENV} to an asset-relative .glb or .gltf"
                )),
                TextFont::from_font_size(15.),
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ))
            .id();
        if let (Some(path), Some(_)) = (&preview.0, &directory) {
            commands.spawn((
                ChildOf(root),
                Transform::default(),
                Visibility::Inherited,
                Watch {
                    path: path.clone(),
                    modified: None,
                    file: None,
                    next_check: Duration::ZERO,
                    load: Load::Idle,
                    sample,
                    label,
                },
            ));
        }
    }
}

// Resolve each time, including after a replacement by rename. A symlink must
// not turn a previously valid watch into a probe outside the asset directory.
fn modified(directory: &Path, path: &str) -> Option<SystemTime> {
    let root = directory.canonicalize().ok()?;
    let file = root.join(path).canonicalize().ok()?;
    if !file.starts_with(root) {
        return None;
    }
    let metadata = file.metadata().ok()?;
    if metadata.is_file() {
        metadata.modified().ok()
    } else {
        None
    }
}

fn poll(
    mut commands: Commands,
    time: Res<Time<Real>>,
    directory: Res<AssetDirectory>,
    server: Res<AssetServer>,
    files: Res<Assets<Gltf>>,
    mut events: MessageReader<AssetEvent<Gltf>>,
    mut watches: Query<(Entity, &mut Watch)>,
) {
    // reload() queues work asynchronously. Don't respawn from an old, still
    // readable Gltf until Bevy publishes the replacement.
    for event in events.read() {
        for (_, mut watch) in &mut watches {
            if watch.load == Load::Reloading
                && watch
                    .file
                    .as_ref()
                    .is_some_and(|file| event.is_modified(file.id()) || event.is_added(file.id()))
            {
                watch.load = Load::Loading;
            }
        }
    }
    for (entity, mut watch) in &mut watches {
        let checking = time.elapsed() >= watch.next_check;
        if checking {
            let first = watch.next_check.is_zero();
            watch.next_check = time.elapsed() + Duration::from_millis(500);
            let stamp = modified(&directory.0, &watch.path);
            if first || stamp != watch.modified {
                watch.modified = stamp;
                commands.entity(entity).despawn_children();
                commands.entity(watch.sample).insert(Visibility::Inherited);
                if stamp.is_none() {
                    watch.load = Load::Idle;
                    commands.entity(watch.label).insert(Text::new(format!(
                        "Procedural fallback • waiting for {}",
                        watch.path
                    )));
                    continue;
                }
                if watch.file.is_some() {
                    watch.load = Load::Reloading;
                    server.reload(watch.path.clone());
                } else {
                    watch.file = Some(
                        server
                            .load_builder()
                            .with_settings(|settings: &mut GltfLoaderSettings| {
                                settings.load_cameras = false;
                                settings.load_lights = false;
                            })
                            .load(watch.path.clone()),
                    );
                    watch.load = Load::Loading;
                }
                commands.entity(watch.label).insert(Text::new(format!(
                    "Procedural fallback • loading {}",
                    watch.path
                )));
            }
        }
        if watch.load == Load::Idle {
            continue;
        }
        let Some(id) = watch.file.as_ref().map(Handle::id) else {
            continue;
        };
        if server.load_state(id).is_failed()
            || server.recursive_dependency_load_state(id).is_failed()
        {
            if checking {
                commands.entity(watch.label).insert(Text::new(format!(
                    "Procedural fallback • load failed, watching {}",
                    watch.path
                )));
            }
            continue;
        }
        if watch.load == Load::Reloading || !server.is_loaded_with_dependencies(id) {
            continue;
        }
        let Some(file) = files.get(id) else { continue };
        watch.load = Load::Idle;
        if let Some(scene) = file.default_scene.as_ref().or_else(|| file.scenes.first()) {
            commands
                .spawn((ChildOf(entity), WorldAssetRoot(scene.clone())))
                .observe(scene_ready);
        } else {
            commands.entity(watch.label).insert(Text::new(format!(
                "Procedural fallback • no scene in {}",
                watch.path
            )));
        }
    }
}

fn scene_ready(
    event: On<WorldInstanceReady>,
    mut commands: Commands,
    parents: Query<&ChildOf>,
    watches: Query<&Watch>,
    children: Query<&Children>,
    models: Query<&Aabb, With<Mesh3d>>,
    transforms: TransformHelper,
) {
    let root = event.entity;
    let Ok(parent) = parents.get(root) else {
        return;
    };
    let Ok(watch) = watches.get(parent.parent()) else {
        return;
    };
    let mut low = Vec3::splat(f32::INFINITY);
    let mut high = -low;
    for child in children.iter_descendants(root) {
        commands.entity(child).insert(STAGE);
        let Ok(bounds) = models.get(child) else {
            continue;
        };
        let Ok(transform) = transforms.compute_global_transform(child) else {
            continue;
        };
        let affine = transform.affine();
        let center: Vec3 = affine.transform_point3a(bounds.center).into();
        let extent: Vec3 = (affine.matrix3.abs() * bounds.half_extents).into();
        low = low.min(center - extent);
        high = high.max(center + extent);
    }
    let radius = (high - low).length() * 0.5;
    if !radius.is_finite() || radius <= 0. {
        commands.entity(root).insert(Visibility::Hidden);
        commands.entity(watch.label).insert(Text::new(format!(
            "Procedural fallback • no renderable mesh in {}",
            watch.path
        )));
        return;
    }
    let scale = 2. / radius;
    commands.entity(root).insert(Transform {
        translation: -(low + high) * 0.5 * scale,
        scale: Vec3::splat(scale),
        ..default()
    });
    commands.entity(watch.sample).insert(Visibility::Hidden);
    commands.entity(watch.label).insert(Text::new(format!(
        "Watching {} • save the file to reload",
        watch.path
    )));
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use bevy::{
        asset::uuid::Uuid, gltf::GltfPlugin, world_serialization::WorldSerializationPlugin,
    };
    use std::{fs, thread};

    #[test]
    fn missing_file_shows_meshes_then_reloads_only_after_mtime_changes() {
        let dir = std::env::temp_dir().join(format!("arcana-hot-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("sample.gltf");
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin {
                file_path: dir.to_string_lossy().into_owned(),
                watch_for_changes_override: Some(false),
                ..default()
            },
            WorldSerializationPlugin,
            bevy::mesh::MeshPlugin,
            bevy::image::ImagePlugin::default(),
            bevy::animation::AnimationPlugin,
            GltfPlugin::default(),
        ))
        .init_asset::<StandardMaterial>();
        plugin(&mut app);
        app.finish();
        app.cleanup();
        let root = app
            .world_mut()
            .spawn(Preview(Some("sample.gltf".into())))
            .id();
        app.update();
        let world = app.world_mut();
        let mut watches = world.query::<&Watch>();
        let watch = watches.single(world).unwrap();
        let sample = watch.sample;
        assert!(watch.file.is_none());
        assert_eq!(
            world.get::<Visibility>(sample),
            Some(&Visibility::Inherited)
        );
        assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 2);

        let triangle = r#"{
            "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
            "nodes":[{"name":"original","mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,
                "type":"VEC3","min":[-1,0,0],"max":[1,1,0]}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "buffers":[{"byteLength":36,"uri":"data:application/octet-stream;base64,AACAvwAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}]
        }"#;
        fs::write(&path, triangle).unwrap();
        force_check(&mut app);
        let original = wait_for_scene(&mut app, sample, "original");
        let before = modified(&dir, "sample.gltf").unwrap();
        fs::write(&path, triangle.replace("original", "reloaded")).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(before).unwrap();
        force_check(&mut app);
        assert_eq!(
            app.world().get::<Visibility>(sample),
            Some(&Visibility::Hidden)
        );
        assert!(app.world().get::<Name>(original).is_some());

        file.set_modified(before + Duration::from_secs(10)).unwrap();
        drop(file);
        force_check(&mut app);
        wait_for_scene(&mut app, sample, "reloaded");
        assert!(app.world().get::<Name>(original).is_none());
        fs::remove_file(path).unwrap();
        force_check(&mut app);
        assert_eq!(
            app.world().get::<Visibility>(sample),
            Some(&Visibility::Inherited)
        );
        app.world_mut().despawn(root);
        assert_eq!(watches.iter(app.world()).count(), 0);
        fs::remove_dir(dir).unwrap();
    }

    fn force_check(app: &mut App) {
        let world = app.world_mut();
        world
            .query::<&mut Watch>()
            .single_mut(world)
            .unwrap()
            .next_check = Duration::from_nanos(1);
        app.update();
    }

    fn wait_for_scene(app: &mut App, sample: Entity, expected: &str) -> Entity {
        for _ in 0..500 {
            app.update();
            let world = app.world_mut();
            if world.get::<Visibility>(sample) == Some(&Visibility::Hidden) {
                for (entity, name, layer) in
                    world.query::<(Entity, &Name, &RenderLayers)>().iter(world)
                {
                    if name.as_str() == expected {
                        assert_eq!(*layer, STAGE);
                        return entity;
                    }
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("no rendered instance for {expected}");
    }
}
