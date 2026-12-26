//! Display a depth-only camera's prepass on a plane in the shader lab.
use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, visibility::RenderLayers},
    color::palettes::css::LIME,
    core_pipeline::{Core3dSystems, prepass::DepthPrepass, schedule::Core3d},
    image::{ImageCompareFunction, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::{
        RenderApp,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        render_asset::RenderAssets,
        render_resource::{
            AsBindGroup, Extent3d, Origin3d, TexelCopyTextureInfo, TextureAspect, TextureDimension,
            TextureFormat,
        },
        renderer::{RenderContext, ViewQuery},
        texture::GpuImage,
        view::ViewDepthStencilTexture,
    },
    shader::ShaderRef,
};

use super::{LAYER, add, object, programs, shader};

const SIZE: u32 = 256;
const EXTENT: Extent3d = Extent3d {
    width: SIZE,
    height: SIZE,
    depth_or_array_layers: 1,
};

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
struct DepthCamera(Handle<Image>);

#[derive(Component)]
struct RotatingCube;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct DisplayDepth {
    #[texture(0, sample_type = "depth")]
    #[sampler(1, sampler_type = "comparison")]
    image: Handle<Image>,
}

impl Material for DisplayDepth {
    fn fragment_shader() -> ShaderRef {
        shader(programs::DEPTH_TEXTURE).into()
    }
}

pub(super) fn install(app: &mut App) {
    app.add_plugins((
        MaterialPlugin::<DisplayDepth>::default(),
        ExtractComponentPlugin::<DepthCamera>::default(),
    ))
    .add_systems(
        Update,
        (rotate_cube, orbit).run_if(any_with_component::<DepthCamera>),
    );
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render.add_systems(
            Core3d,
            copy_depth
                .after(Core3dSystems::Prepass)
                .before(Core3dSystems::MainPass),
        );
    }
}

fn copy_depth(
    view: ViewQuery<(&DepthCamera, &ViewDepthStencilTexture)>,
    images: Res<RenderAssets<GpuImage>>,
    mut ctx: RenderContext,
) {
    let (camera, depth) = view.into_inner();
    let Some(image) = images.get(camera.0.id()) else {
        return;
    };
    ctx.command_encoder().copy_texture_to_texture(
        TexelCopyTextureInfo {
            texture: depth.texture(),
            mip_level: 0,
            origin: Origin3d::default(),
            aspect: TextureAspect::All,
        },
        TexelCopyTextureInfo {
            texture: &image.texture,
            mip_level: 0,
            origin: Origin3d::default(),
            aspect: TextureAspect::All,
        },
        EXTENT,
    );
}

pub(super) fn spawn(world: &mut World, root: Entity) {
    let mut image = Image::new_uninit(
        EXTENT,
        TextureDimension::D2,
        TextureFormat::Depth32Float,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        compare: Some(ImageCompareFunction::Always),
        ..default()
    });
    let image = add(world, image);
    let cube = add(world, Mesh::from(Cuboid::new(3., 3., 3.)));
    let white = add(world, StandardMaterial::default());
    let cube = object(world, root, &cube, white, Transform::IDENTITY);
    world.entity_mut(cube).insert(RotatingCube);

    let plane = add(world, Mesh::from(Plane3d::new(Vec3::Z, Vec2::splat(2.))));
    let display = add(
        world,
        DisplayDepth {
            image: image.clone(),
        },
    );
    object(
        world,
        root,
        &plane,
        display,
        Transform::from_xyz(10., 4., 0.).with_scale(Vec3::splat(2.5)),
    );
    world.spawn((
        PointLight::default(),
        Transform::from_xyz(5., 6., 7.),
        RenderLayers::layer(LAYER),
        ChildOf(root),
    ));

    // Render before the lab's image camera (order -20). Keep the image handle
    // on the source view so unrelated cameras never write to this texture.
    let camera = world
        .spawn((
            DepthCamera(image),
            Camera3d::default(),
            Camera {
                order: -21,
                ..default()
            },
            RenderTarget::None {
                size: UVec2::splat(SIZE),
            },
            DepthPrepass,
            Msaa::Off,
            Transform::from_xyz(-4., -5., 5.).looking_at(Vec3::ZERO, Vec3::Y),
            RenderLayers::layer(LAYER),
            ChildOf(root),
        ))
        .id();
    if let Some(mut assets) = world.get_resource_mut::<Assets<GizmoAsset>>() {
        let mut lines = GizmoAsset::new();
        lines.primitive_3d(
            &Cone {
                radius: 1.,
                height: 3.,
            },
            Isometry3d::from_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
            LIME,
        );
        let handle = assets.add(lines);
        world.spawn((
            Gizmo {
                handle,
                ..default()
            },
            RenderLayers::layer(LAYER),
            ChildOf(camera),
        ));
    }
}

fn rotate_cube(time: Res<Time>, mut cubes: Query<&mut Transform, With<RotatingCube>>) {
    for mut transform in &mut cubes {
        transform.rotate_x(1.5 * time.delta_secs());
        transform.rotate_y(1.1 * time.delta_secs());
        transform.rotate_z(-1.3 * time.delta_secs());
    }
}

fn orbit(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    mut cameras: Query<&mut Transform, With<DepthCamera>>,
) {
    let Some(keys) = keys.filter(|_| !blocked.is_some_and(|blocked| blocked.0)) else {
        return;
    };
    let axis =
        |positive, negative| f32::from(keys.pressed(positive)) - f32::from(keys.pressed(negative));
    let yaw = axis(KeyCode::KeyA, KeyCode::KeyD) * 2. * time.delta_secs();
    let pitch = axis(KeyCode::KeyS, KeyCode::KeyW) * 2. * time.delta_secs();
    if yaw == 0. && pitch == 0. {
        return;
    }
    for mut camera in &mut cameras {
        let p = camera.translation;
        let radius = p.length();
        let inclination = ((p.y / radius).acos() + pitch).clamp(0.01, std::f32::consts::PI - 0.01);
        let (sin_i, cos_i) = inclination.sin_cos();
        let (sin_a, cos_a) = (p.z.atan2(p.x) + yaw).sin_cos();
        camera.translation = radius * Vec3::new(sin_i * cos_a, cos_i, sin_i * sin_a);
        camera.look_at(Vec3::ZERO, Vec3::Y);
    }
}

#[test]
fn depth_orbit_preserves_radius_and_ignores_other_views_and_blocked_keys() {
    use crate::bevy_controls::ControlsBlocked;
    let mut app = App::new();
    let mut time = Time::<()>::default();
    time.advance_by(std::time::Duration::from_millis(100));
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::KeyA);
    keys.press(KeyCode::KeyW);
    app.insert_resource(time)
        .insert_resource(keys)
        .insert_resource(ControlsBlocked(true))
        .add_systems(Update, orbit);
    let start = Transform::from_xyz(4., 0., 0.);
    let depth = app.world_mut().spawn((DepthCamera(default()), start)).id();
    let main = app.world_mut().spawn((Camera3d::default(), start)).id();
    app.update();
    assert_eq!(app.world().get::<Transform>(depth), Some(&start));
    app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
    app.update();
    let camera = app.world().get::<Transform>(depth).unwrap();
    let (sin, cos) = 0.2_f32.sin_cos();
    let expected = Vec3::new(cos * cos, sin, cos * sin) * 4.;
    assert!(camera.translation.abs_diff_eq(expected, 1e-5));
    assert!(camera.forward().dot(-camera.translation.normalize()) > 0.999);
    assert_eq!(app.world().get::<Transform>(main), Some(&start));
}
