//! Small CPU fixtures for the stress tests and large-scene examples. No renderer,
//! native window, or external scene downloads.

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use arcana_runtime::HeadlessPlugin;
use bevy::{
    animation::{
        AnimatedBy, AnimationTargetId, animated_field, gltf_curves::WideLinearKeyframeCurve,
    },
    asset::io::{
        AssetSourceBuilder, AssetSourceId,
        memory::{Dir, MemoryAssetReader},
    },
    camera::{
        CameraPlugin, CameraUpdateSystems, RenderTarget, primitives::Aabb,
        visibility::VisibilityRange,
    },
    ecs::query::QueryBuilder,
    gltf::GltfPlugin,
    light::{
        CascadeShadowConfigBuilder, LightPlugin,
        cascade::Cascades,
        cluster::{ClusterableObjects, Clusters, GlobalClusterSettings},
    },
    mesh::{MeshPlugin, morph::MorphWeights},
    prelude::*,
    render::{
        camera::camera_system,
        render_resource::{Extent3d, TextureDimension, TextureFormat},
        texture::ManualTextureViews,
    },
    window::WindowPlugin,
    world_serialization::WorldSerializationPlugin,
};

fn scene() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        WindowPlugin { primary_window: None, ..default() },
        TransformPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
        bevy::gizmos::GizmoPlugin,
        LightPlugin,
    ))
    .init_resource::<ManualTextureViews>()
    .insert_resource(GlobalClusterSettings {
        supports_storage_buffers: true,
        clustered_decals_are_usable: false,
        gpu_clustering: None,
        max_uniform_buffer_clusterable_objects: 256,
        view_cluster_bindings_max_indices: 16384,
    })
    .add_systems(PostUpdate, camera_system.in_set(CameraUpdateSystems));
    app
}

fn camera(app: &mut App, position: Vec3) -> Entity {
    app.world_mut()
        .spawn((
            Camera3d::default(),
            RenderTarget::None { size: UVec2::new(320, 240) },
            Transform::from_translation(position),
        ))
        .id()
}

#[test]
fn many_cameras_lights() {
    let mut app = scene();
    let mut views = vec![];
    for i in 0..8 {
        let origin = Vec3::X * (32 * i) as f32;
        let view = camera(&mut app, origin);
        let lights: HashSet<_> = [-1., 0., 1.]
            .map(|x| {
                app.world_mut()
                    .spawn((
                        PointLight { range: 0.75, ..default() },
                        Transform::from_translation(origin + Vec3::new(x, 0., -6.)),
                    ))
                    .id()
            })
            .into_iter()
            .collect();
        views.push((view, lights));
    }
    app.update();
    let clustered = |app: &App, view| {
        let clusters = app.world().get::<Clusters>(view).unwrap();
        let ClusterableObjects::Cpu(cells) = &clusters.clusterable_objects else {
            panic!("expected CPU clusters");
        };
        cells.iter().flat_map(|cell| cell.iter().copied()).collect::<HashSet<_>>()
    };
    for (view, lights) in &views {
        assert_eq!(&clustered(&app, *view), lights);
    }
    app.world_mut().get_mut::<Transform>(views[0].0).unwrap().translation.x = 32.;
    app.update();
    assert_eq!(clustered(&app, views[0].0), views[1].1);
}

#[test]
fn many_components() {
    #[derive(Component)]
    struct Column<const I: usize>;

    // Build the access sets at runtime, retaining typed insertions so this
    // doesn't need the benchmark's unsafe raw-pointer component writes.
    let mut world = World::new();
    let rows: Vec<_> = (0..128).map(|_| world.spawn_empty().id()).collect();
    let mut ids = vec![];
    macro_rules! columns {
        ($($i:literal),*) => {$({
            ids.push(world.register_component::<Column<$i>>());
            for &row in rows.iter().skip($i).step_by(4) {
                world.entity_mut(row).insert(Column::<$i>);
            }
        })*};
    }
    columns!(
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
        16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31
    );
    for i in 0..28 {
        let mut query = QueryBuilder::<Entity>::new(&mut world)
            .with_id(ids[i])
            .without_id(ids[i + 4])
            .build();
        assert_eq!(query.single(&world).unwrap(), rows[i]);
    }
    let mut last = QueryBuilder::<Entity>::new(&mut world).with_id(ids[31]).build();
    assert_eq!(last.iter(&world).count(), 25);
    world.entity_mut(rows[31]).remove::<Column<31>>();
    world.entity_mut(rows[0]).insert(Column::<31>);
    assert!(last.get(&world, rows[31]).is_err());
    assert_eq!(last.get(&world, rows[0]).unwrap(), rows[0]);
}

#[test]
fn many_cubes() {
    let mut app = scene();
    let view = camera(&mut app, Vec3::ZERO);
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let mut banks = vec![];
    for z in [-10., 10.] {
        let parent = app.world_mut().spawn((Visibility::Inherited, Transform::from_xyz(0., 0., z))).id();
        let cubes: Vec<_> = (0..64)
            .map(|i| {
                app.world_mut()
                    .spawn((
                        ChildOf(parent),
                        Mesh3d(mesh.clone()),
                        Transform::from_xyz((i % 8) as f32 - 3.5, (i / 8) as f32 - 3.5, 0.),
                    ))
                    .id()
            })
            .collect();
        banks.push((parent, cubes));
    }
    let visible = |app: &App, index: usize| {
        banks[index].1.iter().filter(|&&cube| app.world().get::<ViewVisibility>(cube).unwrap().get()).count()
    };
    app.update();
    assert_eq!(app.world().get::<Aabb>(banks[0].1[0]).unwrap().half_extents.x, 0.5);
    assert_eq!((visible(&app, 0), visible(&app, 1)), (64, 0));
    app.world_mut().get_mut::<Transform>(view).unwrap().rotate_y(std::f32::consts::PI);
    app.update();
    assert_eq!((visible(&app, 0), visible(&app, 1)), (0, 64));
    app.world_mut().entity_mut(banks[1].0).insert(Visibility::Hidden);
    app.update();
    assert_eq!(visible(&app, 1), 0);
}

#[test]
fn bevy_city() {
    let mut app = scene();
    let view = camera(&mut app, Vec3::Z * 5.);
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    // Adjacent LODs overlap for two metres around each switch.
    let lods = [(0.0..0.0, 9.0..11.0), (9.0..11.0, 19.0..21.0), (19.0..21.0, 99.0..101.0)]
        .map(|(start_margin, end_margin)| {
            app.world_mut()
                .spawn((
                    Mesh3d(mesh.clone()),
                    VisibilityRange { start_margin, end_margin, use_aabb: false },
                ))
                .id()
        });
    for (distance, expected) in [
        (5., [true, false, false]),
        (10., [true, true, false]),
        (15., [false, true, false]),
        (20., [false, true, true]),
        (25., [false, false, true]),
    ] {
        app.world_mut().get_mut::<Transform>(view).unwrap().translation.z = distance;
        app.update();
        assert_eq!(lods.map(|e| app.world().get::<ViewVisibility>(e).unwrap().get()), expected);
    }
}

#[test]
fn bistro() {
    let mut app = scene();
    let view = camera(&mut app, Vec3::ZERO);
    let sun = app.world_mut().spawn((
        DirectionalLight { shadow_maps_enabled: true, ..default() },
        CascadeShadowConfigBuilder { num_cascades: 4, maximum_distance: 100., ..default() }.build(),
        Transform::default().looking_to(Vec3::new(-1., -2., -1.), Vec3::Y),
    )).id();
    app.update();
    let cascades = &app.world().get::<Cascades>(sun).unwrap().cascades[&view];
    assert_eq!(cascades.len(), 4);
    assert!(cascades.windows(2).all(|pair| pair[0].texel_size < pair[1].texel_size));
    let first = cascades[0].clip_from_world;
    app.world_mut().get_mut::<Transform>(view).unwrap().translation.x = 5.;
    app.update();
    let updated = &app.world().get::<Cascades>(sun).unwrap().cascades[&view];
    assert_ne!(updated[0].clip_from_world, first);
    assert!(updated.iter().all(|cascade| cascade.clip_from_world.is_finite()));
}

fn animation(clip: AnimationClip) -> (App, AnimationGraphHandle, AnimationNodeIndex) {
    let mut app = App::new();
    app.add_plugins((
        HeadlessPlugin { timestep: Duration::from_millis(125), ..default() },
        TransformPlugin,
        AssetPlugin::default(),
        AnimationPlugin,
    ));
    let handle = app.world_mut().resource_mut::<Assets<AnimationClip>>().add(clip);
    let (graph, node) = AnimationGraph::from_clip(handle);
    let graph = app.world_mut().resource_mut::<Assets<AnimationGraph>>().add(graph);
    (app, AnimationGraphHandle(graph), node)
}

#[test]
fn many_foxes() {
    let target = AnimationTargetId::from_name(&Name::new("Paw"));
    let mut clip = AnimationClip::default();
    clip.add_curve_to_target(target, AnimatableCurve::new(
        animated_field!(Transform::translation),
        UnevenSampleAutoCurve::new([(0., Vec3::ZERO), (1., Vec3::X)]).unwrap(),
    ));
    let (mut app, graph, node) = animation(clip);
    let mut paws = vec![];
    for ring in 0..2 {
        let radius = 5. + 5. * ring as f32;
        let parent = app.world_mut().spawn(Transform::default()).id();
        for i in 0..16 {
            let phase = i as f32 / 16.;
            let mut player = AnimationPlayer::default();
            let active = player.play(node).repeat().set_seek_time(phase);
            if ring == 1 {
                active.pause();
            }
            let angle = std::f32::consts::TAU * phase;
            let fox = app.world_mut().spawn((
                player,
                graph.clone(),
                ChildOf(parent),
                Transform::from_xyz(radius * angle.cos(), 0., radius * angle.sin()),
            )).id();
            let paw = app.world_mut().spawn((target, AnimatedBy(fox), ChildOf(fox), Transform::default())).id();
            paws.push((paw, phase, ring));
        }
    }
    app.update();
    app.update();
    for (paw, phase, ring) in paws {
        let x = app.world().get::<Transform>(paw).unwrap().translation.x;
        let expected = if ring == 0 { (phase + 0.25) % 1. } else { phase };
        assert!((x - expected).abs() < 1e-5, "ring {ring}, phase {phase}, got {x}");
    }
}

#[test]
fn many_morph_targets() {
    let target = AnimationTargetId::from_name(&Name::new("Face"));
    let mut clip = AnimationClip::default();
    let weights = (0..64).map(|i| if i == 0 || i == 63 { 1. } else { 0. });
    let curve = WideLinearKeyframeCurve::new([0., 1.], weights).unwrap();
    clip.add_curve_to_target(target, WeightsCurve(curve));
    let (mut app, graph, node) = animation(clip);
    let faces = [0., 0.25, 0.5, 0.75].map(|phase| {
        let mut player = AnimationPlayer::default();
        player.play(node).set_seek_time(phase).pause();
        let root = app.world_mut().spawn((graph.clone(), player)).id();
        let face = app.world_mut().spawn((
            target, AnimatedBy(root), ChildOf(root), MorphWeights::new(vec![0.; 32], None).unwrap(),
        )).id();
        (face, phase)
    });
    app.update();
    app.update();
    for (face, phase) in faces {
        let weights = app.world().get::<MorphWeights>(face).unwrap().weights();
        assert_eq!(weights.len(), 32);
        assert_eq!((weights[0], weights[31]), (1. - phase, phase));
        assert!(weights[1..31].iter().all(|&weight| weight == 0.));
    }
}

#[test]
fn scene_viewer() {
    // Select the non-default scene, letting the glTF loader resolve the
    // hierarchy, projections and which of the two embedded cameras is active.
    let dir = Dir::default();
    dir.insert_asset_text(
        "tour.gltf".as_ref(),
        r#"{
            "asset":{"version":"2.0"},
            "scene":0,
            "scenes":[{"nodes":[0]},{"nodes":[1]}],
            "nodes":[
                {"name":"Unused"},
                {"translation":[3,4,5],"children":[2,3]},
                {"camera":0,"translation":[0,0,7]},
                {"camera":1,"translation":[0,2,0]}
            ],
            "cameras":[
                {"type":"perspective","perspective":{"yfov":0.9,"znear":0.2,"zfar":80}},
                {"type":"orthographic","orthographic":{"xmag":4,"ymag":3,"znear":0.1,"zfar":50}}
            ]
        }"#,
    );
    let mut app = App::new();
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: dir.clone() })),
    );
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        WorldSerializationPlugin,
        GltfPlugin::default(),
    ));
    app.finish();
    app.cleanup();
    let server = app.world().resource::<AssetServer>().clone();
    let level = server.load(GltfAssetLabel::Scene(1).from_asset("tour.gltf"));
    app.world_mut().spawn(WorldAssetRoot(level.clone()));
    let mut cameras = app.world_mut().query::<(&Camera, &Projection, &GlobalTransform)>();
    let deadline = Instant::now() + Duration::from_secs(5);
    while cameras.iter(app.world()).count() != 2 {
        app.update();
        assert!(Instant::now() < deadline, "{:?}", server.get_load_states(&level));
        std::thread::yield_now();
    }
    app.update();
    for (camera, projection, transform) in cameras.iter(app.world()) {
        match projection {
            Projection::Perspective(p) => {
                assert!(camera.is_active);
                assert_eq!((p.fov, p.near, p.far), (0.9, 0.2, 80.));
                assert_eq!(transform.translation(), Vec3::new(3., 4., 12.));
            }
            Projection::Orthographic(_) => {
                assert!(!camera.is_active);
                assert_eq!(transform.translation(), Vec3::new(3., 6., 5.));
            }
            Projection::Custom(_) => panic!("unexpected custom glTF projection"),
        }
    }
}

#[test]
fn zero_day() {
    // The film camera rides an animated rig. Rewinding the benchmark must
    // restore the entire transform chain, not just reset the playback cursor.
    let target = AnimationTargetId::from_name(&Name::new("CameraRig"));
    let mut clip = AnimationClip::default();
    clip.add_curve_to_target(
        target,
        AnimatableCurve::new(
            animated_field!(Transform::translation),
            UnevenSampleAutoCurve::new([(0., Vec3::ZERO), (1., Vec3::Z * -8.)]).unwrap(),
        ),
    );
    let (mut app, graph, node) = animation(clip);
    let mut player = AnimationPlayer::default();
    player.play(node).repeat();
    let root = app.world_mut().spawn((graph, player)).id();
    let rig = app.world_mut().spawn((target, AnimatedBy(root), Transform::default())).id();
    let camera = app.world_mut().spawn((
        Camera3d::default(),
        Transform::from_xyz(0., 2., 0.),
        ChildOf(rig),
    )).id();
    app.update();
    app.update();
    let position = |app: &App| app.world().get::<GlobalTransform>(camera).unwrap().translation();
    assert_eq!(position(&app), Vec3::new(0., 2., -2.));
    app.world_mut().get_mut::<AnimationPlayer>(root).unwrap().play(node).pause().replay();
    app.update();
    assert_eq!(position(&app), Vec3::new(0., 2., 0.));
    app.world_mut().get_mut::<AnimationPlayer>(root).unwrap().resume_all();
    app.update();
    assert_eq!(position(&app), Vec3::new(0., 2., -1.));
}

#[test]
fn mipmap_generator() {
    // Exercise the CPU conversion path, including a non-square texture where
    // the shorter axis reaches one texel before the last level.
    let mut source = Image::new_fill(
        Extent3d { width: 8, height: 4, ..default() },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    for y in 0..4 {
        for x in 0..4 {
            source.set_color_at(x, y, Color::linear_rgb(1., 0., 0.)).unwrap();
        }
    }
    let mut level = source.clone().try_into_dynamic().unwrap();
    let desc = &mut source.texture_descriptor;
    desc.mip_level_count = desc.size.max_mips(desc.dimension);
    assert_eq!(desc.mip_level_count, 4);
    for n in 1..desc.mip_level_count {
        let size = desc.mip_level_size(n).unwrap();
        level = level.thumbnail_exact(size.width, size.height);
        let mip = Image::from_dynamic(level.clone(), true, default());
        assert_eq!(mip.texture_descriptor.format, desc.format);
        source.data.as_mut().unwrap().extend(mip.data.unwrap());
    }
    let data = source.data.unwrap();
    assert_eq!(data.len(), (8 * 4 + 4 * 2 + 2 + 1) * 4);
    // Conversion through the floating-point resize may truncate by one level.
    let expected = [255, 0, 0, 255, 0, 0, 0, 255, 128, 0, 0, 255];
    assert!(data[data.len() - 12..].iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1));
}

#[test]
fn caldera_hotel() {
    // The hotel remaps material textures to a pool of BC7 color and BC5
    // normal maps. Exercise the compressed mip layout and shared asset updates.
    let mut textures = Assets::<Image>::default();
    let [color, normal] = [TextureFormat::Bc7RgbaUnormSrgb, TextureFormat::Bc5RgUnorm].map(|format| {
        let mut image = Image::new_uninit(
            Extent3d { width: 32, height: 32, ..default() },
            TextureDimension::D2,
            format,
            default(),
        );
        assert!(image.is_compressed());
        let desc = &mut image.texture_descriptor;
        desc.mip_level_count = 3;
        let bytes: u32 = (0..desc.mip_level_count)
            .map(|level| {
                let size = desc.mip_level_size(level).unwrap();
                let (w, h) = format.block_dimensions();
                (size.width / w) * (size.height / h) * format.block_copy_size(None).unwrap()
            })
            .sum();
        assert_eq!(bytes, 1344);
        image.data = Some(vec![0; bytes as usize]);
        textures.add(image)
    });
    let mut materials = Assets::<StandardMaterial>::default();
    let shared = materials.add(StandardMaterial {
        base_color_texture: Some(Handle::default()),
        normal_map_texture: Some(Handle::default()),
        ..default()
    });
    let plain = materials.add(StandardMaterial::default());
    let mut world = World::new();
    for _ in 0..32 {
        world.spawn(MeshMaterial3d(shared.clone()));
    }
    for (_, material) in materials.iter_mut() {
        if let Some(texture) = &mut material.base_color_texture {
            *texture = color.clone();
        }
        if let Some(texture) = &mut material.normal_map_texture {
            *texture = normal.clone();
        }
    }
    for handle in world.query::<&MeshMaterial3d<StandardMaterial>>().iter(&world) {
        let material = materials.get(&handle.0).unwrap();
        let color = textures.get(material.base_color_texture.as_ref().unwrap()).unwrap();
        let normal = textures.get(material.normal_map_texture.as_ref().unwrap()).unwrap();
        assert!(color.texture_descriptor.format.is_srgb());
        assert!(!normal.texture_descriptor.format.is_srgb());
    }
    assert!(materials.get(&plain).unwrap().base_color_texture.is_none());
}
