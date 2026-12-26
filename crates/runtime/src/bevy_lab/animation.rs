//! Procedural counterparts to Bevy's animation examples. No scene loader is
//! needed: the vertices, bind poses, clips and animation targets are built here.
use std::f32::consts::TAU;

use super::foxes::{self, Fox, Gait, Playback};

use bevy::{
    animation::{
        AnimatedBy, AnimationEvent, AnimationTargetId,
        gltf_curves::WideLinearKeyframeCurve,
    },
    camera::{RenderTarget, visibility::{DynamicSkinnedMeshBounds, RenderLayers}},
    mesh::{
        VertexAttributeValues,
        morph::{MeshMorphWeights, MorphAttributes},
        skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
    },
    prelude::*,
    render::render_resource::TextureFormat,
};

pub(super) fn plugin(app: &mut App) {
    app.add_observer(show_cue)
        .add_observer(footstep)
        .add_systems(
            Update,
            (colors, fade, cycle_materials, sway, controls, sparks)
                .run_if(resource_exists::<Time>),
        );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let setup: fn(&mut World, Entity) = match id {
        "animation_events" => messages,
        "color_animation" => swatches,
        "animated_material" => |w, r| stage(w, r, cubes),
        "morph_targets" => |w, r| stage(w, r, morph),
        "custom_skinned_mesh" => |w, r| stage(w, r, columns),
        "animated_mesh" => |w, r| stage(w, r, |w, s| fox(w, s, Demo::Walk)),
        "animated_mesh_control" => |w, r| stage(w, r, |w, s| fox(w, s, Demo::Control)),
        "animated_mesh_events" => |w, r| stage(w, r, |w, s| fox(w, s, Demo::Footsteps)),
        "blend_graph" => |w, r| stage(w, r, |w, s| fox(w, s, Demo::Blend)),
        "animation_masks" => |w, r| stage(w, r, |w, s| fox(w, s, Demo::Masks)),
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_ok() {
            setup(world, root);
        }
    });
    true
}

fn asset<A: Asset>(world: &mut World, value: A) -> Handle<A> {
    world.resource_mut::<Assets<A>>().add(value)
}

fn animation_assets(world: &World) -> bool {
    world.contains_resource::<Assets<AnimationClip>>()
        && world.contains_resource::<Assets<AnimationGraph>>()
}

fn play(world: &mut World, entity: Entity, clip: AnimationClip) {
    let (graph, node) = AnimationGraph::from_clip(asset(world, clip));
    let mut player = AnimationPlayer::default();
    player.play(node).repeat();
    let graph = asset(world, graph);
    world.entity_mut(entity).insert((player, AnimationGraphHandle(graph)));
}

#[derive(AnimationEvent, Clone)]
struct Cue(&'static str, Color);

#[derive(Component)]
struct CueText;

fn messages(world: &mut World, root: Entity) {
    if !animation_assets(world) {
        return;
    }
    let mut clip = AnimationClip::default();
    for (i, (word, hue)) in [("Ready", 178.), ("Set", 43.), ("Go!", 345.)]
        .into_iter()
        .enumerate()
    {
        clip.add_event(i as f32 + 0.01, Cue(word, Color::hsl(hue, 0.95, 0.68)));
    }
    clip.set_duration(3.);
    let panel = world.spawn((
        Node {
            width: percent(100),
            height: percent(100),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        ChildOf(root),
    )).id();
    let text = world.spawn((
        Text::new("Ready"),
        CueText,
        TextFont { font_size: FontSize::Px(86.), ..default() },
        TextColor(Color::WHITE),
        ChildOf(panel),
    )).id();
    play(world, text, clip);
}

fn show_cue(cue: On<Cue>, mut text: Query<(&mut Text, &mut TextColor)>) {
    if let Ok((mut word, mut color)) = text.get_mut(cue.trigger().target) {
        word.0 = cue.0.into();
        color.0 = cue.1;
    }
}

fn fade(time: Res<Time>, mut text: Query<&mut TextColor, With<CueText>>) {
    for mut color in &mut text {
        let alpha = (color.0.alpha() - time.delta_secs()).max(0.);
        color.0.set_alpha(alpha);
    }
}

#[derive(Component)]
struct Swatch(usize);

fn swatches(world: &mut World, root: Entity) {
    for (i, name) in ["Linear RGB", "sRGB", "OKLab", "HSL", "OKLCH"].into_iter().enumerate() {
        let row = world.spawn((
            Node {
                position_type: PositionType::Absolute,
                top: percent(14. + 14. * i as f32),
                left: percent(10),
                width: percent(80),
                height: percent(10),
                align_items: AlignItems::Center,
                ..default()
            },
            ChildOf(root),
        )).id();
        world.spawn((Text::new(name), ChildOf(row)));
        world.spawn((
            Swatch(i),
            Node {
                position_type: PositionType::Absolute,
                width: percent(20),
                height: percent(100),
                border_radius: BorderRadius::all(px(12)),
                ..default()
            },
            BackgroundColor(Color::WHITE),
            ChildOf(row),
        ));
    }
}

fn colors(time: Res<Time>, mut q: Query<(&Swatch, &mut Node, &mut BackgroundColor)>) {
    let keys = [
        LinearRgba::rgb(0.04, 0.86, 1.),
        LinearRgba::rgb(1., 0.05, 0.22),
        LinearRgba::rgb(1., 0.86, 0.01),
        LinearRgba::rgb(0.05, 0.07, 1.),
    ];
    let phase = time.elapsed_secs() * 0.65;
    let i = phase as usize % keys.len();
    let (a, b, t) = (keys[i], keys[(i + 1) % keys.len()], phase.fract());
    for (space, mut node, mut color) in &mut q {
        node.left = percent(52. - 28. * (phase * TAU / 4.).cos());
        color.0 = match space.0 {
            0 => a.mix(&b, t).into(),
            1 => Srgba::from(a).mix(&b.into(), t).into(),
            2 => Oklaba::from(a).mix(&b.into(), t).into(),
            3 => Hsla::from(a).mix(&b.into(), t).into(),
            _ => Oklcha::from(a).mix(&b.into(), t).into(),
        };
    }
}

// Non-UI transforms must not inherit a UI transform. The linked relationship
// also drops the offscreen camera, every bone and all strong asset handles
// when the host removes the lab, including while a burst is still alive.
#[derive(Component)]
#[relationship(relationship_target = Stages)]
struct StageOf(Entity);

#[derive(Component)]
#[relationship_target(relationship = StageOf, linked_spawn)]
struct Stages(Vec<Entity>);

fn layer() -> RenderLayers {
    RenderLayers::layer(27)
}

fn stage(world: &mut World, root: Entity, build: impl FnOnce(&mut World, Entity)) {
    if !world.contains_resource::<Assets<Image>>()
        || !world.contains_resource::<Assets<Mesh>>()
        || !world.contains_resource::<Assets<StandardMaterial>>()
    {
        return;
    }
    let stage = world.spawn((StageOf(root), Transform::default(), Visibility::default())).id();
    let target = asset(world, Image::new_target_texture(
        960, 540, TextureFormat::Rgba8Unorm, Some(TextureFormat::Rgba8UnormSrgb),
    ));
    world.spawn((
        ImageNode::new(target.clone()).with_mode(NodeImageMode::Stretch),
        Node { width: percent(100), height: percent(100), ..default() },
        ChildOf(root),
    ));
    world.spawn((
        Camera3d::default(),
        Camera {
            order: -1,
            clear_color: ClearColorConfig::Custom(Color::srgb(0.035, 0.06, 0.115)),
            ..default()
        },
        RenderTarget::Image(target.into()),
        Transform::from_xyz(2.7, 1.6, 5.2).looking_at(Vec3::ZERO, Vec3::Y),
        layer(),
        ChildOf(stage),
    ));
    world.spawn((
        DirectionalLight { illuminance: 8500., ..default() },
        Transform::from_xyz(3., 6., 4.).looking_at(Vec3::ZERO, Vec3::Y),
        layer(),
        ChildOf(stage),
    ));
    build(world, stage);
}

fn surface(world: &mut World, color: Color) -> Handle<StandardMaterial> {
    asset(world, StandardMaterial { base_color: color, ..default() })
}

fn shape(
    world: &mut World,
    parent: Entity,
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    position: Vec3,
) -> Entity {
    world.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::from_translation(position),
        layer(),
        ChildOf(parent),
    )).id()
}

#[derive(Component)]
struct Hue(f32);

fn cubes(world: &mut World, stage: Entity) {
    let mesh = asset(world, Mesh::from(Cuboid::from_length(0.72)));
    for i in 0..9 {
        let hue = i as f32 * 137.507_77;
        let material = surface(world, Color::hsl(hue, 0.95, 0.55));
        let position = Vec3::new((i % 3) as f32 - 1., 0., (i / 3) as f32 - 1.);
        let cube = shape(world, stage, mesh.clone(), material, position);
        world.entity_mut(cube).insert(Hue(hue));
    }
}

fn cycle_materials(
    time: Res<Time>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    cubes: Query<(&Hue, &MeshMaterial3d<StandardMaterial>)>,
) {
    let Some(mut materials) = materials else { return };
    for (hue, handle) in &cubes {
        if let Some(mut mat) = materials.get_mut(&handle.0) {
            mat.base_color = Color::hsl((hue.0 + time.elapsed_secs() * 100.) % 360., 0.95, 0.55);
        }
    }
}

fn positions(mesh: &Mesh) -> &[[f32; 3]] {
    let Some(VertexAttributeValues::Float32x3(vertices)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else { unreachable!("procedural primitives use Float32x3 positions") };
    vertices
}

fn morph(world: &mut World, stage: Entity) {
    if !animation_assets(world) {
        return;
    }
    let mut mesh = Sphere::new(1.).mesh().uv(48, 32);
    let mut squash = Vec::new();
    let mut twist = Vec::new();
    for &v in positions(&mesh) {
        let p = Vec3::from(v);
        let scale = Vec3::new(1.45, 0.5, 1.45);
        squash.push(MorphAttributes::new(p * scale - p, (p / scale).normalize() - p, Vec3::ZERO));
        let angle = p.z.atan2(p.x) * 5. + p.y * 4.;
        let delta = p * (0.42 * angle.sin() * (1. - p.y * p.y));
        twist.push(MorphAttributes::new(delta, Vec3::ZERO, Vec3::ZERO));
    }
    mesh.set_morph_targets([squash, twist].concat());
    let mesh = asset(world, mesh);
    let material = surface(world, Color::srgb(0.04, 0.88, 0.82));
    let entity = shape(world, stage, mesh.clone(), material, Vec3::ZERO);
    let target = AnimationTargetId::from_name(&Name::new("Gel"));
    world.entity_mut(entity).insert((
        target,
        AnimatedBy(entity),
        MorphWeights::new(vec![0., 0.], Some(mesh)).unwrap(),
        MeshMorphWeights::Reference(entity),
    ));
    let mut clip = AnimationClip::default();
    let curve = WideLinearKeyframeCurve::new(
        [0., 1., 2., 3., 4.],
        [0., 0., 1., 0., 0., 1., 0.5, 0.8, 0., 0.],
    ).unwrap();
    clip.add_curve_to_target(target, WeightsCurve(curve));
    play(world, entity, clip);
}

#[derive(Component)]
struct Bend(f32);

fn columns(world: &mut World, stage: Entity) {
    if !world.contains_resource::<Assets<SkinnedMeshInverseBindposes>>() {
        return;
    }
    let mut mesh = Cylinder::new(0.25, 2.6).mesh().segments(24).build();
    let weights: Vec<_> = positions(&mesh).iter().map(|v| {
        let w = (0.5 + v[1] * 0.75).clamp(0., 1.);
        [1. - w, w, 0., 0.]
    }).collect();
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_JOINT_INDEX,
        VertexAttributeValues::Uint16x4(vec![[0, 1, 0, 0]; weights.len()]),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights);
    let mesh = asset(world, mesh.with_generated_skinned_mesh_bounds().unwrap());
    let poses = asset(world, SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY; 2]));
    for i in -3..=3 {
        let x = i as f32;
        let base = world.spawn((Transform::from_xyz(x * 0.88, 0., 0.), ChildOf(stage))).id();
        let tip = world.spawn((Bend(x), Transform::default(), ChildOf(base))).id();
        let mat = surface(world, Color::hsl(165. + x * 22., 0.88, 0.59));
        let entity = shape(world, stage, mesh.clone(), mat, Vec3::ZERO);
        world.entity_mut(entity).insert((
            SkinnedMesh { inverse_bindposes: poses.clone(), joints: vec![base, tip] },
            DynamicSkinnedMeshBounds,
        ));
    }
}

fn sway(time: Res<Time>, mut q: Query<(&Bend, &mut Transform)>) {
    for (phase, mut joint) in &mut q {
        joint.rotation = Quat::from_rotation_z((time.elapsed_secs() * 2. - phase.0 * 0.65).sin());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Demo {
    Walk,
    Control,
    Footsteps,
    Blend,
    Masks,
}

#[derive(Component)]
struct Rig {
    demo: Demo,
    nodes: [AnimationNodeIndex; 3],
    weights: [f32; 3],
}

fn fox(world: &mut World, stage: Entity, demo: Demo) {
    if !animation_assets(world) || !world.contains_resource::<Assets<SkinnedMeshInverseBindposes>>() {
        return;
    }
    let player = world.spawn((
        Transform::from_xyz(0., -0.85, 0.).with_scale(Vec3::splat(1.35)),
        Visibility::default(),
        ChildOf(stage),
    )).id();
    Fox::new(world).attach(world, player, layer());
    let dark = surface(world, Color::srgb(0.035, 0.08, 0.18));
    let pad = asset(world, Mesh::from(Cylinder::new(2., 0.12)));
    shape(world, stage, pad, dark, Vec3::NEG_Y * 0.91);

    if matches!(demo, Demo::Walk | Demo::Footsteps) {
        let gait = if demo == Demo::Walk { Gait::Walk } else { Gait::Run };
        let mut clip = gait.clip();
        if demo == Demo::Footsteps {
            for (paw, time) in foxes::footsteps() {
                clip.add_event_to_target(paw, time, Step);
            }
            let bead = asset(world, Mesh::from(Sphere::new(0.04)));
            let amber = surface(world, Color::srgb(1., 0.62, 0.06));
            world.entity_mut(player).insert(Foot { stage, bead, amber });
        }
        play(world, player, clip);
        return;
    }
    let (mut graph, nodes) = foxes::gait_graph(world);
    let mut controller = AnimationPlayer::default();
    let weights = [0.25, 0.5, 0.25];
    match demo {
        Demo::Blend => {
            for (node, weight) in nodes.into_iter().zip(weights) {
                controller.play(node).repeat().set_weight(weight);
            }
        }
        Demo::Masks => {
            foxes::mask_groups(&mut graph);
            // Survey with the head and tail, walk with all four legs.
            graph.get_mut(nodes[1]).unwrap().mask = 0b000011;
            graph.get_mut(nodes[2]).unwrap().mask = 0b111100;
            controller.play(nodes[1]).repeat();
            controller.play(nodes[2]).repeat();
        }
        Demo::Control => {
            let graph = asset(world, graph);
            world.entity_mut(player).insert((Playback::start(nodes), AnimationGraphHandle(graph)));
            return;
        }
        Demo::Walk | Demo::Footsteps => unreachable!(),
    }
    let graph = asset(world, graph);
    world.entity_mut(player).insert((
        controller,
        AnimationGraphHandle(graph),
        Rig { demo, nodes, weights },
    ));
}

fn controls(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    graphs: Option<ResMut<Assets<AnimationGraph>>>,
    mut rigs: Query<(&mut Rig, &mut AnimationPlayer, &AnimationGraphHandle)>,
) {
    let (Some(keys), Some(mut graphs)) = (keys, graphs) else { return };
    for (mut rig, mut player, graph) in &mut rigs {
        let nodes = rig.nodes;
        let digits = [
            KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3,
            KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6,
        ];
        for (i, key) in digits.into_iter().enumerate() {
            if !keys.just_pressed(key) {
                continue;
            }
            match rig.demo {
                Demo::Blend if i < nodes.len() => {
                    rig.weights[i] = (rig.weights[i] + 0.25) % 1.25;
                    player.play(nodes[i]).set_weight(rig.weights[i]);
                }
                Demo::Masks => {
                    if let Some(mut graph) = graphs.get_mut(&graph.0) {
                        for &node in &nodes[1..] {
                            graph.get_mut(node).unwrap().mask ^= 1 << i;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[derive(AnimationEvent, Clone)]
struct Step;

#[derive(Component)]
struct Foot {
    stage: Entity,
    bead: Handle<Mesh>,
    amber: Handle<StandardMaterial>,
}

#[derive(Component)]
struct Spark(Vec3);

fn footstep(
    step: On<Step>,
    paws: Query<(&AnimatedBy, &GlobalTransform)>,
    feet: Query<&Foot>,
    mut commands: Commands,
) {
    let Ok((player, pose)) = paws.get(step.trigger().target) else { return };
    let Ok(foot) = feet.get(player.0) else { return };
    let origin = pose.translation();
    for i in 0..9 {
        let (x, z) = (i as f32 * TAU / 9.).sin_cos();
        commands.spawn((
            Spark(Vec3::new(x, 1.6, z)),
            Mesh3d(foot.bead.clone()),
            MeshMaterial3d(foot.amber.clone()),
            Transform::from_translation(origin),
            layer(),
            ChildOf(foot.stage),
        ));
    }
}

fn sparks(time: Res<Time>, mut q: Query<(Entity, &mut Spark, &mut Transform)>, mut commands: Commands) {
    let dt = time.delta_secs();
    for (entity, mut velocity, mut pose) in &mut q {
        pose.translation += velocity.0 * dt;
        velocity.0.y -= 5. * dt;
        pose.scale -= Vec3::splat(1.5 * dt);
        if pose.scale.x <= 0. {
            commands.entity(entity).try_despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn mount(world: &mut World, id: &str) -> Entity {
        let root = world.spawn(Node::default()).id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        root
    }

    #[test]
    fn stage_lifetime_follows_ui_even_without_render_plugins() {
        let mut app = App::new();
        plugin(&mut app);
        app.update(); // No Time, input or asset resources.
        let world = app.world_mut();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<AnimationGraph>>();
        world.init_resource::<Assets<AnimationClip>>();
        world.init_resource::<Assets<SkinnedMeshInverseBindposes>>();
        let before = world.entities().count_spawned();
        for id in [
            "animated_mesh", "animated_mesh_events", "animated_mesh_control",
            "blend_graph", "animation_masks", "custom_skinned_mesh",
            "morph_targets", "animated_material",
        ] {
            let root = mount(world, id);
            assert!(world.get::<Stages>(root).is_some(), "{id}");
            assert_eq!(world.query::<&Camera3d>().iter(world).count(), 1, "{id}");
            assert!(world.query::<&Mesh3d>().iter(world).count() > 0, "{id}");
            world.despawn(root);
            world.flush();
            assert_eq!(world.entities().count_spawned(), before, "{id}");
        }
    }

    fn animation_app() -> App {
        let mut app = App::new();
        app.add_plugins((
            crate::HeadlessPlugin {
                timestep: Duration::from_millis(100),
                ..default()
            },
            AssetPlugin::default(),
            AnimationPlugin,
        ))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<SkinnedMeshInverseBindposes>()
        .init_asset::<StandardMaterial>();
        plugin(&mut app);
        foxes::plugin(&mut app);
        app
    }

    #[test]
    fn a_single_fox_handles_playback_without_the_crowd() {
        let mut app = animation_app();
        mount(app.world_mut(), "animated_mesh_control");
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::Space);
        keys.press(KeyCode::ArrowUp);
        keys.press(KeyCode::Enter);
        app.insert_resource(keys);
        app.update();
        let world = app.world_mut();
        let player = world.query::<&AnimationPlayer>().single(world).unwrap();
        assert!(player.all_paused());
        assert_eq!(player.playing_animations().count(), 2);
        assert!(player.playing_animations().all(|(_, clip)| clip.speed() > 1.));
    }

    #[test]
    fn running_fox_emits_paw_sparks_only_in_the_events_demo() {
        let mut app = animation_app();
        for (id, expected) in [("animated_mesh", false), ("animated_mesh_events", true)] {
            let root = mount(app.world_mut(), id);
            for _ in 0..8 {
                app.update();
            }
            let world = app.world_mut();
            assert_eq!(world.query::<&Spark>().iter(world).next().is_some(), expected, "{id}");
            world.despawn(root);
            world.flush();
        }
    }

    #[test]
    fn native_animation_schedule_drives_the_mesh_weights_and_timed_text() {
        let mut app = animation_app();
        let gel = mount(app.world_mut(), "morph_targets");
        let cues = mount(app.world_mut(), "animation_events");
        for _ in 0..14 {
            app.update();
        }
        let world = app.world_mut();
        let weights = world.query::<&MorphWeights>().single(world).unwrap();
        assert!(weights.weights().iter().any(|w| *w > 0.));
        assert_eq!(world.query::<&Text>().single(world).unwrap().0, "Set");
        world.despawn(gel);
        world.despawn(cues);
        for _ in 0..6 {
            app.update();
        }
        assert!(app.world().resource::<Assets<Mesh>>().is_empty());
        assert!(app.world().resource::<Assets<Image>>().is_empty());
        assert!(app.world().resource::<Assets<AnimationClip>>().is_empty());
        assert!(app.world().resource::<Assets<AnimationGraph>>().is_empty());
    }
}
