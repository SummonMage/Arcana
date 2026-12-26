//! Bounded interactive workloads, not benchmark scores.
use bevy::{
    asset::RenderAssetUsages,
    camera::{visibility::RenderLayers, CameraUpdateSystems, RenderTarget, ScalingMode, Viewport},
    gizmos::GizmoAsset,
    mesh::{
        morph::{MeshMorphWeights, MorphAttributes},
        VertexAttributeValues,
    },
    picking::hover::Hovered,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    text::TextBounds,
    ui_widgets::Button,
};
use std::f32::consts::TAU;

const LAYER: RenderLayers = RenderLayers::layer(27);

// The UI hierarchy owns the stage's lifetime, but not its transform or visibility.
#[derive(Component)]
#[relationship(relationship_target = Stages)]
struct StageOf(Entity);

#[derive(Component)]
#[relationship_target(relationship = StageOf, linked_spawn)]
struct Stages(Vec<Entity>);

#[derive(Component)]
struct View {
    camera: Entity,
    quadrant: Option<u32>,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (animate, update_bevymark, line_controls, flipbook, blend, channels, hover, reflow),
    )
    .add_systems(PostUpdate, follow.before(CameraUpdateSystems));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let load: fn(&mut World, Entity) = match id {
        "many_buttons" => |w, root| grid(w, root, Grid::Buttons),
        "many_gradients" => |w, root| grid(w, root, Grid::Gradients),
        "many_text" => |w, root| grid(w, root, Grid::Text),
        "many_glyphs" => glyphs,
        "bevymark" => |w, root| sprites(w, root, true),
        "many_sprites" => |w, root| sprites(w, root, false),
        "many_animated_sprites" => atlas,
        "many_components" => components,
        "transform_hierarchy" => chains,
        "many_gizmos" => lines,
        "many_text2d" => labels,
        "text_pipeline" => spans,
        "bevymark_3d" => |w, root| meshes(w, root, Scene::Bounce),
        "many_cubes" => |w, root| meshes(w, root, Scene::Cubes),
        "many_morph_targets" => |w, root| meshes(w, root, Scene::Morph),
        "many_cameras_lights" => |w, root| meshes(w, root, Scene::Lights),
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get::<Node>(root).is_some() {
            load(world, root);
        }
    });
    true
}

fn stage(world: &mut World, root: Entity, scene: Option<Scene>) -> Entity {
    let stage = world.spawn((StageOf(root), Transform::default(), Visibility::default())).id();
    let Some(&UiTargetCamera(camera)) = world.get::<UiTargetCamera>(root) else {
        return stage;
    };
    let split = scene == Some(Scene::Lights);
    for index in 0..if split { 4 } else { 1 } {
        let mut view = world.spawn((
            View { camera, quadrant: split.then_some(index) },
            Camera {
                is_active: false,
                // The 2D overlay can have its own main texture (different MSAA).
                // Clear that layer before compositing, rather than loading old frames.
                clear_color: if scene.is_none() {
                    ClearColorConfig::Custom(Color::NONE)
                } else {
                    ClearColorConfig::None
                },
                ..default()
            },
            Msaa::Off,
            LAYER,
            ChildOf(stage),
        ));
        if let Some(scene) = scene {
            view.insert(Camera3d::default());
            if split {
                view.insert(Motion::Orbit(index as f32 * TAU / 4.));
            } else {
                let eye = match scene {
                    Scene::Cubes => Vec3::new(0., 34., 24.),
                    _ => Vec3::new(0., 0., 22.),
                };
                view.insert(Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y));
            }
        } else {
            view.insert((
                Camera2d,
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::AutoMin { min_width: 1024., min_height: 576. },
                    ..OrthographicProjection::default_2d()
                }),
            ));
        }
    }
    stage
}

fn follow(
    sources: Query<(&Camera, Ref<RenderTarget>), Without<View>>,
    mut views: Query<(&View, &mut Camera, &mut RenderTarget)>,
) {
    for (view, mut camera, mut target) in &mut views {
        let Ok((source, original)) = sources.get(view.camera) else {
            camera.is_active = false;
            continue;
        };
        if original.is_changed() || target.is_added() {
            *target = (*original).clone();
        }
        camera.order = source.order + 1 + view.quadrant.unwrap_or(0) as isize;
        camera.is_active = source.is_active;
        if let Some(i) = view.quadrant {
            let Some(rect) = source.physical_viewport_rect().filter(|r| r.size().min_element() >= 2) else {
                camera.is_active = false;
                continue;
            };
            let tile = UVec2::new(i % 2, i / 2);
            let min = rect.size() * tile / 2;
            let max = rect.size() * (tile + UVec2::ONE) / 2;
            camera.viewport = Some(Viewport {
                physical_position: rect.min + min,
                physical_size: max - min,
                ..default()
            });
        } else {
            camera.viewport.clone_from(&source.viewport);
        }
    }
}

fn color(i: usize) -> Color {
    Color::hsl((185 + i * 13 % 180) as f32, 0.8, 0.62)
}

// Overlapping sprites are sorted by world z. Use the workload ordinal rather
// than letting equal-depth ties depend on entity extraction order after reload.
fn sprite_z(i: usize) -> f32 {
    i as f32 * 0.001
}

enum Grid {
    Buttons,
    Gradients,
    Text,
}

#[derive(Component)]
struct Idle(Color);

fn grid(world: &mut World, root: Entity, kind: Grid) {
    let (cols, rows): (usize, usize) = if matches!(kind, Grid::Text) { (12, 8) } else { (24, 12) };
    let parent = world.spawn((
        Node {
            width: percent(100),
            height: percent(100),
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::flex(cols as u16, 1.),
            grid_template_rows: RepeatedGridTrack::flex(rows as u16, 1.),
            ..default()
        },
        ChildOf(root),
    )).id();
    let cells = (0..cols * rows).map(|i| {
        let node = Node {
            margin: UiRect::all(px(1)),
            overflow: Overflow::clip(),
            ..default()
        };
        (i, (node, ChildOf(parent)))
    });
    match kind {
        Grid::Buttons => {
            world.spawn_batch(cells.map(|(i, cell)| {
                (cell, Button, Hovered::default(), Idle(color(i)), BackgroundColor(color(i)))
            }));
        }
        Grid::Gradients => {
            world.spawn_batch(cells.map(|(i, cell)| {
                let gradient = LinearGradient::new(
                    i as f32 * 0.17,
                    vec![
                        ColorStop::new(color(i), percent(0)),
                        ColorStop::new(color(i + 6), percent(50)),
                        ColorStop::new(Color::BLACK, percent(100)),
                    ],
                );
                (cell, BackgroundGradient::from(gradient))
            }));
        }
        Grid::Text => {
            world.spawn_batch(cells.map(|(i, cell)| {
                (cell, Text::new(format!("UI\n{i:02}")), TextColor(color(i)), TextFont::from_font_size(14.))
            }));
        }
    }
}

fn hover(mut buttons: Query<(&Hovered, &Idle, &mut BackgroundColor), Changed<Hovered>>) {
    for (hovered, idle, mut bg) in &mut buttons {
        bg.0 = if hovered.0 { Color::WHITE } else { idle.0 };
    }
}

fn glyphs(world: &mut World, root: Entity) {
    let mut text = String::new();
    for row in 0..64 {
        if row > 0 {
            text.push('\n');
        }
        for col in 0..64 {
            text.push(char::from(b'!' + (row * 7 + col) as u8 % 90));
        }
    }
    world.spawn((
        Text::new(text),
        TextFont::from_font_size(8.),
        Node { margin: UiRect::horizontal(Val::Auto), ..default() },
        ChildOf(root),
    ));
}

fn labels(world: &mut World, root: Entity) {
    let stage = stage(world, root, None);
    world.spawn_batch((0..256).map(|i| {
        let position = Vec3::new((i % 16) as f32 * 62. - 465., (i / 16) as f32 * 34. - 255., 0.);
        (
            Text2d::new(format!("{i:03}")),
            TextFont::from_font_size(18.),
            TextColor(color(i)),
            Transform::from_translation(position),
            Motion::Wave(position, i as f32),
            LAYER,
            ChildOf(stage),
        )
    }));
}

#[derive(Component)]
struct Reflow;

fn spans(world: &mut World, root: Entity) {
    let stage = stage(world, root, None);
    let text = world.spawn((Text2d::new(""), TextBounds::default(), Reflow, LAYER, ChildOf(stage))).id();
    world.spawn_batch((0..100).map(|i| (
        TextSpan::new(format!("Span {i:02} ")),
        TextColor(color(i)),
        TextFont::from_font_size(10. + (i % 12) as f32),
        ChildOf(text),
    )));
}

fn reflow(time: Option<Res<Time>>, mut bounds: Query<&mut TextBounds, With<Reflow>>) {
    let Some(time) = time else { return };
    for mut bounds in &mut bounds {
        bounds.width = Some(650. + 240. * time.elapsed_secs().sin());
    }
}

#[derive(Component)]
enum Motion {
    Bounce(Vec3, f32),
    Wave(Vec3, f32),
    Cube(f32),
    Spin(f32),
    Joint(f32),
    Orbit(f32),
}

fn animate(time: Option<Res<Time>>, mut query: Query<(&mut Motion, &mut Transform)>) {
    let Some(time) = time else { return };
    let t = time.elapsed_secs();
    let dt = time.delta_secs().min(0.05);
    for (mut motion, mut transform) in &mut query {
        match *motion {
            Motion::Bounce(ref mut velocity, unit) => {
                velocity.y -= 500. * unit * dt;
                transform.translation += *velocity * dt;
                let p = &mut transform.translation;
                if p.x.abs() > 486. * unit {
                    p.x = p.x.signum() * 486. * unit;
                    velocity.x = -velocity.x;
                }
                if p.y < -260. * unit {
                    p.y = -260. * unit;
                    velocity.y = velocity.y.abs().min(700. * unit);
                }
                if p.y > 260. * unit {
                    p.y = 260. * unit;
                    velocity.y = 0.;
                }
                if velocity.z != 0. {
                    if p.z.abs() > 1.5 {
                        p.z = p.z.signum() * 1.5;
                        velocity.z = -velocity.z;
                    }
                    transform.rotate_y(dt);
                }
            }
            Motion::Wave(origin, phase) => {
                transform.translation.y = origin.y + 9. * (t * 2. + phase).sin();
            }
            Motion::Cube(phase) => {
                transform.translation.y = (t * 2. + phase).sin() * 1.6;
                transform.rotation = Quat::from_rotation_y(t + phase);
            }
            Motion::Spin(speed) => transform.rotation = Quat::from_rotation_z(speed * t),
            Motion::Joint(phase) => {
                transform.rotation = Quat::from_rotation_z(0.085 * (t * 2. + phase).sin());
            }
            Motion::Orbit(phase) => {
                let (s, c) = (phase + t * 0.2).sin_cos();
                *transform = Transform::from_xyz(13. * c, 10., 13. * s).looking_at(Vec3::ZERO, Vec3::Y);
            }
        }
    }
}

fn bouncing(i: usize, unit: f32, depth_speed: f32) -> (Transform, Motion) {
    let pos = Vec3::new((i * 53 % 960) as f32 - 480., (i * 107 % 460) as f32 - 220., 0.);
    let velocity = Vec3::new((i * 17 % 400) as f32 - 200., (i * 47 % 200) as f32, depth_speed);
    (Transform::from_translation(pos * unit), Motion::Bounce(velocity * unit, unit))
}

#[derive(Clone)]
enum Population {
    Sprites,
    Cubes(Handle<Mesh>, Vec<Handle<StandardMaterial>>),
}

impl Population {
    fn spawn(&self, world: &mut World, stage: Entity, range: std::ops::Range<usize>) {
        match self {
            Self::Sprites => {
                world.spawn_batch(range.map(|i| {
                    let (mut transform, motion) = bouncing(i, 1., 0.);
                    transform.translation.z = sprite_z(i);
                    (Sprite::from_color(color(i), Vec2::splat(11.)), transform, motion, LAYER, ChildOf(stage))
                }));
            }
            Self::Cubes(mesh, palette) => {
                world.spawn_batch(range.map(|i| {
                    let (mut transform, motion) = bouncing(i, 0.03, 20. + (i % 24) as f32);
                    transform.translation.z = (i % 8) as f32 * 0.15;
                    transform.scale = Vec3::splat(0.55);
                    transform.rotation = Quat::from_rotation_y(i as f32 * 0.3);
                    (
                        Mesh3d(mesh.clone()),
                        MeshMaterial3d(palette[i % palette.len()].clone()),
                        transform, motion, LAYER, ChildOf(stage),
                    )
                }));
            }
        }
    }
}

#[derive(Component)]
struct Bevymark {
    stage: Entity,
    population: Population,
    count: usize,
    cap: usize,
    pending: f32,
    elapsed: f32,
    frames: u32,
    fps: f32,
}

impl Bevymark {
    fn label(&self) -> String {
        let noun = match self.population {
            Population::Sprites => "sprites",
            Population::Cubes(..) => "cubes",
        };
        format!("{} / {} {noun}    {:.1} FPS", self.count, self.cap, self.fps)
    }
}

fn bevymark(world: &mut World, root: Entity, stage: Entity, population: Population) {
    let (count, cap) = match population {
        Population::Sprites => (1024, 8192),
        Population::Cubes(..) => (512, 4096),
    };
    // Render the HUD on the stage camera, above the sprites/meshes rather than behind them.
    let camera = world.get::<Children>(stage)
        .and_then(|children| children.iter().find(|&id| world.get::<View>(id).is_some()));
    population.spawn(world, stage, 0..count);
    let mark = Bevymark {
        stage, population, count, cap, pending: 0., elapsed: 0., frames: 0, fps: 0.,
    };
    let mut hud = world.spawn((
        StageOf(root),
        Text::new(mark.label()),
        TextFont::from_font_size(18.),
        BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
        Node {
            position_type: PositionType::Absolute,
            bottom: px(12),
            left: px(12),
            padding: UiRect::all(px(8)),
            ..default()
        },
        Pickable::IGNORE,
        mark,
    ));
    if let Some(camera) = camera {
        hud.insert(UiTargetCamera(camera));
    }
}

fn update_bevymark(
    mut commands: Commands,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    time: Option<Res<Time>>,
    real: Option<Res<Time<Real>>>,
    mut marks: Query<(&mut Bevymark, &mut Text)>,
) {
    let Some(time) = time else { return };
    let held = mouse.is_some_and(|buttons| buttons.pressed(MouseButton::Left));
    let dt = real.map_or(time.delta_secs(), |clock| clock.delta_secs());
    for (mut mark, mut text) in &mut marks {
        let start = mark.count;
        if held && start < mark.cap {
            mark.pending += time.delta_secs().min(0.1) * 1024.;
            let amount = (mark.pending as usize).min(mark.cap - start);
            if amount > 0 {
                mark.pending -= amount as f32;
                mark.count += amount;
                let stage = mark.stage;
                let population = mark.population.clone();
                commands.queue(move |world: &mut World| {
                    if world.get_entity(stage).is_ok() {
                        population.spawn(world, stage, start..start + amount);
                    }
                });
            }
        } else {
            mark.pending = 0.;
        }
        mark.elapsed += dt;
        mark.frames += 1;
        let sample = mark.elapsed >= 0.25;
        if sample {
            mark.fps = mark.frames as f32 / mark.elapsed;
            mark.frames = 0;
            mark.elapsed = 0.;
        }
        if sample || start != mark.count {
            text.0 = mark.label();
        }
    }
}

fn sprites(world: &mut World, root: Entity, bounce: bool) {
    let stage = stage(world, root, None);
    if bounce {
        return bevymark(world, root, stage, Population::Sprites);
    }
    world.spawn_batch((0..2048).map(|i| {
        let pos = Vec3::new((i % 64) as f32 * 15. - 472.5, (i / 64) as f32 * 16. - 248., sprite_z(i));
        let motion = (Transform::from_translation(pos), Motion::Wave(pos, i as f32 * 0.14));
        (Sprite::from_color(color(i), Vec2::splat(11.)), motion, LAYER, ChildOf(stage))
    }));
}

#[derive(Component)]
struct Frame(usize);

fn atlas(world: &mut World, root: Entity) {
    if !world.contains_resource::<Assets<Image>>() || !world.contains_resource::<Assets<TextureAtlasLayout>>() {
        return;
    }
    // Eight frames of a rotating spoke, stored in a single horizontal strip.
    let mut pixels = Vec::with_capacity(128 * 16 * 4);
    for y in 0..16 {
        for x in 0..128 {
            let dir = Vec2::from_angle((x / 16) as f32 * TAU / 8.);
            let p = Vec2::new((x % 16) as f32, y as f32) - Vec2::splat(7.5);
            let on = (p - dir * p.dot(dir).clamp(0., 5.)).length() < 2.;
            pixels.extend_from_slice(&[255, 255, 255, if on { 255 } else { 0 }]);
        }
    }
    let image = world.resource_mut::<Assets<Image>>().add(Image::new(
        Extent3d { width: 128, height: 16, depth_or_array_layers: 1 },
        TextureDimension::D2, pixels, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default(),
    ));
    let layout = world.resource_mut::<Assets<TextureAtlasLayout>>().add(
        TextureAtlasLayout::from_grid(UVec2::splat(16), 8, 1, None, None),
    );
    let stage = stage(world, root, None);
    world.spawn_batch((0..640).map(|i| {
        let mut sprite = Sprite::from_atlas_image(image.clone(), TextureAtlas { layout: layout.clone(), index: i % 8 });
        sprite.color = color(i);
        sprite.custom_size = Some(Vec2::splat(26.));
        let pos = Vec3::new((i % 32) as f32 * 31. - 480.5, (i / 32) as f32 * 26. - 247., sprite_z(i));
        (sprite, Frame(i % 8), Transform::from_translation(pos), Motion::Wave(pos, i as f32 * 0.3), LAYER, ChildOf(stage))
    }));
}

fn flipbook(time: Option<Res<Time>>, mut sprites: Query<(&Frame, &mut Sprite)>) {
    let Some(time) = time else { return };
    let frame = (time.elapsed_secs() * 12.) as usize;
    for (offset, mut sprite) in &mut sprites {
        let index = (frame + offset.0) % 8;
        if sprite.texture_atlas.as_ref().is_some_and(|a| a.index != index) {
            sprite.texture_atlas.as_mut().unwrap().index = index;
        }
    }
}

#[derive(Component)]
struct Channel<const INDEX: usize>(f32);

fn components(world: &mut World, root: Entity) {
    let stage = stage(world, root, None);
    world.spawn_batch((0..512).map(|i| {
        let phase = i as f32 * 0.1;
        (
            Sprite::from_color(color(i), Vec2::splat(18.)),
            Transform::from_xyz((i % 32) as f32 * 30. - 465., (i / 32) as f32 * 32. - 240., sprite_z(i)),
            Channel::<0>(phase),
            Channel::<1>(phase * 1.1),
            Channel::<2>(phase * 1.2),
            Channel::<3>(phase * 1.3),
            Channel::<4>(phase * 1.4),
            Channel::<5>(phase * 1.5),
            Channel::<6>(phase * 1.6),
            Channel::<7>(phase * 1.7),
            Channel::<8>(phase * 1.8),
            Channel::<9>(phase * 1.9),
            LAYER,
            ChildOf(stage),
        )
    }));
}

fn channels(
    time: Option<Res<Time>>,
    mut sprites: Query<(
        &Channel<0>, &Channel<1>, &Channel<2>, &Channel<3>, &Channel<4>,
        &Channel<5>, &Channel<6>, &Channel<7>, &Channel<8>, &Channel<9>,
        &mut Transform,
    )>,
) {
    let Some(time) = time else { return };
    for (a, b, c, d, e, f, g, h, i, j, mut transform) in &mut sprites {
        let sample = [a.0, b.0, c.0, d.0, e.0, f.0, g.0, h.0, i.0, j.0]
            .into_iter()
            .enumerate()
            .map(|(n, phase)| (phase + time.elapsed_secs() * (n + 1) as f32 * 0.35).sin())
            .sum::<f32>();
        transform.scale = Vec3::splat(0.82 + 0.06 * sample);
        transform.rotation = Quat::from_rotation_z(sample * 0.4);
    }
}

fn chains(world: &mut World, root: Entity) {
    let stage = stage(world, root, None);
    let mut parents = vec![stage; 32];
    for depth in 0..24 {
        parents = world.spawn_batch(parents.into_iter().enumerate().map(|(i, parent)| {
            let transform = if depth == 0 {
                Transform::from_xyz((i % 8) as f32 * 125. - 437.5, (i / 8) as f32 * 135. - 247.5, 0.)
            } else {
                Transform::from_xyz(0., 4.5, 0.)
            };
            (
                Sprite::from_color(color(i + depth), Vec2::splat(4.)),
                transform,
                Motion::Joint(i as f32 * 0.3 + depth as f32 * 0.25),
                LAYER,
                ChildOf(parent),
            )
        })).collect();
    }
}

#[derive(Component)]
struct LineBatch {
    handle: Handle<GizmoAsset>,
    count: usize,
    hidden: bool,
}

fn line_controls(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    mut batches: Query<(&mut LineBatch, &mut Text)>,
    assets: Option<ResMut<Assets<GizmoAsset>>>,
) {
    let (Some(keys), Some(mut assets)) = (keys, assets) else { return };
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    for (mut batch, mut text) in &mut batches {
        let previous = (batch.count, batch.hidden);
        if keys.just_pressed(KeyCode::ArrowUp) {
            batch.count = (batch.count * 2).min(16_384);
        }
        if keys.just_pressed(KeyCode::ArrowDown) {
            batch.count = (batch.count / 2).max(1);
        }
        batch.hidden ^= keys.just_pressed(KeyCode::Space);
        if previous != (batch.count, batch.hidden) {
            if let Some(mut asset) = assets.get_mut(&batch.handle) {
                *asset = line_asset(batch.count, batch.hidden);
                text.0 = format!("{} lines · {}", batch.count * 8,
                    if batch.hidden { "offscreen" } else { "visible" });
            }
        }
    }
}

fn line_asset(count: usize, hidden: bool) -> GizmoAsset {
    let mut lines = GizmoAsset::new();
    let offset = if hidden { Vec2::X * 2000. } else { Vec2::ZERO };
    for i in 0..count {
        let angle = TAU * i as f32 / count as f32;
        let start = offset + Vec2::from_angle(angle) * 38.;
        let end = offset + Vec2::from_angle(angle * 3.) * 108.;
        lines.line_gradient(start.extend(0.), end.extend(0.), color(i), color(i + 4));
    }
    lines
}

fn lines(world: &mut World, root: Entity) {
    let Some(mut assets) = world.get_resource_mut::<Assets<GizmoAsset>>() else { return };
    let handle = assets.add(line_asset(256, false));
    let stage = stage(world, root, None);
    world.spawn((
        ChildOf(root),
        LineBatch { handle: handle.clone(), count: 256, hidden: false },
        Text::new("2048 lines · visible"),
        Node { position_type: PositionType::Absolute, left: px(8.), bottom: px(8.), ..default() },
    ));
    world.spawn_batch((0..8).map(|i| (
        Gizmo { handle: handle.clone(), ..default() },
        Transform::from_xyz((i % 4) as f32 * 250. - 375., (i / 4) as f32 * 260. - 130., 0.),
        Motion::Spin((i as f32 - 3.5) * 0.23),
        LAYER,
        ChildOf(stage),
    )));
}

#[test]
fn line_batches_resize_and_move_offscreen_without_replacing_the_shared_handle() {
    use crate::bevy_controls::ControlsBlocked;
    let mut app = App::new();
    app.init_resource::<Assets<GizmoAsset>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(ControlsBlocked(true))
        .add_systems(Update, line_controls);
    let handle = app.world_mut().resource_mut::<Assets<GizmoAsset>>().add(line_asset(256, false));
    let panel = app.world_mut().spawn((
        LineBatch { handle: handle.clone(), count: 256, hidden: false },
        Text::default(),
    )).id();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.press(KeyCode::ArrowUp);
    keys.press(KeyCode::Space);
    app.update();
    assert_eq!(app.world().get::<LineBatch>(panel).unwrap().count, 256);
    app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
    app.update();
    assert_eq!(app.world().get::<Text>(panel).unwrap().0, "4096 lines · offscreen");
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.reset_all();
    keys.press(KeyCode::ArrowDown);
    keys.press(KeyCode::Space);
    app.update();
    assert_eq!(app.world().get::<LineBatch>(panel).unwrap().handle, handle);
    assert_eq!(app.world().get::<Text>(panel).unwrap().0, "2048 lines · visible");
}

#[derive(Clone, Copy, PartialEq)]
enum Scene {
    Bounce,
    Cubes,
    Morph,
    Lights,
}

fn meshes(world: &mut World, root: Entity, scene: Scene) {
    if !world.contains_resource::<Assets<Mesh>>() || !world.contains_resource::<Assets<StandardMaterial>>() {
        return;
    }
    let stage = stage(world, root, Some(scene));
    let mut cube = Mesh::from(Cuboid::default());
    if scene == Scene::Morph {
        add_targets(&mut cube);
    }
    let mesh = world.resource_mut::<Assets<Mesh>>().add(cube);
    let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
    let colors = if scene == Scene::Lights { 1 } else { 12 };
    let palette: Vec<_> = (0..colors).map(|i| materials.add(StandardMaterial {
        base_color: if scene == Scene::Lights { Color::WHITE } else { color(i) },
        ..default()
    })).collect();
    let block = |i: usize| (
        Mesh3d(mesh.clone()),
        MeshMaterial3d(palette[i % palette.len()].clone()),
        LAYER,
        ChildOf(stage),
    );
    if scene != Scene::Lights {
        world.spawn((
            DirectionalLight { illuminance: 8000., ..default() },
            Transform::from_xyz(3., 6., 4.).looking_at(Vec3::ZERO, Vec3::Y),
            LAYER,
            ChildOf(stage),
        ));
    }
    match scene {
        Scene::Bounce => bevymark(world, root, stage, Population::Cubes(mesh, palette)),
        Scene::Cubes => {
            world.spawn_batch((0..1024).map(|i| {
                let x = (i % 32) as f32 - 15.5;
                let z = (i / 32) as f32 - 15.5;
                (
                    block(i),
                    Transform::from_xyz(x, 0., z).with_scale(Vec3::splat(0.72)),
                    Motion::Cube(Vec2::new(x, z).length() * 0.48),
                )
            }));
        }
        Scene::Morph => {
            world.spawn_batch((0..128).map(|i| (
                block(i),
                Transform::from_xyz((i % 16) as f32 * 1.8 - 13.5, (i / 16) as f32 * 1.9 - 6.65, 0.)
                    .with_rotation(Quat::from_rotation_x(0.3) * Quat::from_rotation_y(0.5)),
                MeshMorphWeights::Value { weights: vec![0.; 4] },
                Phase(i as f32 * 0.31),
            )));
        }
        Scene::Lights => {
            world.spawn_batch((0..144).map(|i| (
                block(i),
                Transform::from_xyz((i % 12) as f32 - 5.5, 0., (i / 12) as f32 - 5.5)
                    .with_scale(Vec3::splat(0.84)),
            )));
            world.spawn_batch((0..24).map(|i| {
                let (s, c) = (TAU * i as f32 / 24.).sin_cos();
                (
                    PointLight {
                        color: color(i),
                        intensity: 24_000.,
                        range: 4.,
                        ..default()
                    },
                    Transform::from_xyz(4. * c, 1.4, 4. * s),
                    LAYER,
                    ChildOf(stage),
                )
            }));
        }
    }
}

#[derive(Component)]
struct Phase(f32);

fn add_targets(cube: &mut Mesh) {
    let Some(VertexAttributeValues::Float32x3(vertices)) = cube.attribute(Mesh::ATTRIBUTE_POSITION) else {
        return;
    };
    let mut targets = Vec::with_capacity(vertices.len() * 4);
    for axis in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::NEG_Y] {
        for &vertex in vertices {
            let p = Vec3::from_array(vertex);
            targets.push(MorphAttributes {
                position: axis * p.dot(axis).max(0.),
                ..default()
            });
        }
    }
    cube.set_morph_targets(targets);
}

fn blend(time: Option<Res<Time>>, mut query: Query<(&Phase, &mut MeshMorphWeights)>) {
    let Some(time) = time else { return };
    for (phase, mut morph) in &mut query {
        if let MeshMorphWeights::Value { weights } = &mut *morph {
            for (i, weight) in weights.iter_mut().enumerate() {
                *weight = (time.elapsed_secs() * 2. + phase.0 + i as f32 * TAU / 4.).sin().max(0.);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count<T: Component>(world: &mut World) -> usize {
        world.query::<&T>().iter(world).count()
    }

    #[test]
    fn sprite_fields_start_with_a_clean_layer_and_no_depth_ties() {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<TextureAtlasLayout>>();
        let camera = world.spawn(Camera3d::default()).id();
        for id in ["bevymark", "many_sprites", "many_animated_sprites", "many_components"] {
            let root = world.spawn((Node::default(), UiTargetCamera(camera))).id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            let view = world.query_filtered::<&Camera, With<Camera2d>>().single(&world).unwrap();
            assert!(matches!(view.clear_color, ClearColorConfig::Custom(c) if c == Color::NONE), "{id}");
            let mut depths: Vec<_> = world.query_filtered::<&Transform, With<Sprite>>()
                .iter(&world).map(|t| t.translation.z).collect();
            depths.sort_unstable_by(f32::total_cmp);
            assert!(depths.len() > 1 && depths.windows(2).all(|pair| pair[0] < pair[1]), "{id}");
            world.despawn(root);
            world.flush();
        }
    }

    #[test]
    fn bevymark_hold_release_motion_hud_and_limit() {
        use std::time::Duration;

        for (id, initial, cap, noun) in [
            ("bevymark", 1024, 8192, "sprites"),
            ("bevymark_3d", 512, 4096, "cubes"),
        ] {
            let mut app = App::new();
            plugin(&mut app);
            let world = app.world_mut();
            world.init_resource::<Assets<Mesh>>();
            world.init_resource::<Assets<StandardMaterial>>();
            world.init_resource::<ButtonInput<MouseButton>>();
            world.init_resource::<Time>();
            world.init_resource::<Time<Real>>();
            world.resource_mut::<Time>().advance_by(Duration::from_millis(50));
            world.resource_mut::<Time<Real>>().advance_by(Duration::from_millis(125));
            let camera = world.spawn(Camera3d::default()).id();
            let root = world.spawn((Node::default(), UiTargetCamera(camera))).id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            let hud = world.query_filtered::<Entity, With<Bevymark>>().single(world).unwrap();
            let target = world.get::<UiTargetCamera>(hud).unwrap().0;
            assert!(world.get::<View>(target).is_some());
            assert_eq!(world.get::<Bevymark>(hud).unwrap().cap, cap);
            assert_eq!(count::<Motion>(world), initial);
            let mut bodies = world.query_filtered::<Entity, With<Motion>>();
            let first = bodies.iter(world).next().unwrap();
            let before = *world.get::<Transform>(first).unwrap();

            world.resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
            app.update();
            let held = count::<Motion>(app.world_mut());
            assert!(held > initial);
            app.update();
            let world = app.world_mut();
            let after = world.get::<Transform>(first).unwrap();
            assert_ne!(before.translation, after.translation);
            assert_eq!(before.rotation != after.rotation, id == "bevymark_3d");
            let grown = count::<Motion>(world);
            assert!(grown > held);
            let text = &world.get::<Text>(hud).unwrap().0;
            assert!(text.contains(&format!("{grown} / {cap} {noun}")));
            assert!(text.contains("8.0 FPS"));

            world.resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left);
            app.update();
            let world = app.world_mut();
            assert_eq!(count::<Motion>(world), grown);
            // Exercise the final partial batch without filling the entire workload.
            world.get_mut::<Bevymark>(hud).unwrap().cap = grown + 1;
            world.resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
            app.update();
            app.update();
            let world = app.world_mut();
            assert_eq!(count::<Motion>(world), grown + 1);
            world.despawn(root);
            world.flush();
            assert_eq!(count::<Motion>(world), 0);
            assert_eq!(count::<Bevymark>(world), 0);
        }
    }

    #[test]
    fn workloads_spawn_real_components_and_remove_their_views() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<GizmoAsset>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<TextureAtlasLayout>>();
        let camera = world.spawn(Camera3d::default()).id();
        let baseline = world.entities().count_spawned();
        macro_rules! exercise {
            ($id:literal, $kind:ty, $n:literal, $views:literal) => {{
                let root = world.spawn((Node::default(), UiTargetCamera(camera))).id();
                assert!(spawn($id, root, &mut world.commands()));
                world.flush();
                assert_eq!(count::<$kind>(&mut world), $n, $id);
                assert_eq!(count::<View>(&mut world), $views, $id);
                world.despawn(root);
                world.flush();
                assert_eq!(world.entities().count_spawned(), baseline, $id);
                assert!(world.get_entity(camera).is_ok());
            }};
        }
        exercise!("bevymark", Sprite, 1024, 1);
        exercise!("bevymark_3d", Mesh3d, 512, 1);
        exercise!("many_sprites", Sprite, 2048, 1);
        exercise!("many_animated_sprites", Frame, 640, 1);
        exercise!("many_buttons", Button, 288, 0);
        exercise!("many_gradients", BackgroundGradient, 288, 0);
        exercise!("many_cameras_lights", PointLight, 24, 4);
        exercise!("many_components", Channel<9>, 512, 1);
        exercise!("many_cubes", Mesh3d, 1024, 1);
        exercise!("many_gizmos", Gizmo, 8, 1);
        exercise!("many_morph_targets", MeshMorphWeights, 128, 1);
        exercise!("many_glyphs", Text, 1, 0);
        exercise!("many_text", Text, 96, 0);
        exercise!("many_text2d", Text2d, 256, 1);
        exercise!("text_pipeline", TextSpan, 100, 1);
        exercise!("transform_hierarchy", Motion, 768, 1);
    }

    #[test]
    fn morph_targets_match_vertex_count_and_deform_each_axis() {
        let mut cube = Mesh::from(Cuboid::default());
        add_targets(&mut cube);
        let targets = cube.morph_targets().unwrap();
        assert_eq!(targets.len(), cube.count_vertices() * 4);
        for target in targets.chunks_exact(cube.count_vertices()) {
            assert!(target.iter().any(|v| v.position != Vec3::ZERO));
            assert!(target.iter().any(|v| v.position == Vec3::ZERO));
        }
    }

    #[test]
    fn headless_without_render_assets_or_time() {
        let mut app = App::new();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        for id in ["many_cubes", "many_animated_sprites", "many_gizmos", "many_sprites"] {
            assert!(spawn(id, root, &mut world.commands()));
        }
        assert!(!spawn("many_meshlet_materials", root, &mut world.commands()));
        world.flush();
        assert_eq!(count::<Sprite>(world), 2048);
        assert_eq!(count::<Mesh3d>(world), 0);
        app.update();
    }
}
