use bevy::{
    asset::uuid::Uuid,
    camera::{visibility::RenderLayers, RenderTarget},
    core_pipeline::{
        fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin},
        prepass::{DeferredPrepass, DepthPrepass},
    },
    material::OpaqueRendererMethod,
    prelude::*,
    render::{
        extract_component::ExtractComponent,
        render_resource::{AsBindGroup, ShaderType, TextureFormat, WgpuFeatures},
        renderer::RenderDevice,
        RenderApp,
    },
    shader::ShaderRef,
};

mod array;
mod manual;
mod pipeline;
mod programs;

const LAYER: usize = 29;

fn shader(index: usize) -> Handle<Shader> {
    Handle::Uuid(
        Uuid::from_u128(0x6b23e6f2_427c_47a8_ab69_07234659ec00 + index as u128),
        default(),
    )
}

#[derive(Component, Clone, Copy, Default, ExtractComponent, ShaderType)]
#[extract_app(RenderApp)]
struct Lens {
    phase: Vec4,
}

impl FullscreenMaterial for Lens {
    fn fragment_shader() -> ShaderRef {
        shader(0).into()
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
struct DistanceField {
    #[uniform(0)]
    color: LinearRgba,
}

impl Material for DistanceField {
    fn opaque_render_method(&self) -> OpaqueRendererMethod {
        OpaqueRendererMethod::Deferred
    }

    fn deferred_fragment_shader() -> ShaderRef {
        shader(1).into()
    }
}

#[derive(Component)]
struct Turntable;

#[derive(Component)]
struct LensView(Entity);

fn toggle_lens(
    mut commands: Commands,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    cameras: Query<(Entity, &LensView, Has<Lens>)>,
    mut labels: Query<&mut Text>,
) {
    if blocked.is_some_and(|b| b.0) || !keys.is_some_and(|k| k.just_pressed(KeyCode::KeyT)) {
        return;
    }
    for (camera, view, enabled) in &cameras {
        if enabled {
            commands.entity(camera).remove::<Lens>();
        } else {
            commands.entity(camera).insert(Lens::default());
        }
        if let Ok(mut title) = labels.get_mut(view.0) {
            title.0 = format!("(T) Fullscreen effect: {}", if enabled { "Off" } else { "On" });
        }
    }
}

fn animate(
    time: Res<Time>,
    mut lenses: Query<&mut Lens>,
    mut models: Query<&mut Transform, With<Turntable>>,
) {
    for mut lens in &mut lenses {
        lens.phase.x += 2.0 * time.delta_secs();
        lens.phase.y = 0.0075 * (1.0 + lens.phase.x.sin());
    }
    for mut model in &mut models {
        model.rotate_y(time.delta_secs() * 0.42);
    }
}

pub(super) fn plugin(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none()
        || !app.world().contains_resource::<Assets<Shader>>()
        || !app.world().contains_resource::<Assets<Mesh>>()
        || !app.world().contains_resource::<Assets<Image>>()
        || !app.world().contains_resource::<Assets<StandardMaterial>>()
        || app.world().contains_resource::<Assets<DistanceField>>()
    {
        return;
    }
    let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
    for (index, source) in programs::SOURCES.into_iter().enumerate() {
        shaders
            .insert(
                shader(index).id(),
                Shader::from_wesl(source, format!("arcana_lab/advanced_{index}.wesl")),
            )
            .expect("static shader UUID");
    }
    app.add_plugins((
        FullscreenMaterialPlugin::<Lens>::default(),
        MaterialPlugin::<DistanceField>::default(),
        MaterialPlugin::<array::Swatches>::default(),
    ))
    .add_systems(Update, (animate, toggle_lens).chain());
    manual::install(app);
    pipeline::install(app);
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let scene = match id {
        "fullscreen_material" => 0,
        "deferred_raymarch" => 1,
        "manual_material" => 2,
        "texture_binding_array" => 3,
        "specialized_mesh_pipeline" => 4,
        "custom_shader_instancing" => 5,
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err()
            || !world.contains_resource::<Assets<Image>>()
            || !world.contains_resource::<Assets<Mesh>>()
            || !world.contains_resource::<Assets<StandardMaterial>>()
            || !world.contains_resource::<Assets<DistanceField>>()
            || !world.contains_resource::<Assets<manual::Paint>>()
            || !world.contains_resource::<Assets<array::Swatches>>()
        {
            return;
        }
        let target = world.resource_mut::<Assets<Image>>().add(Image::new_target_texture(
            960, 540, TextureFormat::Rgba8UnormSrgb, None,
        ));
        world.spawn((
            ImageNode::new(target.clone()),
            Node { width: percent(100), height: percent(100), ..default() },
            ChildOf(root),
        ));
        let layers = RenderLayers::layer(LAYER);
        let camera = world.spawn((
            Camera3d::default(),
            Camera {
                order: -1,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.025, 0.048, 0.10)),
                ..default()
            },
            RenderTarget::Image(target.into()),
            Msaa::Off,
            Transform::from_xyz(0.0, 0.55, 5.6).looking_at(Vec3::ZERO, Vec3::Y),
            layers.clone(),
            ChildOf(root),
        )).id();
        if scene >= 4 {
            let gallery = pipeline::Gallery::new(&mut world.resource_mut::<Assets<Mesh>>(), scene == 5);
            let distance = if scene == 5 { 15.0 } else { 3.0 };
            world.entity_mut(camera).insert((gallery, Transform::from_xyz(0.0, 0.0, distance)));
            return;
        }
        if scene == 3 && !world.get_resource::<RenderDevice>().is_some_and(|device| {
            device.features().contains(
                WgpuFeatures::TEXTURE_BINDING_ARRAY
                    | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
            ) && device.limits().max_binding_array_elements_per_shader_stage >= 4
        }) {
            world.spawn((
                Text::new("This GPU does not support non-uniform texture binding arrays."),
                Node { position_type: PositionType::Absolute, top: percent(45), left: percent(12), ..default() },
                ChildOf(root),
            ));
            return;
        }
        if scene <= 1 {
            world.spawn((
                DirectionalLight { illuminance: 11_000.0, ..default() },
                Transform::from_xyz(3.0, 5.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
                layers.clone(),
                ChildOf(root),
            ));
        }
        match scene {
            0 => {
                let label = world.spawn((
                    Text::new("(T) Fullscreen effect: On"),
                    TextFont::from_font_size(16.),
                    Node {
                        position_type: PositionType::Absolute,
                        top: px(12),
                        left: px(12),
                        ..default()
                    },
                    ChildOf(root),
                )).id();
                world.entity_mut(camera).insert((
                    Lens::default(),
                    LensView(label),
                    Transform::from_xyz(0., 0., 5.),
                ));
                let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
                let paint = world.resource_mut::<Assets<StandardMaterial>>()
                    .add(Color::srgb(0.8, 0.7, 0.6));
                world.spawn((Mesh3d(mesh), MeshMaterial3d(paint), layers, ChildOf(root)));
            }
            1 => {
                world.entity_mut(camera).insert((DepthPrepass, DeferredPrepass));
                let proxy = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(3.8, 3.8, 3.8));
                let field = world.resource_mut::<Assets<DistanceField>>().add(DistanceField {
                    color: LinearRgba::new(0.09, 0.75, 0.96, 1.0),
                });
                world.spawn((Mesh3d(proxy), MeshMaterial3d(field), layers, ChildOf(root)));
            }
            2 => {
                let image = world.resource_mut::<Assets<Image>>().add(programs::pattern(0));
                let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(2.4, 2.4, 2.4));
                let paint = world.resource_mut::<Assets<manual::Paint>>().add(manual::Paint(image));
                world.spawn((
                    Mesh3d(mesh), manual::Coating(paint), Turntable,
                    Transform::from_rotation(Quat::from_rotation_x(0.28)), layers, ChildOf(root),
                ));
            }
            _ => {
                let textures = std::array::from_fn(|i| {
                    world.resource_mut::<Assets<Image>>().add(programs::pattern(i))
                });
                let paint = world.resource_mut::<Assets<array::Swatches>>().add(array::Swatches(textures));
                let mesh = world.resource_mut::<Assets<Mesh>>().add(Rectangle::new(6.8, 3.4));
                world.spawn((Mesh3d(mesh), MeshMaterial3d(paint), layers, ChildOf(root)));
            }
        }
    });
    true
}

#[cfg(test)]
#[test]
fn toggling_restarts_only_the_lab_fullscreen_effect() {
    use crate::bevy_controls::ControlsBlocked;
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(ControlsBlocked(true))
        .add_systems(Update, (animate, toggle_lens).chain());
    let label = app.world_mut().spawn(Text::default()).id();
    let view = app.world_mut().spawn((LensView(label), Lens::default())).id();
    let host = app.world_mut().spawn(Lens::default()).id();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyT);
    app.update();
    assert!(app.world().get::<Lens>(view).unwrap().phase.y > 0.);
    app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
    app.update();
    assert!(app.world().get::<Lens>(view).is_none());
    assert!(app.world().get::<Lens>(host).is_some());
    assert!(app.world().get::<Text>(label).unwrap().ends_with("Off"));
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
    app.update();
    assert!(app.world().get::<Lens>(view).is_none());
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.reset_all();
    keys.press(KeyCode::KeyT);
    app.update();
    assert_eq!(app.world().get::<Lens>(view).unwrap().phase, Vec4::ZERO);
    assert!(app.world().get::<Text>(label).unwrap().ends_with("On"));
}
