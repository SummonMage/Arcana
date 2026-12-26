//! Queue IDs follow Bevy's Animation examples. Exercise the 0.20.1 animation
//! schedule without a renderer or a checkout of Bevy's example assets.
use arcana_runtime::HeadlessPlugin;
use bevy::{
    animation::{
        animated_field, AnimationEvent, AnimatedBy, AnimationTargetId,
        RepeatAnimation,
    },
    asset::io::{
        memory::{Dir, MemoryAssetReader},
        AssetSourceBuilder, AssetSourceId,
    },
    camera::{
        primitives::Aabb,
        visibility::{DynamicSkinnedMeshBounds, VisibilityPlugin},
    },
    gltf::GltfPlugin,
    mesh::{
        morph::MorphWeights,
        skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
        MeshPlugin, PrimitiveTopology, VertexAttributeValues,
    },
    prelude::*,
    world_serialization::WorldSerializationPlugin,
};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(125);

fn animation_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        HeadlessPlugin { timestep: TICK, ..default() },
        TransformPlugin,
        AssetPlugin::default(),
        AnimationPlugin,
    ));
    app
}

// A triangle with one joint and one morph target. The two glTF channels
// animate different nodes of the same player over one second.
fn rig_assets() -> Dir {
    let root = Dir::default();
    let mut bytes = Vec::new();
    for values in [
        &[0., 0., 0., 1., 0., 0., 0., 1., 0.][..], // positions
        &[0.; 3], // twelve zero bytes: three sets of four u8 joint indices
        &[1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.],
        &[0., 0., 0., 0., 0., 0., 0., 1., 0.], // position deltas
        &[0., 1.], // times
        &[0., 0., 0., 2., 0., 0.], // foot translations
        &[0., 1.], // morph weights
    ] {
        bytes.extend(values.iter().copied().flat_map(f32::to_le_bytes));
    }
    root.insert_asset("rig.bin".as_ref(), bytes);
    root.insert_asset("rig.gltf".as_ref(), r#"{
        "asset":{"version":"2.0"},
        "buffers":[{"uri":"rig.bin","byteLength":172}],
        "bufferViews":[
            {"buffer":0,"byteOffset":0,"byteLength":36},
            {"buffer":0,"byteOffset":36,"byteLength":12},
            {"buffer":0,"byteOffset":48,"byteLength":48},
            {"buffer":0,"byteOffset":96,"byteLength":36},
            {"buffer":0,"byteOffset":132,"byteLength":8},
            {"buffer":0,"byteOffset":140,"byteLength":24},
            {"buffer":0,"byteOffset":164,"byteLength":8}
        ],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"},
            {"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"},
            {"bufferView":3,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[0,1,0]},
            {"bufferView":4,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]},
            {"bufferView":5,"componentType":5126,"count":2,"type":"VEC3"},
            {"bufferView":6,"componentType":5126,"count":2,"type":"SCALAR"}
        ],
        "scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"name":"Rig","children":[1,2]},{"name":"Foot"},{"name":"Face","mesh":0,"skin":0}],
        "skins":[{"joints":[1]}],
        "meshes":[{"weights":[0],"primitives":[{
            "attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2},"targets":[{"POSITION":3}]
        }]}],
        "animations":[{
            "samplers":[{"input":4,"output":5},{"input":4,"output":6}],
            "channels":[
                {"sampler":0,"target":{"node":1,"path":"translation"}},
                {"sampler":1,"target":{"node":2,"path":"weights"}}
            ]
        }]
    }"#.as_bytes());
    root
}

struct Rig {
    app: App,
    player: Entity,
    foot: Entity,
    clip: Handle<AnimationClip>,
}

fn rig() -> Rig {
    let root = rig_assets();
    let mut app = App::new();
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: root.clone() })),
    )
    .add_plugins((
        HeadlessPlugin { timestep: TICK, ..default() },
        TransformPlugin,
        AssetPlugin::default(),
        MeshPlugin,
        WorldSerializationPlugin,
        AnimationPlugin,
        GltfPlugin::default(),
    ))
    .init_asset::<Image>()
    .init_asset::<StandardMaterial>();
    app.finish();
    app.cleanup();
    let server = app.world().resource::<AssetServer>().clone();
    let clip = server.load(GltfAssetLabel::Animation(0).from_asset("rig.gltf"));
    let scene = server.load(GltfAssetLabel::Scene(0).from_asset("rig.gltf"));
    app.world_mut().spawn(WorldAssetRoot(scene.clone()));
    let start = Instant::now();
    let mut players = app.world_mut().query_filtered::<Entity, With<AnimationPlayer>>();
    loop {
        app.update();
        if let Ok(player) = players.single(app.world()) {
            let foot = app.world_mut().query::<&SkinnedMesh>().single(app.world()).unwrap().joints[0];
            assert_eq!(app.world().get::<AnimatedBy>(foot).unwrap().0, player);
            return Rig { app, player, foot, clip };
        }
        assert!(start.elapsed() < Duration::from_secs(5), "scene: {:?}, clip: {:?}",
            server.load_state(&scene), server.load_state(&clip));
        std::thread::yield_now();
    }
}

fn play(app: &mut App, player: Entity, clip: Handle<AnimationClip>) -> AnimationNodeIndex {
    let (graph, node) = AnimationGraph::from_clip(clip);
    let handle = app.world_mut().add_asset(graph);
    // AnimationPlugin processes new graph assets on the next PostUpdate.
    app.update();
    let mut entity = app.world_mut().entity_mut(player);
    entity.insert(AnimationGraphHandle(handle));
    entity.get_mut::<AnimationPlayer>().unwrap().play(node).repeat();
    node
}

fn foot_x(rig: &Rig) -> f32 {
    rig.app.world().get::<GlobalTransform>(rig.foot).unwrap().translation().x
}

#[test]
fn animated_mesh() {
    let mut rig = rig();
    play(&mut rig.app, rig.player, rig.clip.clone());
    rig.app.update();
    assert_eq!(foot_x(&rig), 0.25);
    for _ in 0..8 {
        rig.app.update();
    }
    assert_eq!(foot_x(&rig), 0.25);
}

#[test]
fn morph_targets() {
    let mut rig = rig();
    play(&mut rig.app, rig.player, rig.clip.clone());
    let mut weights = rig.app.world_mut().query::<&MorphWeights>();
    assert_eq!(weights.single(rig.app.world()).unwrap().weights(), &[0.]);
    for _ in 0..4 {
        rig.app.update();
    }
    assert_eq!(weights.single(rig.app.world()).unwrap().weights(), &[0.5]);
}

#[derive(AnimationEvent, Clone)]
struct Step;

#[test]
fn animated_mesh_events() {
    let mut rig = rig();
    let target = *rig.app.world().get::<AnimationTargetId>(rig.foot).unwrap();
    let mut clip = rig.app.world().resource::<Assets<AnimationClip>>()
        .get(&rig.clip).unwrap().clone();
    clip.add_event_to_target(target, 0.1875, Step);
    let clip = rig.app.world_mut().add_asset(clip);
    #[derive(Component)]
    struct Footprint;
    rig.app.add_observer(|step: On<Step>, mut commands: Commands| {
        commands.entity(step.trigger().target).insert(Footprint);
    });
    let node = play(&mut rig.app, rig.player, clip);
    rig.app.update();
    assert!(rig.app.world().get::<Footprint>(rig.foot).is_none());
    // The first graph evaluation may wait a frame for asset events.
    for _ in 0..3 {
        rig.app.update();
    }
    let time = rig.app.world().get::<AnimationPlayer>(rig.player).unwrap()
        .animation(node).unwrap().seek_time();
    assert!((0.1875..1.0).contains(&time), "seek time: {time}");
    assert!(rig.app.world().get::<Footprint>(rig.foot).is_some());
    assert!(rig.app.world().get::<Footprint>(rig.player).is_none());
}

#[test]
fn animation_masks() {
    let mut rig = rig();
    let target = *rig.app.world().get::<AnimationTargetId>(rig.foot).unwrap();
    let (mut graph, node) = AnimationGraph::from_clip(rig.clip.clone());
    graph.add_target_to_mask_group(target, 0);
    graph.get_mut(node).unwrap().add_mask(1);
    let handle = rig.app.world_mut().add_asset(graph);
    rig.app.update();
    let mut player = rig.app.world_mut().entity_mut(rig.player);
    player.insert(AnimationGraphHandle(handle.clone()));
    player.get_mut::<AnimationPlayer>().unwrap().play(node);
    rig.app.update();
    let mut weights = rig.app.world_mut().query::<&MorphWeights>();
    assert_eq!(weights.single(rig.app.world()).unwrap().weights(), &[0.125]);
    assert_eq!(foot_x(&rig), 0.);
    rig.app.world_mut().resource_mut::<Assets<AnimationGraph>>()
        .get_mut(&handle).unwrap().get_mut(node).unwrap().remove_mask(1);
    rig.app.update();
    rig.app.update();
    assert_eq!(foot_x(&rig), 0.75);
}

fn pose(app: &mut App, target: AnimationTargetId, x: f32) -> Handle<AnimationClip> {
    let mut clip = AnimationClip::default();
    clip.add_curve_to_target(
        target,
        AnimatableCurve::new(
            animated_field!(Transform::translation),
            ConstantCurve::new(Interval::UNIT, Vec3::X * x),
        ),
    );
    app.world_mut().add_asset(clip)
}

#[test]
fn animated_mesh_control() {
    let mut rig = rig();
    let target = *rig.app.world().get::<AnimationTargetId>(rig.foot).unwrap();
    let idle = pose(&mut rig.app, target, 4.);
    let (graph, nodes) = AnimationGraph::from_clips([rig.clip.clone(), idle]);
    let graph = rig.app.world_mut().add_asset(graph);
    rig.app.update();
    let mut transitions = AnimationTransitions::new();
    let mut player = rig.app.world_mut().entity_mut(rig.player);
    player.insert(AnimationGraphHandle(graph));
    transitions.play(&mut player.get_mut::<AnimationPlayer>().unwrap(), nodes[0], Duration::ZERO)
        .set_speed(2.).set_repeat(RepeatAnimation::Count(2));
    player.insert(transitions);
    rig.app.update();
    assert_eq!(foot_x(&rig), 0.5);
    rig.app.world_mut().get_mut::<AnimationPlayer>(rig.player).unwrap().pause_all();
    rig.app.update();
    assert_eq!(foot_x(&rig), 0.5);
    rig.app.world_mut().get_mut::<AnimationPlayer>(rig.player).unwrap()
        .animation_mut(nodes[0]).unwrap().seek_to(0.75);
    rig.app.update();
    assert_eq!(foot_x(&rig), 1.5);
    rig.app.world_mut().get_mut::<AnimationPlayer>(rig.player).unwrap().resume_all();
    rig.app.update();
    assert_eq!(foot_x(&rig), 0.);

    let world = rig.app.world_mut();
    let (mut player, mut transitions) = world.query::<(&mut AnimationPlayer, &mut AnimationTransitions)>()
        .get_mut(world, rig.player).unwrap();
    transitions.play(&mut player, nodes[1], 2 * TICK);
    rig.app.update();
    assert!((0.5..4.).contains(&foot_x(&rig)));
    rig.app.update();
    assert_eq!(foot_x(&rig), 4.);
    assert!(!rig.app.world().get::<AnimationPlayer>(rig.player).unwrap().is_playing_animation(nodes[0]));
}

#[test]
fn blend_graph() {
    let mut rig = rig();
    let target = *rig.app.world().get::<AnimationTargetId>(rig.foot).unwrap();
    let mut graph = AnimationGraph::new();
    let nested = graph.add_blend(1., graph.root);
    let rest = graph.add_clip(pose(&mut rig.app, target, 0.), 1., graph.root);
    let walk = graph.add_clip(pose(&mut rig.app, target, 2.), 1., nested);
    let run = graph.add_clip(pose(&mut rig.app, target, 6.), 1., nested);
    let graph = rig.app.world_mut().add_asset(graph);
    rig.app.update();
    let mut player = rig.app.world_mut().entity_mut(rig.player);
    player.insert(AnimationGraphHandle(graph));
    for node in [rest, walk, run] {
        player.get_mut::<AnimationPlayer>().unwrap().play(node);
    }
    rig.app.update();
    // Rest gets half the weight, walk and run split the other half.
    assert_eq!(foot_x(&rig), 2.);
    rig.app.world_mut().get_mut::<AnimationPlayer>(rig.player).unwrap()
        .animation_mut(run).unwrap().set_weight(0.);
    rig.app.update();
    assert_eq!(foot_x(&rig), 1.);
}

#[derive(AnimationEvent, Clone)]
struct SetCaption(&'static str);

#[test]
fn animation_events() {
    let mut app = animation_app();
    let mut clip = AnimationClip::default();
    clip.add_event(0.0625, SetCaption("Hello"));
    clip.add_event(0.3125, SetCaption("World"));
    clip.set_duration(0.5);
    app.add_observer(|event: On<SetCaption>, mut captions: Query<&mut Text2d>| {
        captions.get_mut(event.trigger().target).unwrap().0 = event.0.to_owned();
    });
    let clip = app.world_mut().add_asset(clip);
    let player = app.world_mut().spawn((AnimationPlayer::default(), Text2d::default())).id();
    play(&mut app, player, clip);
    for expected in ["Hello", "Hello", "World", "World", "Hello"] {
        app.update();
        assert_eq!(app.world().get::<Text2d>(player).unwrap().0, expected);
    }
}

#[test]
fn color_animation() {
    let mut app = animation_app();
    // The same endpoints give different results in linear and sRGB space.
    let spline = CubicBezier::new([[
        LinearRgba::BLACK, LinearRgba::BLACK, LinearRgba::WHITE, LinearRgba::WHITE,
    ]]).to_curve().unwrap();
    let linear = app.world_mut().spawn(Sprite::default()).id();
    let mixed = app.world_mut().spawn(Sprite::default()).id();
    app.add_systems(Update, move |time: Res<Time>, mut sprites: Query<&mut Sprite>| {
        let t = time.elapsed_secs().fract();
        sprites.get_mut(linear).unwrap().color = spline.position(t).into();
        sprites.get_mut(mixed).unwrap().color = Srgba::BLACK.mix(&Srgba::WHITE, t).into();
    });
    // Ignore the clock's startup frames. Test the curve at a fixed time
    // rather than assuming asset/plugin initialization consumes a tick.
    for _ in 0..8 {
        app.update();
        if app.world().resource::<Time>().elapsed_secs() >= 0.5 {
            break;
        }
    }
    assert_eq!(app.world().resource::<Time>().elapsed_secs(), 0.5);
    let color = |id| app.world().get::<Sprite>(id).unwrap().color.to_linear();
    assert!((color(linear).red - 0.5).abs() < 0.0001, "{:?}", color(linear));
    assert!((color(mixed).red - 0.21404).abs() < 0.0001);
}

#[test]
fn custom_skinned_mesh() {
    let mut app = animation_app();
    app.add_plugins((MeshPlugin, VisibilityPlugin));
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]])
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![
            [0, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 0],
        ]))
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1., 0., 0., 0.]; 3]);
    mesh.generate_skinned_mesh_bounds().unwrap();
    let mesh = app.world_mut().add_asset(mesh);
    let inverse_bindposes = app.world_mut().add_asset(SkinnedMeshInverseBindposes::from(vec![
        Mat4::IDENTITY, Mat4::from_translation(-Vec3::Y),
    ]));
    let target = AnimationTargetId::from_name(&Name::new("Tip"));
    let base = app.world_mut().spawn((Transform::default(), AnimationPlayer::default())).id();
    let tip = app.world_mut().spawn((Transform::from_translation(Vec3::Y), ChildOf(base), target, AnimatedBy(base))).id();
    let skin = app.world_mut().spawn((
        Mesh3d(mesh), SkinnedMesh { inverse_bindposes, joints: vec![base, tip] },
        DynamicSkinnedMeshBounds,
    )).id();
    let mut clip = AnimationClip::default();
    clip.add_curve_to_target(target, AnimatableCurve::new(
        animated_field!(Transform::translation),
        UnevenSampleAutoCurve::new([(0., Vec3::Y), (1., Vec3::Y * 3.)]).unwrap(),
    ));
    let clip = app.world_mut().add_asset(clip);
    play(&mut app, base, clip);
    assert_eq!(app.world().get::<Aabb>(skin).unwrap().half_extents.y, 0.5);
    for _ in 0..4 {
        app.update();
    }
    let bounds = app.world().get::<Aabb>(skin).unwrap();
    assert_eq!(bounds.center.y, 1.);
    assert_eq!(bounds.half_extents.y, 1.);
}
