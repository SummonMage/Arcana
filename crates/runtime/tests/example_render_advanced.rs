//! CPU-side contracts from Bevy's 3D examples. No renderer or window is started.

use bevy::{
    camera::{
        CameraProjection, primitives::CubemapLayout,
        visibility::{SetViewVisibility, ViewVisibility},
    },
    core_pipeline::{
        oit::{OrderIndependentTransparencyPlugin, OrderIndependentTransparencySettings},
        prepass::{DeferredPrepass, DepthPrepass},
    },
    ecs::system::RunSystemOnce,
    light::{
        ClusteredDecal, DirectionalLightShadowMap, DirectionalLightTexture, EnvironmentMapLight,
        IrradianceVolume, LightProbe, ParallaxCorrection, PointLightShadowMap, PointLightTexture,
        SpotLightTexture, automatically_add_parallax_correction_components,
    },
    material::OpaqueRendererMethod,
    math::{Affine3A, reflection_matrix},
    pbr::{
        ExtractedDirectionalLight, ExtractedPointLight, MaterialExtension, MeshTransforms,
        LightProbeComponent, Lightmap, MeshUniform, RenderLightProbeFlags, ScreenSpaceReflections,
        decal::{
            ForwardDecalMaterialExt, ForwardDecalMaterialExtUniform,
            clustered::{RenderClusteredDecals, extract_decals},
        },
        deferred::{PbrDeferredLightingDepthId, insert_deferred_lighting_pass_id_component},
        extract_lights,
    },
    prelude::*,
    render::{
        MainWorld,
        batching::gpu_preprocessing::{PreprocessWorkItemBuffers, get_or_create_work_item_buffer},
        render_resource::AsBindGroupShaderType,
        sync_world::RenderEntity,
        view::RetainedViewEntity,
    },
};

#[test]
fn decal() {
    // The forward decal shader needs an inverse fade distance, even at zero depth.
    let images = default();
    for (depth_fade_factor, inverse) in [(0.25, 4.0), (0.0, 1000.0), (-0.5, 1000.0)] {
        let decal = ForwardDecalMaterialExt { depth_fade_factor };
        let uniform: ForwardDecalMaterialExtUniform = decal.as_bind_group_shader_type(&images);
        assert!((uniform.inv_depth_fade_factor - inverse).abs() < 0.001);
    }
    assert_eq!(ForwardDecalMaterialExt::alpha_mode(), None);
    assert!(!ForwardDecalMaterialExt::enable_prepass());
    assert!(!ForwardDecalMaterialExt::enable_oit());
    assert!(!ForwardDecalMaterialExt::enable_shadows());
}

#[test]
fn deferred_rendering() {
    let mut world = World::new();
    let deferred = world.spawn((Camera3d::default(), DeferredPrepass)).id();
    let forward = world.spawn(Camera3d::default()).id();
    world
        .run_system_once(insert_deferred_lighting_pass_id_component)
        .unwrap();
    assert!(world.get::<PbrDeferredLightingDepthId>(deferred).is_some());
    assert!(world.get::<PbrDeferredLightingDepthId>(forward).is_none());

    let mut glass = StandardMaterial {
        diffuse_transmission: 0.75,
        opaque_render_method: OpaqueRendererMethod::Auto,
        ..default()
    };
    assert_eq!(glass.opaque_render_method(), OpaqueRendererMethod::Forward);
    glass.opaque_render_method = OpaqueRendererMethod::Deferred;
    assert_eq!(glass.opaque_render_method(), OpaqueRendererMethod::Deferred);
}

#[test]
#[should_panic(expected = "MSAA is not supported when using OrderIndependentTransparency")]
fn order_independent_transparency() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Shader>()
        .add_plugins(OrderIndependentTransparencyPlugin);
    let camera = app.world_mut().spawn((Camera3d::default(), Msaa::Off)).id();
    app.update();
    app.world_mut().entity_mut(camera).insert((
        Camera3d::default(),
        OrderIndependentTransparencySettings {
            sorted_fragment_max_count: 6,
            ..default()
        },
    ));
    app.update();
    app.world_mut().entity_mut(camera).insert(Msaa::Sample4);
    app.update();
}

#[test]
fn irradiance_volumes() {
    let mut volume = IrradianceVolume {
        affects_lightmapped_meshes: false,
        ..default()
    };
    let bounds = Affine3A::from_scale_rotation_translation(
        Vec3::new(8.0, 3.0, 5.0),
        Quat::from_rotation_y(0.5),
        Vec3::new(3.0, 1.0, -2.0),
    );
    assert_eq!(volume.get_world_from_light_matrix(&bounds), bounds);
    assert!(!volume.flags(&()).contains(RenderLightProbeFlags::AFFECTS_LIGHTMAPPED_MESH_DIFFUSE));
    volume.affects_lightmapped_meshes = true;
    assert!(volume.flags(&()).contains(RenderLightProbeFlags::AFFECTS_LIGHTMAPPED_MESH_DIFFUSE));
}

#[test]
fn reflection_probes() {
    // Cubemap rotation affects the sampling frame but not the probe's center or extents.
    let probe = EnvironmentMapLight {
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        ..default()
    };
    let center = Vec3::new(3.0, 2.0, -1.0);
    let bounds = Affine3A::from_scale_rotation_translation(
        Vec3::new(8.0, 4.0, 2.0),
        Quat::IDENTITY,
        center,
    );
    let rotated = probe.get_world_from_light_matrix(&bounds);
    assert!(rotated.transform_point3(Vec3::ZERO).abs_diff_eq(center, 1e-5));
    assert!(rotated.transform_vector3(Vec3::Z).abs_diff_eq(Vec3::X * 8.0, 1e-5));
    assert!(rotated.transform_vector3(Vec3::X).abs_diff_eq(Vec3::NEG_Z * 2.0, 1e-5));
}

#[test]
fn pccm() {
    let mut world = World::new();
    let probe = world.spawn((LightProbe::default(), EnvironmentMapLight::default())).id();
    let sky = world.spawn(EnvironmentMapLight::default()).id();
    let disabled = world.spawn((
        LightProbe::default(),
        EnvironmentMapLight::default(),
        ParallaxCorrection::None,
    )).id();
    world.run_system_once(automatically_add_parallax_correction_components).unwrap();
    assert!(matches!(world.get::<ParallaxCorrection>(probe), Some(ParallaxCorrection::Auto)));
    assert!(world.get::<ParallaxCorrection>(sky).is_none());
    let map = world.get::<EnvironmentMapLight>(probe).unwrap();
    let disabled = world.get::<ParallaxCorrection>(disabled).unwrap();
    assert!(!map.flags(&Some(disabled)).contains(RenderLightProbeFlags::ENABLE_PARALLAX_CORRECTION));
    let custom = ParallaxCorrection::Custom(Vec3::new(2.0, 1.0, 0.5));
    assert!(map.flags(&Some(&custom)).contains(RenderLightProbeFlags::ENABLE_PARALLAX_CORRECTION));
    assert_eq!(
        map.parallax_correction_bounds(&Some(&custom)),
        Vec3::new(2.0, 1.0, 0.5)
    );
}

#[test]
fn ssr() {
    let mut world = World::new();
    let camera = world.spawn(Camera3d::default()).id();
    assert!(world.get::<DeferredPrepass>(camera).is_none());
    world.entity_mut(camera).insert(ScreenSpaceReflections {
        linear_steps: 29,
        min_perceptual_roughness: 0.1..0.25,
        ..default()
    });
    assert!(world.get::<DepthPrepass>(camera).is_some());
    assert!(world.get::<DeferredPrepass>(camera).is_some());
}

#[test]
fn occlusion_culling() {
    let camera = RetainedViewEntity::new(Entity::PLACEHOLDER.into(), None, 0);
    let mut buffers = default();
    for enabled in [false, true, false] {
        let work = get_or_create_work_item_buffer::<MeshUniform>(&mut buffers, camera, false, enabled);
        let PreprocessWorkItemBuffers::Indirect { gpu_occlusion_culling, .. } = work else {
            panic!("indirect drawing must retain indirect work buffers");
        };
        assert_eq!(gpu_occlusion_culling.is_some(), enabled);
    }
    let direct = RetainedViewEntity::new(Entity::PLACEHOLDER.into(), None, 1);
    assert!(matches!(
        get_or_create_work_item_buffer::<MeshUniform>(&mut buffers, direct, true, true),
        PreprocessWorkItemBuffers::Direct(_)
    ));
}

#[test]
fn mirror() {
    let source = Transform::from_xyz(1.0, 0.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y);
    let reflected = Transform::from_matrix(
        Mat4::from_mat3a(reflection_matrix(Vec3::NEG_Z)) * source.to_matrix(),
    );
    assert!(reflected.translation.abs_diff_eq(Vec3::new(1.0, 0.0, -3.0), 1e-5));
    assert!(reflected.to_matrix().determinant() < 0.0);
    // With an oblique near plane, the same world depth can be in front of
    // the mirror on the left and behind it on the right (reverse-Z).
    let view = reflected.to_matrix().inverse();
    let normal = view.transform_vector3(Vec3::Z);
    let projection = PerspectiveProjection {
        near_clip_plane: normal.extend(-3.0),
        ..default()
    };
    let clip = projection.get_clip_from_view() * view;
    for x in [-0.5, 0.5] {
        assert!((clip.project_point3(vec3(x, 0.0, 0.0)).z - 1.0).abs() < 1e-5);
        assert!(clip.project_point3(vec3(x, 0.0, -0.1)).z > 1.0);
        assert!(clip.project_point3(vec3(x, 0.0, 0.1)).z < 1.0);
    }
}

// Use Bevy's real Extract parameters, but drive just the CPU systems with two worlds.
fn render_world() -> World {
    let mut render = World::new();
    render.init_resource::<MainWorld>();
    render.init_resource::<RenderClusteredDecals>();
    render
}

fn spawn_visible(render: &mut World, bundle: impl Bundle) -> (Entity, Entity) {
    let target = render.spawn_empty().id();
    let mut main = render.resource_mut::<MainWorld>();
    let mut source = main.spawn((RenderEntity::from(target), bundle));
    source.get_mut::<ViewVisibility>().unwrap().set_visible();
    (source.id(), target)
}

#[test]
fn clustered_decals() {
    let mut render = render_world();
    let mut images = Assets::<Image>::default();
    let texture = images.add(Image::default());
    let (source, target) = spawn_visible(&mut render, ClusteredDecal {
        base_color_texture: Some(texture.clone()),
        ..default()
    });
    render.run_system_once(extract_decals).unwrap();
    let batch = render.resource::<RenderClusteredDecals>();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch.get(target), Some(0));
    assert_eq!(batch.binding_index_to_textures, [texture.id()]);
    render.resource_mut::<MainWorld>().entity_mut(source).insert(ViewVisibility::default());
    render.run_system_once(extract_decals).unwrap();
    let batch = render.resource::<RenderClusteredDecals>();
    assert!(batch.is_empty());
    assert!(batch.binding_index_to_textures.is_empty());
    assert!(batch.get(target).is_none());
}

#[test]
fn clustered_decal_maps() {
    let mut render = render_world();
    let mut images = Assets::<Image>::default();
    let [base, normal, metallic, glow] = std::array::from_fn(|_| images.add(Image::default()));
    let decal = ClusteredDecal {
        base_color_texture: Some(base.clone()),
        normal_map_texture: Some(normal.clone()),
        metallic_roughness_texture: Some(metallic.clone()),
        emissive_texture: Some(glow.clone()),
        ..default()
    };
    spawn_visible(&mut render, decal.clone());
    spawn_visible(&mut render, decal);
    render.run_system_once(extract_decals).unwrap();
    let batch = render.resource::<RenderClusteredDecals>();
    assert_eq!(batch.len(), 2);
    assert_eq!(batch.binding_index_to_textures, [base.id(), normal.id(), metallic.id(), glow.id()]);
}

#[test]
fn light_textures() {
    let mut render = render_world();
    let mut images = Assets::<Image>::default();
    let projected = images.add(Image::default());
    let cube = images.add(Image::default());
    let (_, spot) = spawn_visible(&mut render, SpotLightTexture {
        image: projected.clone(),
    });
    let (_, sun) = spawn_visible(&mut render, DirectionalLightTexture {
        image: projected.clone(),
        tiled: true,
    });
    let (_, point) = spawn_visible(&mut render, PointLightTexture {
        image: cube.clone(),
        cubemap_layout: CubemapLayout::CrossHorizontal,
    });
    render.run_system_once(extract_decals).unwrap();
    let batch = render.resource::<RenderClusteredDecals>();
    assert_eq!(batch.len(), 3);
    assert_eq!(batch.binding_index_to_textures, [projected.id(), cube.id()]);
    assert_ne!(batch.get(spot), batch.get(sun));
    assert!(batch.get(point).is_some());
}

#[test]
fn mixed_lighting() {
    let mut render = render_world();
    {
        let mut main = render.resource_mut::<MainWorld>();
        main.init_resource::<PointLightShadowMap>();
        main.init_resource::<DirectionalLightShadowMap>();
    }
    let (_, sun) = spawn_visible(&mut render, DirectionalLight {
        affects_lightmapped_mesh_diffuse: false,
        illuminance: 1100.0,
        ..default()
    });
    let (_, lamp) = spawn_visible(&mut render, PointLight {
        affects_lightmapped_mesh_diffuse: true,
        intensity: 800.0,
        ..default()
    });
    render.run_system_once(extract_lights).unwrap();
    let sun = render.get::<ExtractedDirectionalLight>(sun).unwrap();
    let lamp = render.get::<ExtractedPointLight>(lamp).unwrap();
    assert!(!sun.affects_lightmapped_mesh_diffuse);
    assert!(lamp.affects_lightmapped_mesh_diffuse);
    assert_eq!(sun.illuminance, 1100.0);
    assert!((lamp.intensity * 4.0 * std::f32::consts::PI - 800.0).abs() < 0.001);
}

#[test]
fn lightmaps() {
    let atlas = Lightmap {
        uv_rect: Rect::new(0.25, 0.5, 0.75, 1.0),
        image: default(),
        bicubic_sampling: true,
    };
    let transforms = MeshTransforms {
        world_from_local: Affine3A::IDENTITY.into(),
        previous_world_from_local: Affine3A::IDENTITY.into(),
        flags: 0,
    };
    let uniform = MeshUniform::new(
        &transforms,
        0,
        5u32.into(),
        Some((7u32.into(), atlas.uv_rect)),
        None,
        None,
        None,
        None,
    );
    // Each UV pair is quantized to two UNORM16 values in one word.
    assert_eq!(uniform.lightmap_uv_rect, uvec2(0x8000_4000, 0xffff_bfff));
    assert_eq!(uniform.material_and_lightmap_bind_group_slot, (7 << 16) | 5);
}
