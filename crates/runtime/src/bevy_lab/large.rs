//! The named scenes are optional local assets, not bundled replicas. Keep an
//! original sample visible until the user's first glTF scene is ready.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    asset::RenderAssetUsages,
    camera::{
        primitives::Aabb,
        visibility::{RenderLayers, VisibleEntities},
        RenderTarget,
    },
    gltf::GltfLoaderSettings,
    image::{CompressedImageFormatSupport, CompressedImageFormats, ImageFilterMode, ImageSampler},
    input::mouse::AccumulatedMouseMotion,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    transform::helper::TransformHelper,
    ui::{FocusPolicy, RelativeCursorPosition},
    world_serialization::WorldInstanceReady,
};
use std::{any::TypeId, collections::HashMap};

const STAGE: RenderLayers = RenderLayers::layer(54);

#[derive(Component, Clone, Copy, PartialEq)]
enum Demo {
    City,
    Bistro,
    Hotel,
    Hangar,
    Mips,
    Model,
    Compression,
    TestImage,
}

impl Demo {
    fn source(self) -> Option<&'static str> {
        Some(match self {
            Self::City => "ARCANA_BEVY_CITY",
            Self::Bistro => "ARCANA_BISTRO",
            Self::Hotel => "ARCANA_CALDERA_HOTEL",
            Self::Hangar => "ARCANA_ZERO_DAY",
            Self::Model => "ARCANA_MIPMAP_GLTF",
            _ => return None,
        })
    }
}

#[derive(Component)]
struct External {
    sample: Entity,
    camera: Entity,
    file: Handle<Gltf>,
}

#[derive(Component)]
struct Viewer {
    demo: Demo,
    screen: Entity,
    label: Entity,
    source: String,
    home: Transform,
    film: Option<Entity>,
    cinematic: bool,
    progress: f32,
    seconds: f32,
    frames: u32,
    fps: f32,
    benchmark: Option<Benchmark>,
    result: String,
}

struct Benchmark {
    frame: u32,
    step: u32,
    seconds: f32,
}

impl Benchmark {
    fn new(dt: f32) -> Self {
        Self {
            frame: 0,
            step: (3. / dt.max(0.001)).max(60.) as u32,
            seconds: 0.,
        }
    }

    fn advance(&mut self, dt: f32) -> Option<usize> {
        self.seconds += dt;
        self.frame += 1;
        let index = self.frame / self.step;
        (index < 3).then_some(index as usize)
    }
}

fn tour(home: Transform, progress: f32) -> Transform {
    let phase = std::f32::consts::TAU * progress;
    let mut pose = home;
    pose.translation += *home.forward() * (5. * (1. - phase.cos())) + *home.right() * phase.sin();
    pose
}

fn presets(home: Transform) -> [Transform; 3] {
    [
        home,
        Transform::from_xyz(-6., 3., 7.).looking_at(Vec3::Y * 2., Vec3::Y),
        Transform::from_xyz(9., 11., -10.).looking_at(Vec3::Y, Vec3::Y),
    ]
}

fn navigate(
    mut viewers: Query<(&mut Viewer, &mut Transform, &VisibleEntities)>,
    films: Query<&GlobalTransform>,
    mut labels: Query<&mut Text>,
    screens: Query<&RelativeCursorPosition>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    motion: Option<Res<AccumulatedMouseMotion>>,
    blocked: Option<Res<ControlsBlocked>>,
    time: Option<Res<Time<Real>>>,
) {
    let dt = time.as_ref().map_or(0., |t| t.delta_secs());
    for (mut view, mut pose, visible) in &mut viewers {
        let hovered = screens.get(view.screen).is_ok_and(|s| s.cursor_over);
        let active = hovered && !blocked.as_ref().is_some_and(|b| b.0);
        let keys = keys.as_ref().filter(|_| active);
        let views = presets(view.home);
        let mut refresh = view.is_changed();
        if let Some(keys) = keys {
            if matches!(view.demo, Demo::Bistro | Demo::Hotel) {
                if keys.just_pressed(KeyCode::KeyI) {
                    info!("Large scene camera: {:?}", *pose);
                }
                if keys.just_pressed(KeyCode::KeyB) && view.benchmark.is_none() {
                    view.benchmark = Some(Benchmark::new(dt));
                    view.result.clear();
                    view.cinematic = false;
                    *pose = views[0];
                }
                if view.benchmark.is_none() {
                    for (i, key) in [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3]
                        .into_iter()
                        .enumerate()
                    {
                        if keys.just_pressed(key) {
                            *pose = views[i];
                            view.cinematic = false;
                        }
                    }
                }
            }
            if view.benchmark.is_none()
                && ((view.demo == Demo::Hangar && keys.just_pressed(KeyCode::KeyC))
                    || (view.demo == Demo::Bistro && keys.just_pressed(KeyCode::Space)))
            {
                view.cinematic = !view.cinematic;
                refresh = true;
            }
            if keys.just_pressed(KeyCode::KeyR) {
                *pose = view.home;
                view.progress = 0.;
                view.benchmark = None;
                view.cinematic = false;
                refresh = true;
            }
        }
        if let Some(bench) = &mut view.benchmark {
            if let Some(index) = bench.advance(dt) {
                *pose = views[index];
            } else {
                let ms = 1000. * bench.seconds / bench.frame as f32;
                view.result = format!(" • benchmark {ms:.2} ms/frame");
                view.benchmark = None;
                *pose = views[0];
                refresh = true;
            }
        } else if view.cinematic {
            view.progress = (view.progress + dt / 16.).fract();
            if let Some(film) = view.film.and_then(|e| films.get(e).ok()) {
                let (_, rotation, translation) = film.to_scale_rotation_translation();
                *pose = Transform::from_translation(translation).with_rotation(rotation);
            } else {
                *pose = tour(view.home, view.progress);
            }
        } else if let Some(keys) = keys {
            if let Some(motion) = motion.as_ref().filter(|_| {
                buttons
                    .as_ref()
                    .is_some_and(|b| b.pressed(MouseButton::Right))
            }) {
                let (yaw, pitch, _) = pose.rotation.to_euler(EulerRot::YXZ);
                pose.rotation = Quat::from_euler(
                    EulerRot::YXZ,
                    yaw - motion.delta.x * 0.003,
                    (pitch - motion.delta.y * 0.003).clamp(-1.55, 1.55),
                    0.,
                );
            }
            let axis = |a, b| keys.pressed(a) as i32 as f32 - keys.pressed(b) as i32 as f32;
            let dir = *pose.forward() * axis(KeyCode::KeyW, KeyCode::KeyS)
                + *pose.right() * axis(KeyCode::KeyD, KeyCode::KeyA)
                + Vec3::Y * axis(KeyCode::KeyE, KeyCode::KeyQ);
            let speed = if keys.pressed(KeyCode::ShiftLeft) {
                18.
            } else {
                4.
            };
            pose.translation += dir.normalize_or_zero() * speed * dt.min(0.1);
        }
        view.frames += 1;
        view.seconds += dt;
        if view.seconds >= 0.25 {
            view.fps = view.frames as f32 / view.seconds;
            view.frames = 0;
            view.seconds = 0.;
            refresh = true;
        }
        if refresh {
            let Ok(mut label) = labels.get_mut(view.label) else {
                continue;
            };
            let mode = if view.benchmark.is_some() {
                "Benchmark"
            } else if view.cinematic {
                "Flythrough"
            } else {
                "Free camera"
            };
            label.0 = format!(
                "{}\n{mode} • {:.0} fps • {} visible meshes{}",
                view.source,
                view.fps,
                visible.len(TypeId::of::<Mesh3d>()),
                view.result
            );
        }
    }
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (setup, load_scenes, navigate).chain());
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "bevy_city" => Demo::City,
        "bistro" => Demo::Bistro,
        "caldera_hotel" => Demo::Hotel,
        "zero_day" => Demo::Hangar,
        "mipmap_generator" => Demo::Mips,
        "mipmap_generator:load_gltf" => Demo::Model,
        "mipmap_generator:test_compression" => Demo::Compression,
        "mipmap_generator:test_image" => Demo::TestImage,
        _ => return false,
    };
    commands.entity(root).insert(demo);
    true
}

// Do not let an environment value select another asset source, an absolute
// path, a parent directory, an encoded path or an arbitrary subasset.
pub(super) fn local_scene(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("glb") || ext.eq_ignore_ascii_case("gltf"))
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part.trim() == part
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._-()".contains(c))
        })
}

fn setup(
    mut commands: Commands,
    roots: Query<(Entity, &Demo), Added<Demo>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    server: Option<Res<AssetServer>>,
    files: Option<Res<Assets<Gltf>>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials)
    else {
        return;
    };
    for (root, &demo) in &roots {
        let bc = formats
            .as_ref()
            .is_some_and(|f| f.0.contains(CompressedImageFormats::BC));
        let screen = images.add(Image::new_target_texture(
            1280,
            720,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ));
        let display = commands
            .spawn((
                ChildOf(root),
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    ..default()
                },
                ImageNode::new(screen.clone()),
                RelativeCursorPosition::default(),
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ))
            .id();
        let home = match demo {
            Demo::City => Transform::from_xyz(0., 2., 12.).looking_at(Vec3::Y * 3., Vec3::Y),
            Demo::Hangar => Transform::from_xyz(0., 1.8, 7.),
            Demo::Bistro | Demo::Hotel => {
                Transform::from_xyz(5., 5., 12.).looking_at(Vec3::Y * 2., Vec3::Y)
            }
            Demo::Model => Transform::from_xyz(0., 2., 11.),
            _ => Transform::from_xyz(0., 3., 8.).looking_at(Vec3::NEG_Z * 2., Vec3::Y),
        };
        let camera = commands
            .spawn((
                ChildOf(root),
                Camera3d::default(),
                Camera {
                    order: -15,
                    clear_color: ClearColorConfig::Custom(Color::srgb(0.06, 0.12, 0.21)),
                    ..default()
                },
                RenderTarget::Image(screen.into()),
                STAGE,
                Msaa::Off,
                home,
            ))
            .id();
        commands.spawn((
            ChildOf(root),
            DirectionalLight::default(),
            Transform::from_xyz(5., 9., 4.).looking_at(Vec3::ZERO, Vec3::Y),
            STAGE,
        ));
        let sample = commands
            .spawn((ChildOf(root), Transform::default(), Visibility::default()))
            .id();
        let cube = meshes.add(Cuboid::default());
        let mut block = |position: Vec3, size: Vec3, material: &Handle<StandardMaterial>| {
            commands.spawn((
                ChildOf(sample),
                Mesh3d(cube.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(position).with_scale(size),
                STAGE,
            ));
        };
        if matches!(demo, Demo::City | Demo::Bistro | Demo::Hotel | Demo::Hangar) {
            architecture(demo, &mut materials, block);
            if matches!(demo, Demo::Bistro | Demo::Hangar) {
                for x in [-3., 3.] {
                    for z in [-5., -2., 1., 4.] {
                        commands.spawn((
                            ChildOf(sample),
                            PointLight {
                                color: Color::srgb(1., 0.64, 0.32),
                                intensity: 65_000.,
                                range: 6.,
                                ..default()
                            },
                            Transform::from_xyz(x, 2.5, z),
                            STAGE,
                        ));
                    }
                }
            }
        } else {
            for side in [-1., 1.] {
                let mut image = pattern(demo, side > 0.);
                if side > 0. && demo == Demo::Compression && bc {
                    compress_gradient(&mut image);
                }
                let texture = images.add(image);
                let surface = materials.add(StandardMaterial {
                    base_color_texture: Some(texture),
                    unlit: true,
                    ..default()
                });
                if demo == Demo::Model {
                    block(Vec3::new(side * 3., 2., 0.), Vec3::splat(5.), &surface);
                } else {
                    for row in 0..10 {
                        block(
                            Vec3::new(side * 2.55, 0., 3. - 5. * row as f32),
                            Vec3::new(5., 0.1, 5.),
                            &surface,
                        );
                    }
                }
            }
        }
        let path = demo.source().and_then(|key| std::env::var(key).ok());
        let status = match path.as_deref() {
            None => match demo.source() {
                Some(key) => {
                    format!("Procedural fallback • set {key} to an asset-relative .glb or .gltf")
                }
                None if demo == Demo::Compression && bc => "RGBA8 vs BC1 • 10 mip levels".into(),
                None if demo == Demo::Compression => "BC1 unavailable • RGB565 preview".into(),
                None => "512² → 1² • 10 mip levels".into(),
            },
            Some(path) if !local_scene(path) => "Procedural fallback • invalid asset path".into(),
            Some(_) if server.is_none() || files.is_none() => {
                "Procedural fallback • scene loader unavailable".into()
            }
            Some(_) => "Procedural fallback • loading local scene".into(),
        };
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
                Text::new(status.clone()),
                TextFont::from_font_size(15.),
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ))
            .id();
        commands.entity(camera).insert(Viewer {
            demo,
            screen: display,
            label,
            source: status,
            home,
            film: None,
            cinematic: demo == Demo::Hangar,
            progress: 0.,
            seconds: 0.,
            frames: 0,
            fps: 0.,
            benchmark: None,
            result: String::new(),
        });
        if let (Some(path), Some(server), Some(_)) =
            (path.filter(|p| local_scene(p)), &server, &files)
        {
            let file = server
                .load_builder()
                .with_settings(move |s: &mut GltfLoaderSettings| {
                    s.load_cameras = demo == Demo::Hangar;
                    s.load_lights = true;
                })
                .load(path);
            let mut scene = commands.spawn((
                ChildOf(root),
                External {
                    sample,
                    camera,
                    file,
                },
            ));
            scene.observe(scene_ready);
            if demo == Demo::Model {
                scene.observe(mip_materials);
            }
            if demo == Demo::Hangar {
                scene.observe(start_film);
            }
        }
    }
}

fn load_scenes(
    mut commands: Commands,
    scenes: Query<(Entity, &External), Without<WorldAssetRoot>>,
    mut viewers: Query<&mut Viewer>,
    server: Option<Res<AssetServer>>,
    files: Option<Res<Assets<Gltf>>>,
) {
    let (Some(server), Some(files)) = (server, files) else {
        return;
    };
    for (entity, external) in &scenes {
        let id = external.file.id();
        if server.is_loaded_with_dependencies(id) {
            if let Some(scene) = files.get(id).and_then(|file| file.scenes.first()) {
                commands
                    .entity(entity)
                    .insert(WorldAssetRoot(scene.clone()));
                continue;
            }
        } else if !server
            .get_load_states(id)
            .is_some_and(|(asset, deps, recursive)| {
                asset.is_failed() || deps.is_failed() || recursive.is_failed()
            })
        {
            continue;
        }
        if let Ok(mut viewer) = viewers.get_mut(external.camera) {
            viewer.source = "Procedural fallback • local scene failed to load".into();
        }
        commands.entity(entity).despawn();
    }
}

fn scene_ready(
    ready: On<WorldInstanceReady>,
    mut commands: Commands,
    scenes: Query<&External>,
    children: Query<&Children>,
    bounds: Query<Option<&Aabb>, With<Mesh3d>>,
    transforms: TransformHelper,
    lights: Query<(), Or<(With<PointLight>, With<SpotLight>, With<DirectionalLight>)>>,
    mut viewers: Query<&mut Viewer>,
) {
    let Ok(scene) = scenes.get(ready.entity) else {
        return;
    };
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut light_count = 0;
    let mut mesh_count = 0;
    for child in children.iter_descendants(ready.entity) {
        if lights.contains(child) {
            commands.entity(child).insert(STAGE);
            light_count += 1;
        }
        let Ok(aabb) = bounds.get(child) else {
            continue;
        };
        mesh_count += 1;
        commands.entity(child).insert(STAGE);
        let Some(aabb) = aabb else { continue };
        let Ok(global) = transforms.compute_global_transform(child) else {
            continue;
        };
        let affine = global.affine();
        let center: Vec3 = affine.transform_point3a(aabb.center).into();
        let radius: Vec3 = (affine.matrix3.abs() * aabb.half_extents).into();
        min = min.min(center - radius);
        max = max.max(center + radius);
    }
    let Ok(mut view) = viewers.get_mut(scene.camera) else {
        return;
    };
    let span = (max - min).length();
    if !span.is_finite() || span <= 0. {
        view.source = "Procedural fallback • no bounded meshes".into();
        commands.entity(ready.entity).despawn();
        return;
    }
    let scale = 14. / span;
    commands.entity(ready.entity).insert(
        Transform::from_translation(Vec3::Y * 2. - (min + max) * (0.5 * scale))
            .with_scale(Vec3::splat(scale)),
    );
    commands.entity(scene.sample).try_despawn();
    view.source = format!("Local glTF • {mesh_count} meshes • {light_count} lights");
}

fn start_film(
    ready: On<WorldInstanceReady>,
    mut commands: Commands,
    scenes: Query<&External>,
    children: Query<&Children>,
    mut cameras: Query<&mut Camera, Without<Viewer>>,
    mut viewers: Query<&mut Viewer>,
    mut players: Query<&mut AnimationPlayer>,
    files: Res<Assets<Gltf>>,
    mut graphs: Option<ResMut<Assets<AnimationGraph>>>,
) {
    let Ok(scene) = scenes.get(ready.entity) else {
        return;
    };
    let Ok(mut view) = viewers.get_mut(scene.camera) else {
        return;
    };
    let graph = files.get(&scene.file).and_then(|file| {
        let graphs = graphs.as_mut()?;
        let (graph, nodes) = AnimationGraph::from_clips(file.animations.iter().cloned());
        Some((graphs.add(graph), nodes))
    });
    for entity in children.iter_descendants(ready.entity) {
        if let Ok(mut camera) = cameras.get_mut(entity) {
            // Keep the animated node, but never let an imported camera render to the editor.
            camera.is_active = false;
            view.film.get_or_insert(entity);
        }
        if let Some((graph, clips)) = &graph {
            let Ok(mut player) = players.get_mut(entity) else {
                continue;
            };
            commands
                .entity(entity)
                .insert(AnimationGraphHandle(graph.clone()));
            for clip in clips {
                player.play(*clip).repeat();
            }
        }
    }
}

fn mip_materials(
    ready: On<WorldInstanceReady>,
    children: Query<&Children>,
    mut surfaces: Query<&mut MeshMaterial3d<StandardMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    // Never mutate glTF assets shared with another view. Reuse one private copy per source.
    let mut variants = HashMap::new();
    let mut textures = HashMap::new();
    for entity in children.iter_descendants(ready.entity) {
        let Ok(mut surface) = surfaces.get_mut(entity) else {
            continue;
        };
        let id = surface.0.id();
        let Some(original) = materials.get(id) else {
            continue;
        };
        let mut copy = original.clone();
        surface.0 = variants
            .entry(id)
            .or_insert_with(|| {
                for texture in [
                    &mut copy.base_color_texture,
                    &mut copy.emissive_texture,
                    &mut copy.normal_map_texture,
                    &mut copy.metallic_roughness_texture,
                    &mut copy.occlusion_texture,
                ]
                .into_iter()
                .flatten()
                {
                    *texture = textures
                        .entry(texture.id())
                        .or_insert_with(|| {
                            images
                                .get(texture.id())
                                .and_then(mip_chain)
                                .map(|image| images.add(image))
                                .unwrap_or_else(|| texture.clone())
                        })
                        .clone();
                }
                materials.add(copy)
            })
            .clone();
    }
}

fn mip_chain(image: &Image) -> Option<Image> {
    let desc = &image.texture_descriptor;
    if !matches!(
        desc.format,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    ) || desc.dimension != TextureDimension::D2
        || desc.size.depth_or_array_layers != 1
        || desc.mip_level_count != 1
    {
        return None;
    }
    let (mut w, mut h) = (desc.size.width as usize, desc.size.height as usize);
    if w == 0 || h == 0 || image.data.as_ref()?.len() != w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let mut output = image.clone();
    let data = output.data.as_mut()?;
    while w > 1 || h > 1 {
        let start = data.len() - w * h * 4;
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0u32; 4];
                let mut count = 0;
                for sy in y * h / nh..(y + 1) * h / nh {
                    for sx in x * w / nw..(x + 1) * w / nw {
                        let i = start + (sy * w + sx) * 4;
                        for c in 0..4 {
                            sum[c] += u32::from(data[i + c]);
                        }
                        count += 1;
                    }
                }
                data.extend(sum.map(|v| (v / count) as u8));
            }
        }
        w = nw;
        h = nh;
        output.texture_descriptor.mip_level_count += 1;
    }
    output.sampler.get_or_init_descriptor().mipmap_filter = ImageFilterMode::Linear;
    Some(output)
}

fn architecture(
    demo: Demo,
    materials: &mut Assets<StandardMaterial>,
    mut block: impl FnMut(Vec3, Vec3, &Handle<StandardMaterial>),
) {
    let ink = materials.add(Color::srgb(0.09, 0.15, 0.23));
    let glass = materials.add(Color::srgb(0.07, 0.55, 0.68));
    let chalk = materials.add(Color::srgb(0.98, 0.88, 0.67));
    let rust = materials.add(Color::srgb(0.85, 0.22, 0.09));
    let gold = materials.add(StandardMaterial {
        emissive: LinearRgba::rgb(2., 0.85, 0.18),
        ..default()
    });
    block(Vec3::NEG_Y * 0.25, Vec3::new(16., 0.5, 14.), &ink);
    match demo {
        Demo::City => {
            for i in 0..6 {
                for j in 0..5 {
                    let x = i as f32 * 2.6 - 6.5;
                    let z = j as f32 * 2.6 - 5.2;
                    let floors = 2 + (i * 7 + j * 5) % (9 - j);
                    let h = floors as f32 * 0.75;
                    block(Vec3::new(x, h / 2., z), Vec3::new(1.8, h, 1.8), &glass);
                    for level in 1..=floors {
                        let trim = if (level + i) % 4 == 0 { &gold } else { &chalk };
                        block(
                            Vec3::new(x, level as f32 * 0.75, z),
                            Vec3::new(1.9, 0.1, 1.9),
                            trim,
                        );
                    }
                }
            }
        }
        Demo::Bistro => {
            block(Vec3::new(0., 3., -4.), Vec3::new(14., 6., 3.), &chalk);
            for i in -4..=4 {
                let x = i as f32 * 1.5;
                block(Vec3::new(x, 1.5, -2.4), Vec3::new(1.3, 2.8, 0.25), &glass);
                block(
                    Vec3::new(x, 3.2, -1.),
                    Vec3::new(1.5, 0.4, 3.),
                    if i % 2 == 0 { &rust } else { &chalk },
                );
            }
            for x in [-5., -1.7, 1.7, 5.] {
                for z in [1., 4.] {
                    block(Vec3::new(x, 0.5, z), Vec3::new(0.2, 1., 0.2), &rust);
                    block(Vec3::new(x, 1., z), Vec3::new(1.5, 0.14, 1.5), &chalk);
                    for dx in [-1.1, 1.1] {
                        block(Vec3::new(x + dx, 0.3, z), Vec3::splat(0.6), &rust);
                    }
                }
            }
        }
        Demo::Hotel => {
            block(Vec3::new(1., 0., 3.), Vec3::new(10., 0.2, 5.), &glass);
            for level in 0..5 {
                let y = 0.8 + level as f32 * 1.6;
                let z = -2. - level as f32 * 0.75;
                block(Vec3::new(-1., y, z), Vec3::new(12., 1.6, 3.), &glass);
                block(Vec3::new(-1., y + 0.7, z), Vec3::new(13., 0.25, 4.), &chalk);
                for x in [-7., -4., -1., 2., 5.] {
                    block(Vec3::new(x, y, z + 1.6), Vec3::new(0.3, 1.6, 0.3), &chalk);
                }
            }
        }
        Demo::Hangar => {
            for z in [-6., -3., 0., 3., 6.] {
                for x in [-5., 5.] {
                    // The overhead beam starts at 5.75. Its front face
                    // must not share a plane with the top of this post.
                    block(Vec3::new(x, 2.875, z), Vec3::new(0.6, 5.75, 0.6), &rust);
                    block(Vec3::new(x, 4., z), Vec3::new(0.7, 2., 0.7), &gold);
                }
                block(Vec3::new(0., 6., z), Vec3::new(11., 0.5, 0.6), &ink);
            }
            for x in [-1.5, 1.5] {
                block(Vec3::new(x, 0., 0.), Vec3::new(0.1, 0.1, 14.), &gold);
            }
        }
        _ => unreachable!(),
    }
}

// Box filter linear RGBA texels into a complete, tightly packed mip chain.
fn pattern(demo: Demo, right: bool) -> Image {
    const SIZE: usize = 512;
    let mut data = Vec::with_capacity(SIZE * SIZE * 6);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let pixel = if demo == Demo::Compression {
                [(x / 2) as u8, (y / 2) as u8, 160, 255]
            } else if (x / 4 + y / 4) % 2 == 0 {
                [230, 180, 55, 255]
            } else {
                [3, 14, 40, 255]
            };
            data.extend_from_slice(&pixel);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: SIZE as u32,
            height: SIZE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::linear();
    if !right && demo != Demo::Compression {
        return image;
    }
    let mut image = mip_chain(&image).unwrap();
    let data = image.data.as_mut().unwrap();
    if demo == Demo::TestImage {
        let mut offset = SIZE * SIZE * 4;
        for level in 1..image.texture_descriptor.mip_level_count {
            let size = SIZE >> level;
            let end = offset + size * size * 4;
            let tint = (level as usize + 1) % 3;
            for texel in data[offset..end].chunks_exact_mut(4) {
                texel[..3].fill(15);
                texel[tint] = 230;
            }
            offset = end;
        }
    }
    if right && demo == Demo::Compression {
        for p in data.chunks_exact_mut(4) {
            let bits = ((p[0] as u16 >> 3) << 11) | ((p[1] as u16 >> 2) << 5) | (p[2] as u16 >> 3);
            p[0] = ((bits >> 11) * 255 / 31) as u8;
            p[1] = (((bits >> 5) & 63) * 255 / 63) as u8;
            p[2] = ((bits & 31) * 255 / 31) as u8;
        }
    }
    image
}

// BC1 endpoint fit for our monotone, opaque XY gradient. Each level, even 1²,
// occupies whole 4x4 blocks. Pad the last blocks by repeating their edge pixels.
fn compress_gradient(image: &mut Image) {
    let mut data = image.data.as_deref().unwrap();
    let mut blocks = Vec::new();
    let mut size = image.texture_descriptor.size.width as usize;
    for _ in 0..image.texture_descriptor.mip_level_count {
        for y in (0..size).step_by(4) {
            for x in (0..size).step_by(4) {
                let rgb565 = |delta: usize| {
                    let i = ((y + delta).min(size - 1) * size + (x + delta).min(size - 1)) * 4;
                    ((u16::from(data[i]) >> 3) << 11)
                        | ((u16::from(data[i + 1]) >> 2) << 5)
                        | (u16::from(data[i + 2]) >> 3)
                };
                let (lo, hi) = (rgb565(0), rgb565(3));
                blocks.extend(hi.to_le_bytes());
                blocks.extend(lo.to_le_bytes());
                // Diagonal ramp from endpoint 1 to 0 via the two interpolants.
                blocks.extend(if lo == hi {
                    [0; 4]
                } else {
                    [0xf5, 0xbd, 0x2f, 0x0b]
                });
            }
        }
        data = &data[size * size * 4..];
        size = (size / 2).max(1);
    }
    image.texture_descriptor.format = TextureFormat::Bc1RgbaUnorm;
    image.data = Some(blocks);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_asset_paths() {
        assert!(local_scene("Models/Hotel lobby.glb"));
        assert!(local_scene("City.gltf"));
        for path in [
            "../city.glb",
            "model/../city.glb",
            "/city.glb",
            "https://example.org/city.glb",
            "C:\\city.glb",
            "city.glb#Scene1",
            "%2e%2e/city.glb",
        ] {
            assert!(!local_scene(path), "{path}");
        }
    }

    #[test]
    fn mip_chain_ends_at_one_averaged_texel() {
        let image = pattern(Demo::Mips, true);
        let count = image.texture_descriptor.mip_level_count;
        let width = image.texture_descriptor.size.width;
        assert_eq!(count, width.ilog2() + 1);
        let bytes = image.data.unwrap();
        let texels = (0..count).map(|level| (width >> level).pow(2)).sum::<u32>();
        assert_eq!(bytes.len(), texels as usize * 4);
        assert_eq!(bytes.last_chunk::<4>(), Some(&[116, 97, 47, 255]));
    }

    #[test]
    fn model_mips_keep_odd_edges_and_leave_source_untouched() {
        let image = Image::new(
            Extent3d {
                width: 3,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![0, 0, 0, 255, 30, 0, 0, 255, 60, 0, 0, 255],
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::default(),
        );
        let filtered = mip_chain(&image).unwrap();
        assert_eq!(filtered.texture_descriptor.mip_level_count, 2);
        assert_eq!(image.texture_descriptor.mip_level_count, 1);
        assert_eq!(image.data.unwrap().len(), 12);
        assert!(mip_chain(&filtered).is_none());
        assert_eq!(&filtered.data.unwrap()[12..], &[30, 0, 0, 255]);
    }

    #[test]
    fn compressed_levels_include_sub_block_mips() {
        let mut image = pattern(Demo::Compression, true);
        compress_gradient(&mut image);
        let desc = &image.texture_descriptor;
        assert_eq!(desc.format, TextureFormat::Bc1RgbaUnorm);
        let blocks: u32 = (0..desc.mip_level_count)
            .map(|level| (desc.size.width >> level).div_ceil(4).pow(2))
            .sum();
        assert_eq!(image.data.unwrap().len(), blocks as usize * 8);
    }

    #[test]
    fn tour_loops_and_benchmark_visits_each_pose_then_stops() {
        let home = Transform::from_xyz(0., 1.8, 7.);
        assert!(tour(home, 1.)
            .translation
            .abs_diff_eq(home.translation, 1e-5));
        assert!(tour(home, 0.5).translation.z < home.translation.z);
        let mut bench = Benchmark::new(0.05);
        let mut seen = [false; 3];
        for _ in 0..bench.step * 3 {
            if let Some(index) = bench.advance(0.05) {
                seen[index] = true;
            }
        }
        assert_eq!(seen, [true; 3]);
        assert_eq!(bench.advance(0.05), None);
    }
}
