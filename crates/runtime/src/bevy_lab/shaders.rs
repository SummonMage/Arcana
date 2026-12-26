//! Shader examples render to a lab-owned image. The scene's camera, prepasses,
//! lights and existing material handles are never edited.
use bevy::{
    asset::{RenderAssetUsages, uuid::Uuid},
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::prepass::{DepthPrepass, MotionVectorPrepass, NormalPrepass},
    ecs::{query::QueryItem, system::lifetimeless::Read},
    mesh::{MeshTag, MeshVertexAttribute, MeshVertexBufferLayoutRef},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::{
        gpu_component_array_buffer::{
            GpuComponentArray, GpuComponentArrayBuffer, GpuComponentArrayBufferPlugin,
        },
        render_resource::{
            AsBindGroup, Extent3d, RenderPipelineDescriptor, ShaderType,
            SpecializedMeshPipelineError, TextureDimension, TextureFormat, VertexFormat,
        },
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
    sprite_render::{
        Material2d, Material2dKey, Material2dPipeline, Material2dPlugin, MaterialExtension2d,
        SpriteMaterial, SpriteMaterialPlugin,
    },
};

mod programs;

const LAYER: usize = 27;
const CORNER: MeshVertexAttribute =
    MeshVertexAttribute::new("LabCorner", 0x6a64_55ec, VertexFormat::Float32x4);

// Bevy 0.20 uses WESL for imports, shader definitions and inline WGSL.
fn shader(index: usize) -> Handle<Shader> {
    Handle::Uuid(
        Uuid::from_u128(0x5d521563_a7b7_47a8_b818_304510959000 + index as u128),
        default(),
    )
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(SurfaceKey)]
struct Surface {
    #[uniform(0)]
    tint: Vec4,
    #[texture(1)]
    #[sampler(2)]
    pattern: Handle<Image>,
    key: SurfaceKey,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
enum SurfaceKey {
    #[default]
    Enamel,
    Red,
    Blue,
    Screen,
    Time,
    Tags,
}

impl From<&Surface> for SurfaceKey {
    fn from(value: &Surface) -> Self {
        value.key
    }
}

impl Material for Surface {
    fn fragment_shader() -> ShaderRef {
        shader(programs::SURFACE).into()
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let def = match key.bind_group_data {
            SurfaceKey::Red => "LAB_RED",
            SurfaceKey::Blue => "LAB_BLUE",
            SurfaceKey::Screen => "LAB_SCREEN",
            SurfaceKey::Time => "LAB_TIME",
            SurfaceKey::Tags => "LAB_TAGS",
            SurfaceKey::Enamel => return Ok(()),
        };
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader_defs.push(def.into());
        }
        Ok(())
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Corners {
    #[uniform(0)]
    gain: Vec4,
}

impl Material for Corners {
    fn vertex_shader() -> ShaderRef {
        shader(programs::CORNERS).into()
    }
    fn fragment_shader() -> ShaderRef {
        Self::vertex_shader()
    }
    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }
    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            CORNER.at_shader_location(1),
        ])?];
        Ok(())
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Layers {
    #[texture(0, dimension = "2d_array")]
    #[sampler(1)]
    image: Handle<Image>,
}

impl Material for Layers {
    fn fragment_shader() -> ShaderRef {
        shader(programs::LAYERS).into()
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Palette {
    #[storage(0, read_only)]
    buffer: Handle<ShaderBuffer>,
}

impl Material for Palette {
    fn fragment_shader() -> ShaderRef {
        shader(programs::PALETTE).into()
    }
}

#[derive(Component)]
struct Cell {
    color: Vec4,
}

impl GpuComponentArrayBuffer for Cell {
    type QueryData = Read<Cell>;
    type QueryFilter = Changed<Cell>;
    type Out = [f32; 4];
    fn extract_component(cell: QueryItem<'_, '_, Self::QueryData>) -> Option<Self::Out> {
        Some(cell.color.to_array())
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Monitor {
    // 0 keeps the initial split view; Space cycles depth, normals, motion, transparent.
    #[uniform(0)]
    view: u32,
}

impl Material for Monitor {
    fn fragment_shader() -> ShaderRef {
        shader(programs::MONITOR).into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(Steps)]
struct Poster {
    levels: u32,
}

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
struct Steps(u32);

impl From<&Poster> for Steps {
    fn from(value: &Poster) -> Self {
        Self(value.levels)
    }
}

impl Material2d for Poster {
    fn fragment_shader() -> ShaderRef {
        shader(programs::POSTER).into()
    }
    fn specialize(
        _: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.constants.push(("LEVELS".into(), key.bind_group_data.0 as f64));
        }
        Ok(())
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Cloth {
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
}

impl Material2d for Cloth {
    fn fragment_shader() -> ShaderRef {
        shader(programs::CLOTH).into()
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Scanlines {
    #[uniform(100)]
    settings: Vec4,
}

impl MaterialExtension2d for Scanlines {
    fn fragment_shader() -> Option<ShaderRef> {
        Some(shader(programs::SPRITE).into())
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Toon {
    #[uniform(50)]
    settings: Vec4,
}

impl MaterialExtension for Toon {
    fn fragment_shader() -> ShaderRef {
        shader(programs::TOON).into()
    }
}

#[derive(ShaderType)]
struct Parameters {
    value: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[data(50, Parameters, binding_array(101))]
#[bindless(index_table(range(50..51), binding(100)))]
struct IndexedToon {
    settings: Vec4,
}

impl From<&IndexedToon> for Parameters {
    fn from(value: &IndexedToon) -> Self {
        Self { value: value.settings }
    }
}

impl MaterialExtension for IndexedToon {
    fn fragment_shader() -> ShaderRef {
        shader(programs::TOON).into()
    }
}

type Painted = ExtendedMaterial<StandardMaterial, Toon>;
type IndexedPaint = ExtendedMaterial<StandardMaterial, IndexedToon>;

macro_rules! indexed_material {
    ($name:ident, $kind:ident, $program:ident) => {
        #[derive(Asset, TypePath, AsBindGroup, Clone)]
        #[data(0, Parameters, binding_array(10))]
        #[bindless(limit(4))]
        struct $name {
            tint: Vec4,
            #[texture(1)]
            #[sampler(2)]
            pattern: Handle<Image>,
        }
        impl From<&$name> for Parameters {
            fn from(value: &$name) -> Self {
                Self { value: value.tint }
            }
        }
        impl $kind for $name {
            fn fragment_shader() -> ShaderRef {
                shader(programs::$program).into()
            }
        }
    };
}

indexed_material!(IndexedEnamel, Material, INDEXED_3D);
indexed_material!(IndexedCloth, Material2d, INDEXED_2D);

#[derive(Component)]
struct Spin;

#[derive(Component)]
struct Flow(Handle<ShaderBuffer>);

#[derive(Component)]
struct ShaderView;

#[derive(Component)]
struct CyclePrepass;

#[derive(Component)]
struct Dissolve {
    hiding: bool,
}

fn shader_controls(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    views: Query<&MeshMaterial3d<Monitor>, With<CyclePrepass>>,
    mut monitors: ResMut<Assets<Monitor>>,
    mut sprites: Query<(&SpriteMaterial<Scanlines>, &mut Dissolve)>,
    mut filters: ResMut<Assets<Scanlines>>,
) {
    let toggle = !blocked.is_some_and(|blocked| blocked.0)
        && keys.is_some_and(|keys| keys.just_pressed(KeyCode::Space));
    if toggle {
        for handle in &views {
            if let Some(mut monitor) = monitors.get_mut(&handle.0) {
                monitor.view = monitor.view % 4 + 1;
            }
        }
    }
    for (handle, mut dissolve) in &mut sprites {
        if toggle {
            dissolve.hiding = !dissolve.hiding;
        }
        if let Some(mut filter) = filters.get_mut(&handle.0) {
            let step = time.delta_secs();
            let amount = (filter.settings.z + if dissolve.hiding { step } else { -step })
                .clamp(0., 1.);
            if amount != filter.settings.z {
                filter.settings.z = amount;
            }
        }
    }
}

fn animate(
    time: Res<Time>,
    mut spins: Query<&mut Transform, With<Spin>>,
    flows: Query<&Flow>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    for mut transform in &mut spins {
        transform.rotate_y(time.delta_secs() * 0.52);
    }
    for flow in &flows {
        if let Some(mut buffer) = buffers.get_mut(&flow.0) {
            buffer.clear();
            buffer.extend(colors(time.elapsed_secs()));
        }
    }
}

// Bevy 0.20.1 swap-removes component data and queues a MeshTag write for the
// displaced entity. When an entire grid is despawned together that entity
// may already be gone. Remove from the tail of the actual GPU array first.
#[derive(Component)]
struct CellGrid;

fn order_cells_for_teardown(
    mut grids: Query<&mut Children, With<CellGrid>>,
    tags: Query<&MeshTag, With<Cell>>,
) {
    for mut grid in &mut grids {
        grid.sort_by_key(|e| std::cmp::Reverse(tags.get(*e).unwrap().value));
    }
}

pub(super) fn plugin(app: &mut App) {
    if !app.world().contains_resource::<AssetServer>()
        || !app.world().contains_resource::<Assets<ShaderBuffer>>()
        || !app.world().contains_resource::<Assets<Shader>>()
        || app.world().contains_resource::<Assets<Surface>>()
    {
        return;
    }
    app.add_systems(Last, order_cells_for_teardown);
    let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
    for (index, source) in programs::sources().into_iter().enumerate() {
        shaders.insert(
            shader(index).id(),
            Shader::from_wesl(source, format!("arcana_lab/inline_{index}.wesl")),
        ).expect("static shader UUID");
    }
    app.add_plugins((
        MaterialPlugin::<Surface>::default(),
        MaterialPlugin::<Corners>::default(),
        MaterialPlugin::<Layers>::default(),
        MaterialPlugin::<Palette>::default(),
        MaterialPlugin::<Monitor>::default(),
        MaterialPlugin::<Painted>::default(),
        MaterialPlugin::<IndexedPaint>::default(),
        MaterialPlugin::<IndexedEnamel>::default(),
        Material2dPlugin::<Poster>::default(),
        Material2dPlugin::<Cloth>::default(),
        Material2dPlugin::<IndexedCloth>::default(),
        SpriteMaterialPlugin::<Scanlines>::default(),
        GpuComponentArrayBufferPlugin::<Cell>::default(),
    ))
    .add_systems(Update, (animate, shader_controls).run_if(any_with_component::<ShaderView>));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Demo {
    Definitions,
    Constants,
    Enamel,
    IndexedEnamel,
    Cloth,
    IndexedCloth,
    Toon,
    IndexedToon,
    Sprite,
    Prepass,
    Screen,
    Tags,
    Time,
    Array,
    Buffer,
    Components,
    Corners,
    Depth,
}

const DEMOS: &[(&str, Demo)] = &[
    ("shader_defs", Demo::Definitions),
    ("pipeline_constants", Demo::Constants),
    ("shader_material", Demo::Enamel),
    ("shader_material_bindless", Demo::IndexedEnamel),
    ("shader_material_2d", Demo::Cloth),
    ("shader_material_2d_bindless", Demo::IndexedCloth),
    ("extended_material", Demo::Toon),
    ("extended_material_bindless", Demo::IndexedToon),
    ("sprite_material", Demo::Sprite),
    ("shader_prepass", Demo::Prepass),
    ("shader_material_screenspace_texture", Demo::Screen),
    ("automatic_instancing", Demo::Tags),
    ("animate_shader", Demo::Time),
    ("array_texture", Demo::Array),
    ("storage_buffer", Demo::Buffer),
    ("gpu_component_array_buffer", Demo::Components),
    ("custom_vertex_attribute", Demo::Corners),
    ("render_depth_to_texture", Demo::Depth),
];

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let Some(&(_, demo)) = DEMOS.iter().find(|(name, _)| *name == id) else {
        return false;
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err()
            || !world.contains_resource::<Assets<Image>>()
            || !world.contains_resource::<Assets<Mesh>>()
            || !world.contains_resource::<Assets<Surface>>()
            || !world.contains_resource::<Assets<StandardMaterial>>()
            || !world.contains_resource::<GpuComponentArray<Cell>>()
        {
            return;
        }
        let target = add(world, Image::new_target_texture(
            960, 540, TextureFormat::Rgba8Unorm, Some(TextureFormat::Rgba8UnormSrgb),
        ));
        world.spawn((
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ImageNode::new(target.clone()),
            ChildOf(root),
        ));
        let mut camera = world.spawn((
            ShaderView,
            Camera {
                order: -20,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.035, 0.055, 0.105)),
                ..default()
            },
            RenderTarget::Image(target.into()),
            RenderLayers::layer(LAYER),
            Msaa::Off,
            ChildOf(root),
        ));
        if matches!(demo, Demo::Constants | Demo::Cloth | Demo::IndexedCloth | Demo::Sprite) {
            camera.insert(Camera2d);
            flat(world, root, demo);
        } else {
            camera.insert((
                Camera3d::default(),
                Transform::from_xyz(0., 0., 8.).looking_at(Vec3::ZERO, Vec3::Y),
            ));
            if matches!(demo, Demo::Prepass | Demo::Depth) {
                camera.insert((DepthPrepass, NormalPrepass));
            }
            if demo == Demo::Prepass {
                camera.insert(MotionVectorPrepass);
            }
            spatial(world, root, demo);
        }
    });
    true
}

fn add<T: Asset>(world: &mut World, asset: T) -> Handle<T> {
    world.resource_mut::<Assets<T>>().add(asset)
}

fn colors(t: f32) -> Vec<[f32; 4]> {
    (0..16).map(|i| {
        let phase = i as f32 * 0.78 + t * 2.;
        let wave = |x: f32| (phase + x).cos() * 0.46 + 0.52;
        [wave(0.0), wave(2.1), wave(4.2), 1.0]
    }).collect()
}

fn textile(layers: u32) -> Image {
    let mut pixels = Vec::new();
    for layer in 0..layers {
        for y in 0..128 {
            for x in 0..128 {
                let u = x as f32 / 128.;
                let v = y as f32 / 128.;
                let phase = (u * (3 + layer) as f32 + 0.24 * (v * 12.56637).sin()) * 6.283185;
                let light = (phase.sin() * 0.45 + 0.55) * (0.82 + 0.18 * (v * 100.53).cos());
                let rgb = [36. + 205. * light, 218. - 118. * light, 236. - 179. * light];
                for c in 0..3 {
                    pixels.push(rgb[(c + layer as usize) % 3] as u8);
                }
                pixels.push(255);
            }
        }
    }
    Image::new(
        Extent3d { width: 128, height: 128, depth_or_array_layers: layers },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

fn flat(world: &mut World, root: Entity, demo: Demo) {
    let pattern = add(world, textile(1));
    let layer = RenderLayers::layer(LAYER);
    if demo == Demo::Sprite {
        let filter = add(world, Scanlines { settings: Vec4::new(5., 0.65, 0., 0.) });
        for x in [-195., 195.] {
            let mut sprite = world.spawn((
                Sprite {
                    image: pattern.clone(),
                    custom_size: Some(Vec2::splat(340.)),
                    ..default()
                },
                Transform::from_xyz(x, 0., 0.),
                layer.clone(),
                ChildOf(root),
            ));
            if x > 0. {
                sprite.insert((SpriteMaterial(filter.clone()), Dissolve { hiding: false }));
            }
        }
        return;
    }
    let count = if demo == Demo::Cloth { 1 } else { 3 };
    let mesh = add(world, Mesh::from(Rectangle::new(if count == 1 { 620. } else { 240. }, 350.)));
    for i in 0..count {
        let transform = Transform::from_xyz((i - count / 2) as f32 * 275., 0., 0.);
        let bundle = (Mesh2d(mesh.clone()), transform, layer.clone(), ChildOf(root));
        match demo {
            Demo::Constants => {
                let handle = add(world, Poster { levels: 2 << i });
                world.spawn((bundle, MeshMaterial2d(handle)));
            }
            Demo::IndexedCloth => {
                let handle = add(world, IndexedCloth {
                    tint: colors(0.)[i as usize * 3].into(),
                    pattern: pattern.clone(),
                });
                world.spawn((bundle, MeshMaterial2d(handle)));
            }
            _ => {
                let handle = add(world, Cloth { image: pattern.clone() });
                world.spawn((bundle, MeshMaterial2d(handle)));
            }
        }
    }
}

fn object<M: Material>(
    world: &mut World,
    root: Entity,
    mesh: &Handle<Mesh>,
    material: Handle<M>,
    transform: Transform,
) -> Entity {
    world.spawn((
        Mesh3d(mesh.clone()),
        MeshMaterial3d(material),
        transform,
        RenderLayers::layer(LAYER),
        ChildOf(root),
    )).id()
}

fn spatial(world: &mut World, root: Entity, demo: Demo) {
    let mut cube = Mesh::from(Cuboid::default());
    if demo == Demo::Corners {
        let gradient = colors(0.);
        cube.insert_attribute(CORNER, (0..cube.count_vertices()).map(|i| gradient[i % 16]).collect::<Vec<_>>());
    }
    let cube = add(world, cube);
    let at = |x: f32, y: f32, scale: f32| {
        Transform::from_xyz(x, y, 0.)
            .with_scale(Vec3::splat(scale))
            .with_rotation(Quat::from_euler(EulerRot::XYZ, -0.35, 0.54, 0.1))
    };
    match demo {
        Demo::Corners => {
            let material = add(world, Corners { gain: Vec4::ONE });
            let id = object(world, root, &cube, material, at(0., 0., 3.2));
            world.entity_mut(id).insert(Spin);
        }
        Demo::Array => {
            let image = add(world, textile(4));
            let material = add(world, Layers { image });
            for i in 0..4 {
                let id = object(world, root, &cube, material.clone(), at(i as f32 * 2.5 - 3.75, 0., 1.55));
                world.entity_mut(id).insert((Spin, MeshTag::new(i)));
            }
        }
        Demo::IndexedEnamel => {
            let pattern = add(world, textile(1));
            for i in 0..3 {
                let material = add(world, IndexedEnamel {
                    pattern: pattern.clone(),
                    tint: colors(0.)[i * 3].into(),
                });
                let id = object(world, root, &cube, material, at(i as f32 * 3.2 - 3.2, 0., 1.9));
                world.entity_mut(id).insert(Spin);
            }
        }
        Demo::Buffer | Demo::Components | Demo::Tags => {
            let palette = colors(0.);
            let mut material = None;
            let mut tagged = None;
            if demo == Demo::Tags {
                let pattern = add(world, textile(1));
                tagged = Some(add(world, Surface { pattern, key: SurfaceKey::Tags, tint: Vec4::ONE }));
            } else {
                let buffer = if demo == Demo::Components {
                    world.resource::<GpuComponentArray<Cell>>().buffer.clone()
                } else {
                    let buffer = add(world, ShaderBuffer::from(palette.clone()));
                    world.spawn((Flow(buffer.clone()), ChildOf(root)));
                    buffer
                };
                material = Some(add(world, Palette { buffer }));
            }
            let root = if demo == Demo::Components {
                world.spawn((CellGrid, Transform::default(), Visibility::default(), ChildOf(root))).id()
            } else {
                root
            };
            for i in 0..135 {
                let transform = at((i % 15) as f32 * 0.68 - 4.76, (i / 15) as f32 * 0.64 - 2.56, 0.43);
                let index = (i + i / 15 * 3) % palette.len();
                if let Some(handle) = &material {
                    let id = object(world, root, &cube, handle.clone(), transform);
                    if demo == Demo::Components {
                        world.entity_mut(id).insert(Cell { color: palette[index].into() });
                    } else {
                        world.entity_mut(id).insert(MeshTag::new(index as u32));
                    }
                }
                if let Some(handle) = &tagged {
                    let id = object(world, root, &cube, handle.clone(), transform);
                    world.entity_mut(id).insert(MeshTag::new(i as u32));
                }
            }
        }
        Demo::Toon | Demo::IndexedToon | Demo::Prepass | Demo::Depth => {
            world.spawn((
                DirectionalLight { illuminance: 12_000., ..default() },
                Transform::from_xyz(4., 6., 5.).looking_at(Vec3::ZERO, Vec3::Y),
                RenderLayers::layer(LAYER),
                ChildOf(root),
            ));
            let sphere = add(world, Sphere::new(1.25).mesh().uv(64, 32));
            for i in 0..3 {
                let base = StandardMaterial::from(Color::srgb(0.14, 0.65, 0.9));
                let settings = Vec4::splat((2 << i) as f32);
                let transform = Transform::from_xyz(i as f32 * 3.1 - 3.1, 0., 0.);
                match demo {
                    Demo::Toon => {
                        let material = add(world, Painted { base, extension: Toon { settings } });
                        object(world, root, &sphere, material, transform);
                    }
                    Demo::IndexedToon => {
                        let material = add(world, IndexedPaint { base, extension: IndexedToon { settings } });
                        object(world, root, &sphere, material, transform);
                    }
                    _ => {
                        let material = add(world, base);
                        let mut transform = transform;
                        transform.translation.z = i as f32 - 1.;
                        if i == 1 {
                            let id = object(world, root, &cube, material, at(0., 0., 1.8));
                            world.entity_mut(id).insert(Spin);
                        } else {
                            object(world, root, &sphere, material, transform);
                        }
                    }
                }
            }
            if matches!(demo, Demo::Prepass | Demo::Depth) {
                let quad = add(world, Mesh::from(Rectangle::new(3., 2.)));
                let material = add(world, Monitor { view: u32::from(demo == Demo::Depth) });
                let id = object(world, root, &quad, material, Transform::from_xyz(0., 0., 7.));
                if demo == Demo::Prepass {
                    world.entity_mut(id).insert(CyclePrepass);
                }
            }
        }
        _ => {
            let pattern = add(world, textile(1));
            let key = match demo {
                Demo::Screen => SurfaceKey::Screen,
                Demo::Time => SurfaceKey::Time,
                Demo::Definitions => SurfaceKey::Blue,
                _ => SurfaceKey::Enamel,
            };
            let material = add(world, Surface {
                key,
                pattern: pattern.clone(),
                tint: Vec4::new(0.12, 0.52, 1., 1.),
            });
            if demo == Demo::Definitions {
                let red = add(world, Surface { key: SurfaceKey::Red, tint: Vec4::ONE, pattern });
                object(world, root, &cube, material, at(-2., 0., 2.3));
                object(world, root, &cube, red, at(2., 0., 2.3));
            } else {
                let id = object(world, root, &cube, material, at(0., 0., 3.25));
                if demo != Demo::Time {
                    world.entity_mut(id).insert(Spin);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bevy_controls::ControlsBlocked;

    fn app() -> App {
        let mut app = App::new();
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_millis(250));
        app.insert_resource(time)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Monitor>>()
            .init_resource::<Assets<Scanlines>>()
            .add_systems(Update, shader_controls);
        app
    }

    fn space(app: &mut App, blocked: bool) {
        app.insert_resource(ControlsBlocked(blocked));
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(KeyCode::Space);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
    }

    #[test]
    fn space_cycles_prepass_without_changing_depth_monitor() {
        let mut app = app();
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        spatial(world, root, Demo::Prepass);
        spatial(world, root, Demo::Depth);
        let mut views = world.query::<(&MeshMaterial3d<Monitor>, Has<CyclePrepass>)>();
        let mut view = |world: &World, interactive| {
            let (handle, _) = views.iter(world).find(|(_, cycle)| *cycle == interactive).unwrap();
            world.resource::<Assets<Monitor>>().get(&handle.0).unwrap().view
        };
        space(&mut app, true);
        assert_eq!(view(app.world(), true), 0);
        for expected in [1, 2, 3, 4, 1] {
            space(&mut app, false);
            app.update(); // Holding Space must not advance the view again.
            assert_eq!(view(app.world(), true), expected);
            assert_eq!(view(app.world(), false), 1);
        }
    }

    #[test]
    fn space_reverses_sprite_dissolve_and_blocking_only_gates_input() {
        let mut app = app();
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        flat(world, root, Demo::Sprite);
        let handle = world.query::<&SpriteMaterial<Scanlines>>().single(world).unwrap().0.clone();
        let amount = |app: &App| {
            app.world().resource::<Assets<Scanlines>>().get(&handle).unwrap().settings.z
        };
        space(&mut app, true);
        assert_eq!(amount(&app), 0.);
        space(&mut app, false);
        assert_eq!(amount(&app), 0.25);
        space(&mut app, true);
        assert_eq!(amount(&app), 0.5);
        space(&mut app, false);
        assert_eq!(amount(&app), 0.25);
        app.update();
        app.update();
        assert_eq!(amount(&app), 0.);
        space(&mut app, false);
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(amount(&app), 1.);
    }
}
