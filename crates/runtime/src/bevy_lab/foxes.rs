//! Procedural fox shared by the animation examples and the crowd stress test.
use bevy::{
    animation::{AnimatedBy, AnimationTargetId, animated_field},
    asset::RenderAssetUsages,
    camera::{RenderTarget, visibility::{DynamicSkinnedMeshBounds, RenderLayers}},
    mesh::{
        PrimitiveTopology, VertexAttributeValues,
        skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
    },
    prelude::*,
    render::render_resource::TextureFormat,
};
use std::{f32::consts::{PI, TAU}, time::Duration};

#[derive(Component)]
struct Lane {
    speed: f32,
    paused: bool,
}

#[derive(Component, Default)]
struct Meter {
    count: usize,
    frames: u32,
    seconds: f32,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, run.run_if(any_with_component::<Playback>));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "many_foxes" {
        return false;
    }
    commands.queue(move |world: &mut World| setup(world, root));
    true
}

fn run(
    time: Res<Time>,
    real: Res<Time<Real>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut lanes: Query<(&mut Lane, &mut Transform)>,
    mut players: Query<(&mut Playback, &mut AnimationPlayer, &mut AnimationTransitions)>,
    mut meters: Query<(&mut Meter, &mut Text)>,
) {
    for (mut lane, mut transform) in &mut lanes {
        if let Some(keys) = keys.as_deref() {
            if keys.just_pressed(KeyCode::Space) {
                lane.paused = !lane.paused;
            }
            lane.speed *= speed_factor(keys);
        }
        if !lane.paused {
            transform.rotate_y(lane.speed * time.delta_secs());
        }
    }
    if let Some(keys) = keys.as_deref().filter(|keys| keys.get_just_pressed().next().is_some()) {
        for (mut playback, mut player, mut transitions) in &mut players {
            playback.control(keys, &mut player, &mut transitions);
        }
    }
    for (mut meter, mut text) in &mut meters {
        meter.seconds += real.delta_secs();
        meter.frames += 1;
        if meter.seconds >= 0.5 {
            let fps = meter.frames as f32 / meter.seconds;
            text.0 = format!("{} foxes   •   {fps:.1} FPS", meter.count);
            meter.seconds = 0.;
            meter.frames = 0;
        }
    }
}

fn asset<T: Asset>(world: &mut World, value: T) -> Handle<T> {
    world.resource_mut::<Assets<T>>().add(value)
}

fn layer() -> RenderLayers {
    RenderLayers::layer(55)
}

fn setup(world: &mut World, root: Entity) {
    if world.get_entity(root).is_err()
        || !world.contains_resource::<Assets<Image>>()
        || !world.contains_resource::<Assets<Mesh>>()
        || !world.contains_resource::<Assets<StandardMaterial>>()
        || !world.contains_resource::<Assets<AnimationClip>>()
        || !world.contains_resource::<Assets<AnimationGraph>>()
        || !world.contains_resource::<Assets<SkinnedMeshInverseBindposes>>()
    {
        return;
    }
    let target = asset(world, Image::new_target_texture(
        1120, 630, TextureFormat::Rgba8Unorm, Some(TextureFormat::Rgba8UnormSrgb),
    ));
    world.spawn((
        ImageNode::new(target.clone()).with_mode(NodeImageMode::Stretch),
        Node { width: percent(100), height: percent(100), ..default() },
        ChildOf(root),
    ));
    world.spawn((
        Camera3d::default(),
        Camera { order: -1, ..default() },
        RenderTarget::Image(target.into()),
        Transform::from_xyz(6., 6.5, 29.).looking_at(Vec3::new(0., 0., 18.), Vec3::Y),
        layer(),
        ChildOf(root),
    ));
    world.spawn((
        DirectionalLight { illuminance: 10500., shadow_maps_enabled: true, ..default() },
        Transform::from_xyz(4., 8., 3.).looking_at(Vec3::ZERO, Vec3::Y),
        layer(),
        ChildOf(root),
    ));
    let floor = asset(world, Plane3d::default().mesh().size(200., 200.).build());
    let grass = asset(world, StandardMaterial::from(Color::srgb(0.15, 0.36, 0.32)));
    world.spawn((Mesh3d(floor), MeshMaterial3d(grass), layer(), ChildOf(root)));

    let model = Fox::new(world);
    let (graph, nodes) = gait_graph(world);
    let graph = asset(world, graph);
    let mut count = 0;
    for row in 0..11 {
        let n = 8 + row * 4;
        let radius = n as f32 * 3.5 / TAU;
        let speed = 1. + (row % 3) as f32 * 0.08;
        let direction = if row % 2 == 0 { 1. } else { -1. };
        let lane = world.spawn((
            Lane { speed: direction * 2.8 * speed / radius, paused: false },
            Transform::default(),
            Visibility::default(),
            ChildOf(root),
        )).id();
        for i in 0..n {
            let angle = TAU * (i as f32 + row as f32 * 0.37) / n as f32;
            let (playback, mut player, transitions) = Playback::start(nodes);
            player.animation_mut(nodes[0]).unwrap()
                .set_speed(speed).set_seek_time((i as f32 * 0.37).fract());
            let fox = world.spawn((
                playback,
                player,
                transitions,
                AnimationGraphHandle(graph.clone()),
                Transform::from_xyz(radius * angle.sin(), 0., radius * angle.cos())
                    .with_rotation(Quat::from_rotation_y(angle + if direction < 0. { PI } else { 0. })),
                Visibility::default(),
                ChildOf(lane),
            )).id();
            model.attach(world, fox, layer());
            count += 1;
        }
    }
    world.spawn((
        Meter { count, ..default() },
        Text::new(format!("{count} foxes   •   measuring FPS")),
        TextFont { font_size: FontSize::Px(20.), ..default() },
        BackgroundColor(Color::srgba(0.02, 0.05, 0.08, 0.85)),
        Node {
            position_type: PositionType::Absolute,
            top: px(16), right: px(16), padding: UiRect::all(px(10)), ..default()
        },
        ChildOf(root),
    ));
}

// Model-space rest pivots; the distal tail follows the proximal joint.
const BONES: [(&str, Vec3, Option<usize>); 12] = [
    ("body", Vec3::ZERO, None),
    ("head", Vec3::new(0.53, 0.84, 0.), Some(0)),
    ("tail", Vec3::new(-0.55, 0.77, 0.), Some(0)),
    ("tip", Vec3::new(-1.19, 0.54, 0.), Some(2)),
    ("front_l", Vec3::new(0.44, 0.65, -0.15), Some(0)),
    ("front_r", Vec3::new(0.44, 0.65, 0.15), Some(0)),
    ("back_l", Vec3::new(-0.44, 0.65, -0.15), Some(0)),
    ("back_r", Vec3::new(-0.44, 0.65, 0.15), Some(0)),
    ("front_l_paw", Vec3::new(0.44, 0., -0.15), Some(4)),
    ("front_r_paw", Vec3::new(0.44, 0., 0.15), Some(5)),
    ("back_l_paw", Vec3::new(-0.44, 0., -0.15), Some(6)),
    ("back_r_paw", Vec3::new(-0.44, 0., 0.15), Some(7)),
];

pub(super) struct Fox {
    skin: Handle<Mesh>,
    fur: Handle<StandardMaterial>,
    inverse_bindposes: Handle<SkinnedMeshInverseBindposes>,
}

impl Fox {
    pub(super) fn new(world: &mut World) -> Self {
        let bind: Vec<_> = BONES.iter().map(|(_, p, _)| Mat4::from_translation(-*p)).collect();
        Self {
            skin: asset(world, fox_mesh()),
            fur: asset(world, StandardMaterial { perceptual_roughness: 0.95, ..default() }),
            inverse_bindposes: asset(world, SkinnedMeshInverseBindposes::from(bind)),
        }
    }

    pub(super) fn attach(&self, world: &mut World, fox: Entity, layers: RenderLayers) {
        let mut joints = Vec::with_capacity(BONES.len());
        for (i, &(name, pivot, parent)) in BONES.iter().enumerate() {
            let (ancestor, offset) = match parent {
                Some(p) => (joints[p], pivot - BONES[p].1),
                None => (fox, pivot),
            };
            joints.push(world.spawn((
                Name::new(name), target(i), AnimatedBy(fox),
                Transform::from_translation(offset), ChildOf(ancestor),
            )).id());
        }
        world.spawn((
            Mesh3d(self.skin.clone()),
            MeshMaterial3d(self.fur.clone()),
            SkinnedMesh { inverse_bindposes: self.inverse_bindposes.clone(), joints },
            DynamicSkinnedMeshBounds, layers, ChildOf(fox),
        ));
    }
}

fn target(i: usize) -> AnimationTargetId {
    AnimationTargetId::from_name(&Name::new(BONES[i].0))
}

const CONTACT: [f32; 4] = [0.625, 0.5, 0., 0.125];

pub(super) fn footsteps() -> impl Iterator<Item = (AnimationTargetId, f32)> {
    CONTACT.into_iter().enumerate().map(|(i, time)| (target(8 + i), time))
}

pub(super) fn mask_groups(graph: &mut AnimationGraph) {
    // Head, tail, then each leg with its paw (front L/R, back L/R).
    for (i, group) in [0, 0, 1, 1, 2, 3, 4, 5, 2, 3, 4, 5].into_iter().enumerate() {
        graph.add_target_to_mask_group(target(i), group);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Gait {
    Run,
    Walk,
    Survey,
}

pub(super) fn gait_graph(world: &mut World) -> (AnimationGraph, [AnimationNodeIndex; 3]) {
    let mut graph = AnimationGraph::new();
    let nodes = [Gait::Run, Gait::Walk, Gait::Survey].map(|gait| {
        graph.add_clip(asset(world, gait.clip()), 1., graph.root)
    });
    (graph, nodes)
}

impl Gait {
    pub(super) fn clip(self) -> AnimationClip {
        let mut clip = AnimationClip::default();
        let duration = match self {
            Self::Run => 1.,
            Self::Walk => 1.5,
            Self::Survey => 3.,
        };
        for i in 1..BONES.len() {
            let rotations = (0..=32).map(|frame| {
                let t = frame as f32 / 32.;
                let wave = (TAU * t).sin();
                let rotation = match i {
                    1 => match self {
                        Self::Survey => Quat::from_rotation_y(wave * 0.85),
                        Self::Walk => Quat::from_rotation_z(wave * 0.08),
                        Self::Run => Quat::from_rotation_z(-0.18 + wave * 0.15),
                    },
                    2 | 3 => {
                        let amplitude = match self {
                            Self::Survey => 0.6,
                            Self::Walk => 0.28,
                            Self::Run => 0.12,
                        };
                        Quat::from_rotation_y((TAU * t - 0.5 * (i - 2) as f32).sin() * amplitude)
                    }
                    _ => {
                        let leg = i % 4;
                        let angle = match self {
                            Self::Run => -(TAU * (t - CONTACT[leg])).sin() * 0.83,
                            Self::Walk => wave * if leg == 0 || leg == 3 { 0.44 } else { -0.44 },
                            Self::Survey => 0.,
                        };
                        // Counter-rotate the paws so the soles stay horizontal.
                        Quat::from_rotation_z(if i < 8 { angle } else { -angle })
                    }
                };
                (t * duration, rotation)
            });
            clip.add_curve_to_target(target(i), AnimatableCurve::new(
                animated_field!(Transform::rotation),
                UnevenSampleAutoCurve::new(rotations).unwrap(),
            ));
        }
        clip
    }
}

#[derive(Component)]
pub(super) struct Playback {
    nodes: [AnimationNodeIndex; 3],
    current: usize,
}

fn speed_factor(keys: &ButtonInput<KeyCode>) -> f32 {
    if keys.just_pressed(KeyCode::ArrowUp) {
        1.2
    } else if keys.just_pressed(KeyCode::ArrowDown) {
        1. / 1.2
    } else {
        1.
    }
}

impl Playback {
    pub(super) fn start(nodes: [AnimationNodeIndex; 3]) -> (Self, AnimationPlayer, AnimationTransitions) {
        let mut player = AnimationPlayer::default();
        let mut transitions = AnimationTransitions::new();
        transitions.play(&mut player, nodes[0], Duration::ZERO).repeat();
        (Self { nodes, current: 0 }, player, transitions)
    }

    fn control(
        &mut self,
        keys: &ButtonInput<KeyCode>,
        player: &mut AnimationPlayer,
        transitions: &mut AnimationTransitions,
    ) {
        if keys.just_pressed(KeyCode::Space) {
            if player.all_paused() {
                player.resume_all();
            } else {
                player.pause_all();
            }
        }
        player.adjust_speeds(speed_factor(keys));
        if keys.just_pressed(KeyCode::ArrowLeft) {
            player.seek_all_by(-0.1);
        }
        if keys.just_pressed(KeyCode::ArrowRight) {
            player.seek_all_by(0.1);
        }
        if keys.just_pressed(KeyCode::Enter) {
            let paused = player.all_paused();
            let speed = player.animation(self.nodes[self.current]).unwrap().speed();
            player.resume_all();
            self.current = (self.current + 1) % self.nodes.len();
            transitions.play(player, self.nodes[self.current], Duration::from_millis(250))
                .repeat().set_speed(speed);
            if paused {
                player.pause_all();
            }
        }
        let active = player.animation_mut(self.nodes[self.current]).unwrap();
        for (key, count) in [(KeyCode::Digit1, 1), (KeyCode::Digit2, 2), (KeyCode::Digit3, 3)] {
            if keys.just_pressed(key) {
                active.set_repeat(bevy::animation::RepeatAnimation::Count(count)).replay();
            }
        }
        if keys.just_pressed(KeyCode::KeyL) {
            active.repeat().replay();
        }
    }
}

#[derive(Default)]
struct Skin {
    vertices: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    joints: Vec<[u16; 4]>,
}

impl Skin {
    // A tapered prism between two cross sections, rigidly weighted to one bone.
    fn part(&mut self, joint: usize, color: [f32; 4], a: Vec3, b: Vec3, r: Vec2, s: Vec2) {
        let d = b - a;
        let up = Vec3::new(-d.y, d.x, 0.).normalize();
        let section = |p: Vec3, size: Vec2| {
            let u = up * size.x;
            let v = Vec3::Z * size.y;
            [p - u - v, p + u - v, p + u + v, p - u + v]
        };
        let start = section(a, r);
        let end = section(b, s);
        let mut quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
            for vertex in [a, b, c, a, c, d] {
                self.vertices.push(vertex.to_array());
                self.colors.push(color);
                self.joints.push([joint as u16, 0, 0, 0]);
            }
        };
        quad(start[3], start[2], start[1], start[0]);
        quad(end[0], end[1], end[2], end[3]);
        for i in 0..4 {
            let j = (i + 1) % 4;
            quad(start[i], start[j], end[j], end[i]);
        }
    }
}

fn fox_mesh() -> Mesh {
    let mut skin = Skin::default();
    let orange = [0.93, 0.19, 0.025, 1.];
    let cream = [1., 0.91, 0.73, 1.];
    let black = [0.026, 0.014, 0.02, 1.];
    let v = Vec3::new;
    let r = Vec2::new;
    skin.part(0, orange, v(-0.62, 0.72, 0.), v(0.56, 0.77, 0.), r(0.26, 0.25), r(0.29, 0.24));
    skin.part(0, cream, v(0.43, 0.5, 0.), v(0.63, 0.92, 0.), r(0.12, 0.18), r(0.14, 0.21));
    skin.part(1, orange, v(0.46, 1., 0.), v(0.96, 1., 0.), r(0.25, 0.31), r(0.2, 0.25));
    skin.part(1, cream, v(0.67, 0.87, 0.), v(1.27, 0.9, 0.), r(0.14, 0.32), r(0.06, 0.085));
    skin.part(1, orange, v(0.94, 1., 0.), v(1.29, 0.93, 0.), r(0.1, 0.19), r(0.05, 0.085));
    skin.part(1, black, v(1.26, 0.93, 0.), v(1.35, 0.94, 0.), r(0.068, 0.09), r(0.045, 0.07));
    for side in [-1., 1.] {
        let z = side * 0.2;
        skin.part(1, orange, v(0.66, 1.19, z), v(0.59, 1.47, z), r(0.12, 0.13), r(0.052, 0.055));
        skin.part(1, black, v(0.59, 1.47, z), v(0.56, 1.59, z), r(0.053, 0.056), r(0.01, 0.01));
        skin.part(1, black, v(0.91, 1.06, z), v(0.985, 1.06, z), r(0.046, 0.066), r(0.046, 0.066));
    }
    skin.part(2, orange, BONES[2].1, BONES[3].1, r(0.12, 0.12), r(0.21, 0.18));
    skin.part(3, cream, BONES[3].1, v(-1.67, 0.63, 0.), r(0.21, 0.18), r(0.04, 0.04));
    for i in 4..8 {
        let hip = BONES[i].1;
        let paw = BONES[i + 4].1;
        let ankle = hip - Vec3::Y * 0.38;
        skin.part(i, orange, hip, ankle, r(0.13, 0.088), r(0.07, 0.063));
        skin.part(i, black, ankle, paw + Vec3::Y * 0.045, r(0.07, 0.063), r(0.085, 0.06));
        skin.part(i + 4, black, paw + v(-0.07, 0.05, 0.), paw + v(0.14, 0.05, 0.),
            r(0.05, 0.065), r(0.05, 0.065));
    }
    let weights = vec![[1_f32, 0., 0., 0.]; skin.vertices.len()];
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, skin.vertices)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, skin.colors)
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(skin.joints))
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights)
        .with_computed_flat_normals()
        .with_generated_skinned_mesh_bounds()
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crowd_shares_skin_not_joints_and_despawns_with_root() {
        let mut app = App::new();
        plugin(&mut app);
        app.update();
        let world = app.world_mut();
        let root = world.spawn((Node::default(), Transform::default())).id();
        assert!(spawn("many_foxes", root, &mut world.commands()));
        world.flush();
        assert!(world.query::<&Camera3d>().iter(world).next().is_none());
        world.despawn(root);

        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<AnimationClip>>();
        world.init_resource::<Assets<AnimationGraph>>();
        world.init_resource::<Assets<SkinnedMeshInverseBindposes>>();
        // In Bevy 0.20 resources themselves occupy entities. Compare the
        // populated asset world before and after the scene's lifetime.
        let before = world.entities().count_spawned();
        let root = world.spawn((Node::default(), Transform::default())).id();
        setup(world, root);
        let mut rigs = world.query::<(&Mesh3d, &SkinnedMesh)>();
        let mut joints = std::collections::HashSet::new();
        let first = rigs.iter(world).next().unwrap().0.0.id();
        for (mesh, skin) in rigs.iter(world) {
            assert_eq!(mesh.0.id(), first);
            assert_eq!(skin.joints.len(), BONES.len());
            assert!(skin.joints.iter().all(|&joint| joints.insert(joint)));
        }
        let players = world.query::<&AnimationPlayer>().iter(world).count();
        assert!(players > 200);
        assert_eq!(joints.len(), players * BONES.len());
        world.despawn(root);
        world.flush();
        assert_eq!(world.entities().count_spawned(), before);
    }
}
