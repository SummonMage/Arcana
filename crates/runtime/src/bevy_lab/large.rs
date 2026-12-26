//! The named scenes are optional local assets, not bundled replicas. Keep an
//! original sample visible until the user's first glTF scene is ready.
use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, primitives::Aabb, visibility::RenderLayers},
    gltf::GltfLoaderSettings,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    transform::helper::TransformHelper,
    ui::FocusPolicy,
    world_serialization::WorldInstanceReady,
};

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
    label: Entity,
    override_material: Option<Handle<StandardMaterial>>,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (setup, failed_loads));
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
fn local_scene(path: &str) -> bool {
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
    worlds: Option<Res<Assets<WorldAsset>>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials)
    else {
        return;
    };
    for (root, &demo) in &roots {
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
        let eye = if demo.source().is_some() {
            Transform::from_xyz(11., 10., 17.).looking_at(Vec3::Y * 2., Vec3::Y)
        } else {
            Transform::from_xyz(0., 3., 8.).looking_at(Vec3::NEG_Z * 2., Vec3::Y)
        };
        commands.spawn((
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
            eye,
        ));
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
        let mut override_material = None;
        if matches!(demo, Demo::City | Demo::Bistro | Demo::Hotel | Demo::Hangar) {
            architecture(demo, &mut materials, block);
        } else {
            for side in [-1., 1.] {
                let texture = images.add(pattern(demo, side > 0.));
                let surface = materials.add(StandardMaterial {
                    base_color_texture: Some(texture),
                    unlit: true,
                    ..default()
                });
                if demo == Demo::Model {
                    block(Vec3::new(side * 3., 2., 0.), Vec3::splat(5.), &surface);
                    override_material = Some(surface);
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
        let Some(key) = demo.source() else { continue };
        let path = std::env::var(key).ok();
        let status = match path.as_deref() {
            None => format!("Procedural fallback • set {key} to an asset-relative .glb or .gltf"),
            Some(path) if !local_scene(path) => "Procedural fallback • invalid asset path".into(),
            Some(_) if server.is_none() || worlds.is_none() => {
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
                Text::new(status),
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ))
            .id();
        if let (Some(path), Some(server), Some(_)) =
            (path.filter(|p| local_scene(p)), &server, &worlds)
        {
            let scene = server
                .load_builder()
                .with_settings(|s: &mut GltfLoaderSettings| {
                    s.load_cameras = false;
                    s.load_lights = false;
                })
                .load(GltfAssetLabel::Scene(0).from_asset(path));
            commands
                .spawn((
                    ChildOf(root),
                    WorldAssetRoot(scene),
                    External {
                        sample,
                        label,
                        override_material,
                    },
                ))
                .observe(scene_ready);
        }
    }
}

fn failed_loads(
    mut commands: Commands,
    scenes: Query<(Entity, &WorldAssetRoot, &External)>,
    server: Option<Res<AssetServer>>,
) {
    let Some(server) = server else { return };
    for (entity, scene, external) in &scenes {
        if server
            .get_load_states(scene.0.id())
            .is_some_and(|(asset, deps, recursive)| {
                asset.is_failed() || deps.is_failed() || recursive.is_failed()
            })
        {
            commands
                .entity(external.sample)
                .insert(Visibility::Inherited);
            commands.entity(external.label).insert(Text::new(
                "Procedural fallback • local scene failed to load",
            ));
            commands.entity(entity).despawn();
        }
    }
}

fn scene_ready(
    ready: On<WorldInstanceReady>,
    mut commands: Commands,
    scenes: Query<&External>,
    children: Query<&Children>,
    bounds: Query<&Aabb, With<Mesh3d>>,
    transforms: TransformHelper,
) {
    let Ok(scene) = scenes.get(ready.entity) else {
        return;
    };
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for child in children.iter_descendants(ready.entity) {
        let Ok(aabb) = bounds.get(child) else {
            continue;
        };
        commands.entity(child).insert(STAGE);
        if let Some(material) = &scene.override_material {
            commands
                .entity(child)
                .insert(MeshMaterial3d(material.clone()));
        }
        let Ok(global) = transforms.compute_global_transform(child) else {
            continue;
        };
        let affine = global.affine();
        let center: Vec3 = affine.transform_point3a(aabb.center).into();
        let radius: Vec3 = (affine.matrix3.abs() * aabb.half_extents).into();
        min = min.min(center - radius);
        max = max.max(center + radius);
    }
    let span = (max - min).length();
    if !span.is_finite() || span <= 0. {
        commands.entity(scene.sample).insert(Visibility::Inherited);
        commands
            .entity(scene.label)
            .insert(Text::new("Procedural fallback • no bounded meshes"));
        commands.entity(ready.entity).despawn();
        return;
    }
    let scale = 14. / span;
    commands.entity(ready.entity).insert(
        Transform::from_translation(Vec3::Y * 2. - (min + max) * (0.5 * scale))
            .with_scale(Vec3::splat(scale)),
    );
    commands.entity(scene.sample).insert(Visibility::Hidden);
    commands
        .entity(scene.label)
        .insert(Text::new("Local glTF • scene 0"));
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
                    block(Vec3::new(x, 3., z), Vec3::new(0.6, 6., 0.6), &rust);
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
    let data = image.data.as_mut().unwrap();
    let mut size = SIZE;
    while size > 1 {
        let start = data.len() - size * size * 4;
        for y in (0..size).step_by(2) {
            for x in (0..size).step_by(2) {
                for channel in 0..4 {
                    let i = start + (y * size + x) * 4 + channel;
                    let j = i + size * 4;
                    let sum = [data[i], data[i + 4], data[j], data[j + 4]]
                        .into_iter()
                        .map(u16::from)
                        .sum::<u16>();
                    data.push((sum / 4) as u8);
                }
            }
        }
        image.texture_descriptor.mip_level_count += 1;
        size /= 2;
        if demo == Demo::TestImage {
            let offset = data.len() - size * size * 4;
            let tint = image.texture_descriptor.mip_level_count as usize % 3;
            for texel in data[offset..].chunks_exact_mut(4) {
                texel[..3].fill(15);
                texel[tint] = 230;
            }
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
}
