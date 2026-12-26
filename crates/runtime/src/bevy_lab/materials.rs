//! Self-contained 3D studies. Textures are generated locally, including the
//! linear data maps, so these also work outside the Bevy examples checkout.
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::{RenderLayers, VisibilityRange},
    core_pipeline::prepass::{DepthPrepass, NormalPrepass},
    input::mouse::{AccumulatedMouseScroll, MouseScrollPixelsPerLine},
    light::{ClusteredDecal, SpotLightTexture},
    mesh::{Indices, VertexAttributeValues},
    pbr::{decal::{ForwardDecal, ForwardDecalMaterial, ForwardDecalMaterialExt}, ExtendedMaterial},
    prelude::*,
    render::render_resource::{Extent3d, PrimitiveTopology, TextureDimension, TextureFormat},
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

#[derive(Clone, Copy, PartialEq)]
enum Demo {
    Custom,
    Billboard,
    Forward,
    Parallax,
    Texture,
    Vertex,
    Range,
    Anisotropy,
    Clustered,
    Maps,
    Light,
}

#[derive(Component)]
enum Motion {
    Spin,
    Card(f32),
    KeyLight,
    Projector(f32),
    Gobo,
}

#[derive(Component)]
struct Stage(Entity);

#[derive(Component)]
struct AtlasCube;

#[derive(Component)]
struct ParallaxCube;

#[derive(Component)]
struct RangeStage {
    distance: f32,
    angle: f32,
    added: Option<AddedPrepasses>,
}

struct AddedPrepasses {
    camera: Entity,
    depth: bool,
    normal: bool,
}

impl AddedPrepasses {
    fn release(self, commands: &mut Commands) {
        if self.depth { commands.entity(self.camera).try_remove::<DepthPrepass>(); }
        if self.normal { commands.entity(self.camera).try_remove::<NormalPrepass>(); }
    }
}

fn release_prepasses(on: On<Remove<RangeStage>>, mut stages: Query<&mut RangeStage>, mut commands: Commands) {
    let Ok(mut stage) = stages.get_mut(on.entity) else { return };
    if let Some(added) = stage.added.take() {
        added.release(&mut commands);
    }
}

#[derive(Component, Clone, Copy, PartialEq)]
enum Detail { High, Low }

impl Detail {
    fn range(self, only: Option<Self>) -> VisibilityRange {
        let (start_margin, end_margin) = match only {
            Some(detail) if detail != self => (0.0..0.0, 0.0..0.0),
            Some(_) => (0.0..0.0, 8.0..9.0),
            None if self == Self::High => (0.0..0.0, 5.8..6.6),
            None => (5.8..6.6, 8.0..9.0),
        };
        VisibilityRange { start_margin, end_margin, use_aabb: false }
    }
}

const BRUSH_LIGHT: usize = 64;

#[derive(Component)]
struct BrushLight;

#[derive(Component)]
struct Brushed;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (animate, atlas_controls, parallax_controls, range_controls, brush_controls));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "generate_custom_mesh" => Demo::Custom,
        "billboard" => Demo::Billboard,
        "decal" => Demo::Forward,
        "parallax_mapping" => Demo::Parallax,
        "texture" => Demo::Texture,
        "vertex_colors" => Demo::Vertex,
        "visibility_range" => Demo::Range,
        "anisotropy" => Demo::Anisotropy,
        "clustered_decals" => Demo::Clustered,
        "clustered_decal_maps" => Demo::Maps,
        "light_textures" => Demo::Light,
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        let Some(&UiTargetCamera(camera)) = world.get::<UiTargetCamera>(root) else {
            return;
        };
        let Some(&view) = world.get::<Transform>(camera) else {
            return;
        };
        if !world.contains_resource::<Assets<Mesh>>()
            || !world.contains_resource::<Assets<StandardMaterial>>()
            || !world.contains_resource::<Assets<Image>>()
        {
            return;
        }
        let mut pose = Transform::from_translation(view.translation + view.rotation * Vec3::NEG_Z * 6.)
            .with_rotation(view.rotation);
        // Frame the cube from the diagonal even when its local rotation is reset.
        if demo == Demo::Custom {
            pose.rotation *= Transform::from_translation(Vec3::ONE)
                .looking_at(Vec3::ZERO, Vec3::Y).rotation.inverse();
        }
        let stage = world.spawn((Stage(camera), pose, Visibility::default(), ChildOf(root))).id();
        if demo != Demo::Light {
            let light = world.spawn((
                PointLight { intensity: 110_000., range: 14., ..default() },
                if demo == Demo::Custom {
                    Transform::from_translation(Vec3::splat(3.5))
                } else {
                    Transform::from_xyz(-2., 2.5, 3.5)
                },
                ChildOf(stage),
            )).id();
            if demo == Demo::Anisotropy {
                world.entity_mut(light).insert((Motion::KeyLight, BrushLight, RenderLayers::from_layers(&[BRUSH_LIGHT])));
            }
        }
        match demo {
            Demo::Custom | Demo::Vertex | Demo::Parallax => cube(world, stage, demo),
            Demo::Billboard | Demo::Texture => cards(world, stage, demo),
            Demo::Range | Demo::Anisotropy => compare(world, stage, demo),
            _ => project(world, stage, camera, demo),
        }
    });
    true
}

fn object(
    world: &mut World,
    stage: Entity,
    mesh: impl Into<Mesh>,
    material: impl Into<StandardMaterial>,
    transform: Transform,
) -> Entity {
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(material);
    world.spawn((Mesh3d(mesh), MeshMaterial3d(material), transform, ChildOf(stage))).id()
}

fn paint(world: &mut World, srgb: bool, pixel: impl Fn(Vec2) -> [u8; 4]) -> Handle<Image> {
    const N: u32 = 256;
    let mut data = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let p = (Vec2::new(x as f32, y as f32) + 0.5) * (2. / N as f32) - 1.;
            data.extend(pixel(p));
        }
    }
    world.resource_mut::<Assets<Image>>().add(Image::new(
        Extent3d { width: N, height: N, ..default() },
        TextureDimension::D2,
        data,
        if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm },
        RenderAssetUsages::default(),
    ))
}

fn seal(p: Vec2) -> [u8; 4] {
    let r = p.length();
    if r > 0.94 {
        [0; 4]
    } else if r > 0.85 || (0.67..0.71).contains(&r) {
        [255, 178, 58, 255]
    } else if p.abs().dot(Vec2::new(1.4, 1.)) < 0.59 {
        [238, 255, 238, 255]
    } else {
        [18, 134, 170, 255]
    }
}

// A repeating beveled tile. The normal and depth maps describe the same edges.
fn depth(p: Vec2) -> f32 {
    let q = (p + 1.) * 3.;
    (((q - q.floor() - 0.5).abs().max_element() - 0.36) * 9.).clamp(0., 1.)
}

fn normals(world: &mut World) -> Handle<Image> {
    paint(world, false, |p| {
        let dx = Vec2::X / 128.;
        let dy = Vec2::Y / 128.;
        let n = Vec3::new(
            depth(p + dx) - depth(p - dx),
            depth(p - dy) - depth(p + dy),
            0.5,
        ).normalize();
        let rgb = (n + 1.) * 127.5;
        [rgb.x as u8, rgb.y as u8, rgb.z as u8, 255]
    })
}

fn indexed_cube() -> Mesh {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uv = Vec::new();
    let mut indices = Vec::new();
    for n in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y, Vec3::NEG_Z] {
        let up = if n.y == 0. { Vec3::Y } else { Vec3::Z };
        let right = up.cross(n);
        let i = positions.len() as u32;
        for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            positions.push((n + right * x + up * y).to_array());
            normals.push(n.to_array());
            uv.push([(x + 1.) * 0.5, (1. - y) * 0.25]);
        }
        indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(indices))
}

fn cube(world: &mut World, stage: Entity, demo: Demo) {
    let mut mesh = Mesh::from(Cuboid::new(2.3, 2.3, 2.3));
    let mut mat = StandardMaterial::default();
    match demo {
        Demo::Custom => {
            mesh = indexed_cube();
            mat.base_color_texture = Some(paint(world, true, |p| {
                let q = Vec2::new(p.x, 2. * p.y.abs() - 1.);
                match (p.y > 0., q.length() < 0.65) {
                    (true, true) => [255, 198, 41, 255],
                    (true, false) => [137, 44, 75, 255],
                    (false, true) => [47, 231, 199, 255],
                    _ => [25, 59, 124, 255],
                }
            }));
        }
        Demo::Vertex => {
            if let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
                let colors: Vec<_> = points.iter().map(|p| {
                    let rgb = Vec3::from(*p) / 2.3 + 0.5;
                    rgb.extend(1.).to_array()
                }).collect();
                mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
            }
        }
        _ => {
            mesh = mesh.with_generated_tangents().expect("cuboid has positions, normals and UVs");
            mat.base_color_texture = Some(paint(world, true, |p| {
                if depth(p) > 0.9 { [15, 34, 53, 255] } else { [59, 184, 180, 255] }
            }));
            mat.normal_map_texture = Some(normals(world));
            mat.depth_map = Some(paint(world, false, |p| [(255. * depth(p)) as u8; 4]));
            mat.parallax_depth_scale = 0.09;
            mat.max_parallax_layer_count = 32.;
            mat.parallax_mapping_method = ParallaxMappingMethod::Relief { max_steps: 4 };
        }
    }
    let id = object(world, stage, mesh, mat, Transform::default());
    if demo == Demo::Custom {
        world.entity_mut(id).insert(AtlasCube);
    } else {
        world.entity_mut(id).insert(Motion::Spin);
        if demo == Demo::Parallax {
            world.entity_mut(id).insert(ParallaxCube);
        }
    }
}

fn cards(world: &mut World, stage: Entity, demo: Demo) {
    let image = paint(world, true, seal);
    if demo == Demo::Billboard {
        object(world, stage, Cuboid::new(4.5, 0.85, 0.2), Color::srgb(0.24, 0.34, 0.46),
            Transform::from_xyz(0., -0.45, 0.));
    }
    for (i, color) in [Color::srgb(1., 0.25, 0.25), Color::WHITE, Color::srgb(0.3, 0.5, 1.)]
        .into_iter().enumerate()
    {
        let side = i as f32 - 1.;
        let id = object(world, stage, Rectangle::new(1.85, 1.85), StandardMaterial {
            base_color_texture: Some(image.clone()),
            base_color: color,
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        }, Transform::from_xyz(side * 1.7, 0., -side.abs() * 0.6)
            .with_rotation(Quat::from_rotation_y(-side * 0.37)));
        if demo == Demo::Billboard {
            world.entity_mut(id).insert(Motion::Card(i as f32 * TAU / 3.));
        }
    }
}

fn compare(world: &mut World, stage: Entity, demo: Demo) {
    if demo == Demo::Anisotropy {
        world.spawn((
            DirectionalLight { illuminance: 9_000., ..default() },
            Transform::from_xyz(2., 2., 3.).looking_at(Vec3::ZERO, Vec3::Y),
            Visibility::Hidden, BrushLight, Motion::KeyLight,
            RenderLayers::from_layers(&[BRUSH_LIGHT]), ChildOf(stage),
        ));
        for side in [-1., 1.] {
            let mesh = Sphere::new(1.12).mesh().uv(64, 32)
                .with_generated_tangents().expect("UV sphere has normals and texture coordinates");
            let id = object(world, stage, mesh, StandardMaterial {
                base_color: Color::srgb(0.94, 0.61, 0.34),
                metallic: 0.78,
                perceptual_roughness: 0.33,
                anisotropy_strength: if side < 0. { 0. } else { 0.95 },
                anisotropy_rotation: PI / 4.,
                ..default()
            }, Transform::from_xyz(side * 1.24, 0., 0.));
            world.entity_mut(id).insert(RenderLayers::default().with(BRUSH_LIGHT));
            if side > 0. {
                world.entity_mut(id).insert(Brushed);
            }
        }
    } else {
        world.entity_mut(stage).insert(RangeStage {
            distance: 6., angle: 0., added: None,
        }).observe(release_prepasses);
        for i in 0..3 {
            let pose = Transform::from_xyz((i as f32 - 1.) * 1.64, 0., 0.);
            let near = object(world, stage, Sphere::new(0.72), Color::srgb(1., 0.65, 0.12), pose);
            let far = object(world, stage, Cuboid::new(1.1, 1.1, 1.1), Color::srgb(0.1, 0.58, 1.), pose);
            for (id, detail) in [(near, Detail::High), (far, Detail::Low)] {
                world.entity_mut(id).insert((detail, detail.range(None)));
            }
        }
    }
}

fn project(world: &mut World, stage: Entity, camera: Entity, demo: Demo) {
    for i in -3..=3 {
        let z = if i % 2 == 0 { 0.08 } else { -0.08 };
        object(world, stage, Cuboid::new(0.83, 3.5, 0.4), Color::srgb(0.54, 0.61, 0.69),
            Transform::from_xyz(i as f32 * 0.85, 0., z - 0.2));
    }
    if demo == Demo::Light {
        let image = paint(world, false, |p| {
            if p.length() < 0.9 && p.x.abs() > 0.05 && p.y.abs() > 0.05 { [255; 4] } else { [0; 4] }
        });
        world.spawn((
            SpotLight {
                color: Color::srgb(1., 0.75, 0.38),
                intensity: 200_000.,
                inner_angle: 0.47,
                outer_angle: 0.54,
                ..default()
            },
            SpotLightTexture { image },
            Transform::from_xyz(0., 0., 3.),
            Motion::Gobo,
            ChildOf(stage),
        ));
        return;
    }

    let image = paint(world, true, seal);
    if demo == Demo::Forward {
        // ForwardDecal's mesh hook depends on the forward decal render plugin.
        let Some(mut materials) = world.get_resource_mut::<Assets<ForwardDecalMaterial<StandardMaterial>>>() else {
            return;
        };
        let material = materials.add(ExtendedMaterial {
            base: StandardMaterial {
                base_color_texture: Some(image),
                alpha_mode: AlphaMode::Blend,
                ..default()
            },
            extension: ForwardDecalMaterialExt::default(),
        });
        if world.get::<DepthPrepass>(camera).is_none() {
            world.entity_mut(camera).insert(DepthPrepass);
            world.entity_mut(stage).observe(move |_: On<Remove<Stage>>, mut commands: Commands| {
                commands.entity(camera).try_remove::<DepthPrepass>();
            });
        }
        world.spawn((
            ForwardDecal,
            MeshMaterial3d(material),
            Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)).with_scale(Vec3::splat(2.45)),
            Motion::Projector(0.),
            ChildOf(stage),
        ));
    } else {
        let mut decal = ClusteredDecal { base_color_texture: Some(image), ..default() };
        if demo == Demo::Maps {
            decal.normal_map_texture = Some(normals(world));
            decal.metallic_roughness_texture = Some(paint(world, false, |p| {
                if p.length() > 0.7 { [0, 55, 224, 255] } else { [0, 185, 0, 255] }
            }));
            decal.emissive_texture = Some(paint(world, true, |p| {
                if seal(p)[0] == 238 { [85, 255, 242, 255] } else { [0, 0, 0, 255] }
            }));
        } else {
            world.spawn((
                decal.clone(),
                Transform::from_scale(Vec3::splat(1.7)),
                Motion::Projector(PI),
                ChildOf(stage),
            ));
        }
        world.spawn((
            decal,
            Transform::from_scale(Vec3::splat(2.45)),
            Motion::Projector(0.),
            ChildOf(stage),
        ));
    }
}

fn animate(
    time: Option<Res<Time>>,
    stages: Query<(&Stage, &Transform), Without<Motion>>,
    cameras: Query<&Transform, (With<Camera3d>, Without<Motion>)>,
    mut actors: Query<(&Motion, &ChildOf, &mut Transform)>,
) {
    let t = time.map_or(0., |time| time.elapsed_secs());
    for (motion, parent, mut pose) in &mut actors {
        match *motion {
            Motion::Spin => pose.rotation = Quat::from_euler(EulerRot::XYZ, 0.36, t * 0.43 + 0.55, 0.1),
            Motion::Card(phase) => {
                let Ok((stage, origin)) = stages.get(parent.parent()) else { continue };
                let Ok(view) = cameras.get(stage.0) else { continue };
                let a = t * 0.63 + phase;
                pose.translation = Vec3::new(2. * a.cos(), 0.3 * a.sin(), 1.3 * a.sin());
                let inverse = origin.rotation.inverse();
                let eye = inverse * (view.translation - origin.translation);
                // Rectangle's face is +Z, opposite Transform::forward().
                let away = pose.translation - eye;
                pose.look_to(away, inverse * view.rotation * Vec3::Y);
            }
            Motion::KeyLight => {
                pose.translation = Vec3::new(3. * t.cos(), 4., 3. * t.sin());
                pose.look_at(Vec3::ZERO, Vec3::Y);
            }
            Motion::Projector(phase) => {
                pose.translation.x = 1.38 * (t * 0.73 + phase).cos();
                pose.translation.y = 0.43 * (t * 0.73 + phase).sin();
            }
            Motion::Gobo => pose.rotation = Quat::from_rotation_z(t * 0.38),
        }
    }
}

fn brush_controls(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    mut lights: Query<&mut Visibility, With<BrushLight>>,
    brushed: Query<&MeshMaterial3d<StandardMaterial>, With<Brushed>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(keys) = keys else { return };
    if blocked.is_some_and(|b| b.0) { return }
    if keys.just_pressed(KeyCode::Space) {
        for mut light in &mut lights { light.toggle_inherited_hidden(); }
    }
    if keys.any_just_pressed([KeyCode::Enter, KeyCode::KeyQ]) {
        let Some(materials) = materials.as_mut() else { return };
        for handle in &brushed {
            if let Some(mut mat) = materials.get_mut(&handle.0) {
                if keys.just_pressed(KeyCode::Enter) {
                    mat.anisotropy_strength = if mat.anisotropy_strength > 0. { 0. } else { 0.95 };
                }
                if keys.just_pressed(KeyCode::KeyQ) {
                    mat.anisotropy_rotation = (mat.anisotropy_rotation + TAU / 4.) % TAU;
                }
            }
        }
    }
}

fn range_controls(
    mut commands: Commands,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    time: Option<Res<Time>>,
    scroll: Option<Res<AccumulatedMouseScroll>>,
    conversion: Option<Res<MouseScrollPixelsPerLine>>,
    mut stages: Query<(&Stage, &mut RangeStage, &mut Transform)>,
    views: Query<(&Transform, Has<DepthPrepass>, Has<NormalPrepass>), (With<Camera3d>, Without<RangeStage>)>,
    mut ranges: Query<(&Detail, &mut VisibilityRange)>,
) {
    let Some(keys) = keys else { return };
    if blocked.is_some_and(|b| b.0) || stages.is_empty() { return }
    let mode = if keys.any_just_pressed([KeyCode::Digit1, KeyCode::Numpad1]) {
        Some(None)
    } else if keys.any_just_pressed([KeyCode::Digit2, KeyCode::Numpad2]) {
        Some(Some(Detail::High))
    } else if keys.any_just_pressed([KeyCode::Digit3, KeyCode::Numpad3]) {
        Some(Some(Detail::Low))
    } else { None };
    if let Some(only) = mode {
        for (detail, mut range) in &mut ranges { *range = detail.range(only); }
    }
    let dt = time.map_or(0., |time| time.delta_secs());
    let wheel = scroll.map_or(0., |s| s.to_lines(conversion.as_deref().unwrap_or(&default())).delta.y);
    let axis = |plus, minus| keys.any_pressed(plus) as i8 as f32 - keys.any_pressed(minus) as i8 as f32;
    let zoom = axis([KeyCode::KeyS, KeyCode::ArrowDown], [KeyCode::KeyW, KeyCode::ArrowUp]);
    let pan = axis([KeyCode::KeyD, KeyCode::ArrowRight], [KeyCode::KeyA, KeyCode::ArrowLeft]);
    for (stage, mut state, mut pose) in &mut stages {
        let Ok((view, depth, normal)) = views.get(stage.0) else { continue };
        // Move the comparison stage relative to the host view, not the host camera.
        state.distance = (state.distance + 3. * dt * zoom - 0.25 * wheel).clamp(2., 10.);
        state.angle += 0.6 * dt * pan;
        pose.translation = view.translation + view.rotation * Vec3::NEG_Z * state.distance;
        pose.rotation = view.rotation * Quat::from_rotation_y(-state.angle);
        if keys.just_pressed(KeyCode::Space) {
            if let Some(added) = state.added.take() {
                added.release(&mut commands);
            } else {
                if !depth { commands.entity(stage.0).insert(DepthPrepass); }
                if !normal { commands.entity(stage.0).insert(NormalPrepass); }
                state.added = Some(AddedPrepasses { camera: stage.0, depth: !depth, normal: !normal });
            }
        }
    }
}

fn atlas_controls(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    time: Option<Res<Time>>,
    mut cubes: Query<(&Mesh3d, &mut Transform), With<AtlasCube>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
) {
    let Some(keys) = keys else { return };
    if blocked.is_some_and(|b| b.0) { return }
    let angle = time.map_or(0., |time| time.delta_secs() / 1.2);
    for (mesh, mut pose) in &mut cubes {
        if keys.pressed(KeyCode::KeyX) { pose.rotate_x(angle); }
        if keys.pressed(KeyCode::KeyY) { pose.rotate_y(angle); }
        if keys.pressed(KeyCode::KeyZ) { pose.rotate_z(angle); }
        if keys.pressed(KeyCode::KeyR) { pose.rotation = Quat::IDENTITY; }
        if !keys.just_pressed(KeyCode::Space) { continue }
        let Some(meshes) = meshes.as_mut() else { continue };
        let Some(mut mesh) = meshes.get_mut(&mesh.0) else { continue };
        if let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
            for uv in uvs {
                uv[1] = 1. - uv[1];
            }
        }
    }
}

fn parallax_controls(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    cubes: Query<&MeshMaterial3d<StandardMaterial>, With<ParallaxCube>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    use KeyCode::{Digit1, Digit2, Digit3, Digit4, Space};
    use ParallaxMappingMethod::{Occlusion, Relief};
    let (Some(keys), Some(mut materials)) = (keys, materials) else { return };
    if blocked.is_some_and(|b| b.0) || !keys.any_just_pressed([Digit1, Digit2, Digit3, Digit4, Space]) {
        return;
    }
    for handle in &cubes {
        let Some(mut mat) = materials.get_mut(&handle.0) else { continue };
        if keys.just_pressed(Digit1) {
            mat.parallax_depth_scale = (mat.parallax_depth_scale - 0.03).max(0.);
        } else if keys.just_pressed(Digit2) {
            mat.parallax_depth_scale = (mat.parallax_depth_scale + 0.03).min(0.3);
        }
        if keys.just_pressed(Digit3) {
            mat.max_parallax_layer_count = (mat.max_parallax_layer_count * 0.5).max(1.);
        } else if keys.just_pressed(Digit4) {
            mat.max_parallax_layer_count = (mat.max_parallax_layer_count * 2.).min(256.);
        }
        if keys.just_pressed(Space) {
            mat.parallax_mapping_method = match mat.parallax_mapping_method {
                Occlusion => Relief { max_steps: 2 },
                Relief { max_steps: 2 } => Relief { max_steps: 4 },
                Relief { max_steps: 4 } => Relief { max_steps: 8 },
                Relief { .. } => Occlusion,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> (World, Entity) {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        let camera = world.spawn(Camera3d::default()).id();
        let root = world.spawn((Node::default(), Transform::default(), UiTargetCamera(camera))).id();
        (world, root)
    }

    #[test]
    fn range_moves_stage_selects_detail_and_releases_only_added_prepasses() {
        use crate::bevy_controls::ControlsBlocked;
        let (mut world, root) = scene();
        let camera = world.get::<UiTargetCamera>(root).unwrap().0;
        world.entity_mut(camera).insert(DepthPrepass);
        assert!(spawn("visibility_range", root, &mut world.commands()));
        world.flush();
        let mut schedule = Schedule::default();
        schedule.add_systems(range_controls);
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_millis(100));
        world.insert_resource(time);
        for (blocked, key, only) in [
            (true, KeyCode::Digit2, None),
            (false, KeyCode::Digit2, Some(Detail::High)),
            (false, KeyCode::Numpad3, Some(Detail::Low)),
            (false, KeyCode::Digit1, None),
        ] {
            let mut keys = ButtonInput::default();
            for k in [key, KeyCode::Space, KeyCode::ArrowUp, KeyCode::KeyA] { keys.press(k); }
            world.insert_resource(keys);
            world.insert_resource(ControlsBlocked(blocked));
            schedule.run(&mut world);
            let stage = world.query::<&RangeStage>().single(&world).unwrap();
            assert_eq!(stage.distance < 6. && stage.angle != 0., !blocked);
            assert_eq!(world.get::<NormalPrepass>(camera).is_some(), !blocked && only != Some(Detail::Low));
            for (detail, range) in world.query::<(&Detail, &VisibilityRange)>().iter(&world) {
                assert_eq!(range.end_margin, detail.range(only).end_margin);
                assert_eq!(range.start_margin, detail.range(only).start_margin);
            }
        }
        world.despawn(root);
        world.flush();
        assert!(world.get::<DepthPrepass>(camera).is_some());
        assert!(world.get::<NormalPrepass>(camera).is_none());
        assert_eq!(world.get::<Transform>(camera).unwrap().translation, Vec3::ZERO);
    }

    #[test]
    fn brush_keys_are_gated_and_leave_host_light_alone() {
        use crate::bevy_controls::ControlsBlocked;
        let (mut world, root) = scene();
        let host = world.spawn(DirectionalLight::default()).id();
        assert!(spawn("anisotropy", root, &mut world.commands()));
        world.flush();
        let mut keys = ButtonInput::default();
        for k in [KeyCode::Space, KeyCode::Enter, KeyCode::KeyQ] { keys.press(k); }
        world.insert_resource(keys);
        let mut schedule = Schedule::default();
        schedule.add_systems(brush_controls);
        for blocked in [true, false] {
            world.insert_resource(ControlsBlocked(blocked));
            schedule.run(&mut world);
            let handle = world.query_filtered::<&MeshMaterial3d<StandardMaterial>, With<Brushed>>()
                .single(&world).unwrap();
            let mat = world.resource::<Assets<StandardMaterial>>().get(&handle.0).unwrap();
            assert_eq!(mat.anisotropy_strength > 0., blocked);
            assert_eq!(mat.anisotropy_rotation > 1., !blocked);
            for (visibility, point) in world.query_filtered::<(&Visibility, Has<PointLight>), With<BrushLight>>().iter(&world) {
                assert_eq!(*visibility == Visibility::Inherited, point == blocked);
            }
            assert_eq!(world.get::<Visibility>(host), Some(&Visibility::Inherited));
        }
    }

    #[test]
    fn live_cube_holds_axes_flips_once_and_resets_only_rotation() {
        use crate::bevy_controls::ControlsBlocked;
        let (mut world, root) = scene();
        assert!(spawn("generate_custom_mesh", root, &mut world.commands()));
        world.flush();
        let id = world.query_filtered::<Entity, With<AtlasCube>>().single(&world).unwrap();
        let mesh = world.get::<Mesh3d>(id).unwrap().0.clone();
        let uv_y = |world: &World| {
            let mesh = world.resource::<Assets<Mesh>>().get(&mesh).unwrap();
            let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
                else { panic!("missing UVs") };
            uvs[2][1]
        };
        let initial = uv_y(&world);
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_millis(120));
        world.insert_resource(time);
        let mut keys = ButtonInput::default();
        for key in [KeyCode::KeyX, KeyCode::KeyY, KeyCode::KeyZ, KeyCode::Space] {
            keys.press(key);
        }
        world.insert_resource(keys);
        world.insert_resource(ControlsBlocked(true));
        let mut schedule = Schedule::default();
        schedule.add_systems((animate, atlas_controls));
        schedule.run(&mut world);
        assert_eq!(world.get::<Transform>(id).unwrap().rotation, Quat::IDENTITY);
        assert_eq!(uv_y(&world), initial);

        world.resource_mut::<ControlsBlocked>().0 = false;
        let step = Quat::from_rotation_z(0.1) * Quat::from_rotation_y(0.1) * Quat::from_rotation_x(0.1);
        for expected in [step, step * step] {
            schedule.run(&mut world);
            assert!(world.get::<Transform>(id).unwrap().rotation.abs_diff_eq(expected, 1e-6));
            assert_eq!(uv_y(&world), 1. - initial);
            world.resource_mut::<ButtonInput<KeyCode>>().clear();
        }
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
        schedule.run(&mut world);
        assert_eq!(world.get::<Transform>(id).unwrap().rotation, Quat::IDENTITY);
        assert_eq!(uv_y(&world), 1. - initial);
    }

    #[test]
    fn parallax_keys_change_depth_layers_and_method_unless_blocked() {
        use crate::bevy_controls::ControlsBlocked;
        let (mut world, root) = scene();
        assert!(spawn("parallax_mapping", root, &mut world.commands()));
        world.flush();
        let mut keys = ButtonInput::default();
        for key in [KeyCode::Digit2, KeyCode::Digit3, KeyCode::Space] {
            keys.press(key);
        }
        world.insert_resource(keys);
        let mut schedule = Schedule::default();
        schedule.add_systems(parallax_controls);
        for (blocked, depth, layers, max_steps) in [(true, 0.09, 32., 4), (false, 0.12, 16., 8)] {
            world.insert_resource(ControlsBlocked(blocked));
            schedule.run(&mut world);
            let (_, mat) = world.resource::<Assets<StandardMaterial>>().iter().next().unwrap();
            assert!((mat.parallax_depth_scale - depth).abs() < 1e-6);
            assert_eq!(mat.max_parallax_layer_count, layers);
            assert_eq!(mat.parallax_mapping_method, ParallaxMappingMethod::Relief { max_steps });
        }
    }

    #[test]
    fn studies_spawn_scoped_meshes_and_specialized_components() {
        for id in [
            "generate_custom_mesh", "billboard", "decal", "parallax_mapping", "texture",
            "vertex_colors", "visibility_range", "anisotropy", "clustered_decals",
            "clustered_decal_maps", "light_textures",
        ] {
            let (mut world, root) = scene();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            assert!(world.query::<&Mesh3d>().iter(&world).count() > 0, "{id}");
            match id {
                "billboard" => assert_eq!(world.query::<&Motion>().iter(&world).count(), 3),
                "texture" => assert_eq!(world.resource::<Assets<Image>>().len(), 1),
                "generate_custom_mesh" => {
                    let mesh = world.query::<&Mesh3d>().single(&world).unwrap();
                    let mesh = world.resource::<Assets<Mesh>>().get(&mesh.0).unwrap();
                    assert_eq!(mesh.count_vertices(), 24);
                    assert_eq!(mesh.indices().unwrap().len(), 36);
                }
                "vertex_colors" => {
                    let (_, mesh) = world.resource::<Assets<Mesh>>().iter().next().unwrap();
                    assert!(mesh.contains_attribute(Mesh::ATTRIBUTE_COLOR));
                }
                "anisotropy" => assert!(world.resource::<Assets<StandardMaterial>>().iter()
                    .any(|(_, m)| m.anisotropy_strength > 0.)),
                "parallax_mapping" => assert!(world.resource::<Assets<StandardMaterial>>().iter()
                    .any(|(_, m)| m.depth_map.is_some() && m.normal_map_texture.is_some())),
                "visibility_range" => assert_eq!(world.query::<&VisibilityRange>().iter(&world).count(), 6),
                "clustered_decals" => assert_eq!(world.query::<&ClusteredDecal>().iter(&world).count(), 2),
                "clustered_decal_maps" => {
                    let maps = world.query::<&ClusteredDecal>().single(&world).unwrap();
                    assert!(maps.emissive_texture.is_some() && maps.normal_map_texture.is_some());
                    assert!(maps.metallic_roughness_texture.is_some());
                }
                "light_textures" => assert!(world.query::<&SpotLightTexture>().single(&world).is_ok()),
                // No forward decal plugin in this bare World: only the receivers should spawn.
                "decal" => assert_eq!(world.query::<&ForwardDecal>().iter(&world).count(), 0),
                _ => unreachable!(),
            }
            world.despawn(root);
            assert_eq!(world.query::<&Mesh3d>().iter(&world).count(), 0);
            assert_eq!(world.query::<&Stage>().iter(&world).count(), 0);
        }
    }

    #[test]
    fn ignores_unknown_ids_and_stale_roots() {
        let (mut world, root) = scene();
        assert!(!spawn("other", root, &mut world.commands()));
        world.despawn(root);
        assert!(spawn("texture", root, &mut world.commands()));
        world.flush();
        assert!(world.resource::<Assets<Mesh>>().is_empty());
    }
}
