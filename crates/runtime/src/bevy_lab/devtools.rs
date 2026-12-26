//! Local, root-owned diagnostics and render testbeds. No inspector server or schedule export.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    asset::RenderAssetUsages,
    camera::{visibility::RenderLayers, RenderTarget, ScalingMode},
    ecs::{
        archetype::Archetypes,
        entity::Entities,
        schedule::{NodeId, Schedules},
        system::IntoSystem,
    },
    prelude::*,
    render::render_resource::{PrimitiveTopology, TextureFormat},
    text::LineBreak,
    ui::ColorStop,
};

const LAYER: RenderLayers = RenderLayers::layer(25);
const NIGHT: Color = Color::srgb(0.025, 0.05, 0.11);
const MINT: Color = Color::srgb(0.31, 0.94, 0.78);
const GOLD: Color = Color::srgb(1., 0.65, 0.2);
const BLUE: Color = Color::srgb(0.2, 0.43, 0.94);

#[derive(Component, Default)]
struct Meter {
    detailed: bool,
    elapsed: f32,
    frames: u32,
    longest: f32,
}

#[derive(Component)]
struct SchedulePanel;

#[derive(Component)]
struct Inspector {
    targets: Vec<Entity>,
    selected: usize,
    editable: bool,
}

#[derive(Component)]
struct Sample;

#[derive(Component)]
struct Grid {
    origin: Vec3,
    offset: Vec2,
}

#[derive(Component)]
struct Lines;

#[derive(Component)]
struct Spin;

#[derive(Clone, Copy)]
enum Bed {
    Two,
    Three,
    Ui,
    Text,
}

#[derive(Component)]
struct Testbed {
    bed: Bed,
    page: Entity,
    index: usize,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            meters.run_if(any_with_component::<Meter>),
            edit.run_if(any_with_component::<Inspector>),
            pan.run_if(any_with_component::<Grid>),
            (
                cycle.run_if(any_with_component::<Testbed>),
                spin.run_if(any_with_component::<Spin>),
            ).chain(),
        ),
    )
    // Update is back in Schedules here, and edits are visible to the inspector.
    .add_systems(
        PostUpdate,
        (
            schedule_panel.run_if(any_with_component::<SchedulePanel>),
            inspect.run_if(any_with_component::<Inspector>),
        ),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    match id {
        "fps_overlay" | "diagnostics_overlay" => {
            commands.spawn((
                panel(root),
                Meter {
                    detailed: id == "diagnostics_overlay",
                    ..default()
                },
            ));
        }
        "schedule_data" => {
            commands.spawn((panel(root), SchedulePanel));
        }
        "testbed_ui" => page(commands, root, Bed::Ui, 0),
        "testbed_text" => page(commands, root, Bed::Text, 0),
        "testbed_2d" => page(commands, root, Bed::Two, 0),
        "testbed_3d" => page(commands, root, Bed::Three, 0),
        "infinite_grid" | "infinite_grid_2d" | "custom_inspector_panel" | "local_inspector" => {
            let flat = id == "infinite_grid_2d";
            let grid = id.starts_with("infinite_grid");
            let editable = id == "custom_inspector_panel";
            commands.queue(move |world: &mut World| {
                if world.get_entity(root).is_err() {
                    return;
                }
                viewport(world, root, flat, grid);
                if grid {
                    grid_lines(world, root, flat);
                } else {
                    let targets = test_3d(world, root, true, 0);
                    world.spawn((
                        panel(root),
                        Inspector {
                            targets,
                            selected: 0,
                            editable,
                        },
                    ));
                }
            });
        }
        _ => return false,
    }
    true
}

fn page(commands: &mut Commands, root: Entity, bed: Bed, index: usize) {
    let page = commands.spawn((
        ChildOf(root),
        Transform::default(),
        Pickable::IGNORE,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            ..default()
        },
    )).id();
    commands.entity(root).insert(Testbed { bed, page, index });
    match bed {
        Bed::Ui | Bed::Text => cards(commands, page, matches!(bed, Bed::Text), index),
        Bed::Two | Bed::Three => commands.queue(move |world: &mut World| {
            if world.get_entity(page).is_err() {
                return;
            }
            let flat = matches!(bed, Bed::Two);
            viewport(world, page, flat, false);
            if flat {
                test_2d(world, page, index);
            } else {
                test_3d(world, page, false, index);
            }
        }),
    }
}

fn cycle(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    beds: Query<(Entity, &Testbed)>,
    mut commands: Commands,
) {
    if blocked.as_deref().is_some_and(|b| b.0) || !keys.just_pressed(KeyCode::Space) {
        return;
    }
    for (root, current) in &beds {
        commands.entity(current.page).despawn();
        page(&mut commands, root, current.bed, (current.index + 1) % 3);
    }
}

fn panel(root: Entity) -> impl Bundle {
    (
        ChildOf(root),
        ZIndex(10),
        Pickable::IGNORE,
        Node {
            position_type: PositionType::Absolute,
            top: percent(16),
            left: percent(6),
            max_width: percent(88),
            padding: UiRect::all(px(14)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.015, 0.032, 0.075, 0.93)),
        Text::default(),
        TextColor(MINT),
        TextFont::from_font_size(17.),
    )
}

fn meters(
    time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    entities: &Entities,
    archetypes: &Archetypes,
    meshes: Option<Res<Assets<Mesh>>>,
    images: Option<Res<Assets<Image>>>,
    mut panels: Query<(&mut Meter, &mut Text, &mut Node)>,
) {
    for (mut meter, mut text, mut node) in &mut panels {
        if !blocked.as_deref().is_some_and(|b| b.0) && keys.just_pressed(KeyCode::KeyF) {
            node.display = if node.display == Display::None {
                Display::Flex
            } else {
                Display::None
            };
        }
        let dt = time.delta_secs();
        if dt <= 0. {
            continue;
        }
        meter.frames += 1;
        meter.elapsed += dt;
        meter.longest = meter.longest.max(dt);
        if meter.elapsed < 0.25 {
            continue;
        }
        let fps = meter.frames as f32 / meter.elapsed;
        text.0 = format!("{fps:.1} FPS   /   {:.2} ms", 1000. / fps);
        if meter.detailed {
            text.0.push_str(&format!(
                "\nPeak frame   {:.2} ms\nEntities   {}     Archetypes   {}",
                meter.longest * 1000.,
                entities.count_spawned(),
                archetypes.len()
            ));
            if let (Some(meshes), Some(images)) = (&meshes, &images) {
                text.0.push_str(&format!("\nMeshes   {}     Images   {}", meshes.len(), images.len()));
            }
        }
        meter.frames = 0;
        meter.elapsed = 0.;
        meter.longest = 0.;
    }
}

fn schedule_panel(
    schedules: Res<Schedules>,
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut panels: Query<&mut Text, With<SchedulePanel>>,
) {
    for mut text in &mut panels {
        if !text.0.is_empty()
            && (blocked.as_deref().is_some_and(|b| b.0) || !keys.just_pressed(KeyCode::Space))
        {
            continue;
        }
        let Some(schedule) = schedules.get(Update) else {
            continue;
        };
        let graph = schedule.graph();
        let dependencies = graph.dependency().graph();
        text.0 = format!(
            "Update   /   {} systems\n{} graph nodes   /   {} dependency edges\n",
            schedule.systems_len(),
            dependencies.node_count(),
            dependencies.edge_count()
        );
        let Ok(systems) = schedule.systems() else {
            continue;
        };
        let names: std::collections::HashMap<_, _> = systems.map(|(key, system)| {
            let ty = system.system_type();
            // Preserve labels for our systems when Bevy strips debug names.
            let name = if ty == cycle.system_type_id() {
                "cycle".to_string()
            } else if ty == spin.system_type_id() {
                "spin".to_string()
            } else {
                system.name().shortname().to_string()
            };
            (NodeId::System(key), name)
        }).collect();
        let label = |node| match names.get(&node) {
            Some(name) if !name.contains("debug feature") => name.clone(),
            _ => format!("{node:?}"),
        };
        let mut edges: Vec<_> = dependencies.all_edges().collect();
        edges.sort_by_key(|(source, _)| !names.get(source).is_some_and(|name| name == "cycle"));
        for (source, target) in edges.into_iter().take(6) {
            text.0.push_str(&format!("\n{}  ->  {}", label(source), label(target)));
        }
    }
}

fn direction(keys: &ButtonInput<KeyCode>) -> Vec2 {
    let held = |key| u8::from(keys.pressed(key)) as f32;
    Vec2::new(
        held(KeyCode::ArrowRight) - held(KeyCode::ArrowLeft),
        held(KeyCode::ArrowUp) - held(KeyCode::ArrowDown),
    )
}

fn edit(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    time: Res<Time>,
    mut panels: Query<&mut Inspector>,
    mut samples: Query<&mut Transform, With<Sample>>,
) {
    if blocked.as_deref().is_some_and(|b| b.0) {
        return;
    }
    let movement = direction(&keys) * time.delta_secs();
    for mut panel in &mut panels {
        if keys.just_pressed(KeyCode::Tab) {
            panel.selected = (panel.selected + 1) % panel.targets.len();
        }
        if !panel.editable || movement == Vec2::ZERO {
            continue;
        }
        if let Ok(mut transform) = samples.get_mut(panel.targets[panel.selected]) {
            transform.rotate_y(movement.x * 2.);
            transform.scale = Vec3::splat((transform.scale.x + movement.y).clamp(0.3, 1.6));
        }
    }
}

fn inspect(
    samples: Query<EntityRef, With<Sample>>,
    mut panels: Query<(&Inspector, &mut Text), Without<Sample>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
) {
    for (panel, mut text) in &mut panels {
        let Ok(sample) = samples.get(panel.targets[panel.selected]) else {
            continue;
        };
        let Some(transform) = sample.get::<Transform>() else {
            continue;
        };
        let name = sample.get::<Name>().map_or("Unnamed", Name::as_str);
        let (yaw, _, _) = transform.rotation.to_euler(EulerRot::YXZ);
        let mut body = String::from("Scene\n");
        for &target in &panel.targets {
            if let Ok(object) = samples.get(target) {
                let marker = if target == sample.id() { ">" } else { " " };
                let label = object.get::<Name>().map_or("Unnamed", Name::as_str);
                body.push_str(&format!("  {marker} {label}\n"));
            }
        }
        // A Bevy allocator ID changes on every reload; use the stable scene
        // position by default and expose the live ID for debugging on demand.
        let identity = if keys.as_ref().is_some_and(|k| k.pressed(KeyCode::KeyI)) {
            format!("{:?}", sample.id())
        } else {
            format!("#{} [I: ID]", panel.selected + 1)
        };
        body.push_str(&format!(
            "{name}   /   {identity}\nYaw   {:.1} deg\nScale   {:.2}",
            yaw.to_degrees(),
            transform.scale.x
        ));
        if !panel.editable {
            body.push_str(&format!("\n{} components", sample.archetype().components().len()));
            if let Some(mesh) = sample.get::<Mesh3d>() {
                body.push_str(&format!("\nMesh3d   {:?}", mesh.0.id()));
            }
            if let Some(visibility) = sample.get::<Visibility>() {
                body.push_str(&format!("\nVisibility   {visibility:?}"));
            }
            if let Some(parent) = sample.get::<ChildOf>() {
                body.push_str(&format!("\nChildOf   {:?}", parent.parent()));
            }
        }
        if text.0 != body {
            text.0 = body;
        }
    }
}

fn viewport(world: &mut World, root: Entity, flat: bool, grid: bool) {
    let target = world.resource_mut::<Assets<Image>>().add(Image::new_target_texture(
        960, 540, TextureFormat::Rgba8Unorm, Some(TextureFormat::Rgba8UnormSrgb),
    ));
    world.spawn((
        ChildOf(root),
        Pickable::IGNORE,
        ImageNode::new(target.clone()),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            ..default()
        },
    ));
    let mut camera = world.spawn((
        ChildOf(root),
        LAYER,
        Camera {
            order: -20,
            clear_color: ClearColorConfig::Custom(NIGHT),
            ..default()
        },
        RenderTarget::Image(target.into()),
    ));
    if flat {
        camera.insert((
            Camera2d,
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::FixedVertical {
                    viewport_height: if grid { 12. } else { 540. },
                },
                ..OrthographicProjection::default_2d()
            }),
        ));
        if grid {
            camera.insert(Grid { origin: Vec3::ZERO, offset: Vec2::ZERO });
        }
    } else {
        let eye = if grid { Vec3::new(4., 6., 6.) } else { Vec3::new(0., 2., 8.) };
        camera.insert((
            Camera3d::default(),
            Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        if grid {
            camera.insert(Grid { origin: eye, offset: Vec2::ZERO });
        }
    }
}

fn add_2d(world: &mut World, root: Entity, shape: impl Into<Mesh>, color: Color) -> Entity {
    let mesh = world.resource_mut::<Assets<Mesh>>().add(shape);
    let material = world
        .get_resource_or_init::<Assets<ColorMaterial>>()
        .add(ColorMaterial::from_color(color));
    world.spawn((ChildOf(root), LAYER, Mesh2d(mesh), MeshMaterial2d(material))).id()
}

fn grid_lines(world: &mut World, root: Entity, flat: bool) {
    // The patch extends beyond the frustum. Recycle it on exact major-cell
    // boundaries so travel is unbounded without allocating more geometry.
    for (major, color) in [(false, Color::srgb(0.2, 0.32, 0.5)), (true, MINT)] {
        let mut positions = Vec::new();
        for i in -50..=50 {
            if (i % 5 == 0) == major {
                let p = i as f32;
                positions.extend([[p, -50., 0.], [p, 50., 0.], [-50., p, 0.], [50., p, 0.]]);
            }
        }
        let normals = vec![[0., 0., 1.]; positions.len()];
        let mesh = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        let entity = if flat {
            add_2d(world, root, mesh, color)
        } else {
            let geometry = world.resource_mut::<Assets<Mesh>>().add(mesh);
            let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: color,
                unlit: true,
                ..default()
            });
            world.spawn((
                ChildOf(root),
                LAYER,
                Mesh3d(geometry),
                MeshMaterial3d(material),
                Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)),
            )).id()
        };
        world.entity_mut(entity).insert(Lines);
    }
}

fn pan(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    time: Res<Time>,
    mut grids: Query<(&mut Grid, &mut Transform, &mut Projection)>,
    mut lines: Query<&mut Visibility, With<Lines>>,
) {
    if blocked.as_deref().is_some_and(|b| b.0) {
        return;
    }
    let delta = direction(&keys) * time.delta_secs() * 4.;
    if keys.just_pressed(KeyCode::KeyP) {
        for mut visibility in &mut lines {
            *visibility = if *visibility == Visibility::Hidden {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
    }
    for (mut grid, mut transform, mut projection) in &mut grids {
        if let Projection::Orthographic(ortho) = &mut *projection {
            let zoom = keys.pressed(KeyCode::Minus) as i8 - keys.pressed(KeyCode::Equal) as i8;
            if zoom != 0 {
                ortho.scale = (ortho.scale * (zoom as f32 * time.delta_secs()).exp()).clamp(0.3, 2.);
            }
        }
        if delta != Vec2::ZERO {
            grid.offset = (grid.offset + delta).rem_euclid(Vec2::splat(5.));
            transform.translation = grid.origin + if matches!(*projection, Projection::Orthographic(_)) {
                grid.offset.extend(0.)
            } else {
                Vec3::new(grid.offset.x, 0., -grid.offset.y)
            };
        }
    }
}

fn test_2d(world: &mut World, root: Entity, index: usize) {
    if index == 0 {
        world.spawn((
            ChildOf(root),
            LAYER,
            Sprite::from_color(GOLD, Vec2::new(148., 148.)),
            Spin,
        ));
    } else {
        let mesh = add_2d(world, root, RegularPolygon::new(95., (index * 3) as u32), MINT);
        world.entity_mut(mesh).insert(Spin);
    }
    world.spawn((
        ChildOf(root),
        LAYER,
        Text2d::new(["Sprite", "Triangle", "Hexagon"][index]),
        TextFont::from_font_size(30.),
        Transform::from_xyz(0., -148., 1.),
    ));
}

fn test_3d(world: &mut World, root: Entity, inspect: bool, index: usize) -> Vec<Entity> {
    let mut targets = Vec::new();
    for (i, (name, shape, color)) in [
        ("Cube", Mesh::from(Cuboid::from_length(1.55)), BLUE),
        ("Sphere", Mesh::from(Sphere::new(1.)), MINT),
        ("Torus", Mesh::from(Torus::default()), GOLD),
    ].into_iter().enumerate() {
        if !inspect && i != index {
            continue;
        }
        let mesh = world.resource_mut::<Assets<Mesh>>().add(shape);
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color: color,
            metallic: i as f32 * 0.36,
            perceptual_roughness: 0.8 - i as f32 * 0.3,
            ..default()
        });
        targets.push(world.spawn((
            ChildOf(root),
            LAYER,
            Sample,
            Name::new(name),
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::from_xyz(if inspect { (i as f32 - 1.) * 2.65 } else { 0. }, 0., 0.)
                .with_rotation(Quat::from_rotation_x(0.55)),
        )).id());
    }
    let mut light = world.spawn((
        ChildOf(root),
        LAYER,
        DirectionalLight { illuminance: 14_000., ..default() },
        Transform::from_xyz(3., 5., 4.).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    if !inspect {
        light.insert(Spin);
    }
    targets
}

fn spin(
    time: Res<Time>,
    mut targets: Query<(&mut Transform, Has<DirectionalLight>), With<Spin>>,
) {
    for (mut transform, light) in &mut targets {
        if light {
            transform.rotate_y(time.delta_secs());
        } else {
            transform.rotate_z(time.delta_secs());
        }
    }
}

fn cards(commands: &mut Commands, root: Entity, text: bool, index: usize) {
    let container = commands.spawn((
        ChildOf(root),
        Pickable::IGNORE,
        Node {
            position_type: PositionType::Absolute,
            top: percent(20),
            left: percent(6),
            width: percent(88),
            height: percent(64),
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::flex(3, 1.),
            column_gap: px(12),
            ..default()
        },
    )).id();
    for (i, (color, justify, wrap)) in [
        (MINT, Justify::Left, LineBreak::WordBoundary),
        (GOLD, Justify::Center, LineBreak::AnyCharacter),
        (BLUE, Justify::Right, LineBreak::WordOrCharacter),
    ].into_iter().enumerate() {
        let radius = i as f32 * 24.;
        let mut card = commands.spawn((
            ChildOf(container),
            Pickable::IGNORE,
            Node {
                border: UiRect::all(px(if index == 1 { 3. + i as f32 * 3. } else { 0. })),
                border_radius: BorderRadius::all(px(if index == 1 { radius } else { 0. })),
                padding: UiRect::all(px(16)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                overflow: Overflow::clip(),
                ..default()
            },
            BorderColor::all(color),
            BackgroundColor(if text || index != 0 { NIGHT } else { color }),
        ));
        if text {
            let card_id = card.id();
            let label = commands.spawn((
                ChildOf(card_id),
                Text::new(format!("{justify:?}\n")),
                TextColor(color),
                TextFont::from_font_size(25.),
                TextLayout::new(justify, wrap),
                Node { width: percent(100), ..default() },
            )).id();
            commands.spawn((
                ChildOf(label),
                TextSpan::new([
                    "Aa Bb Cc 0123\nCafé • naïve\n+ - = / ? !",
                    "The quick brown fox jumps over the lazy dog. Uninterruptedwordwrap",
                    "One\nTwo short lines\nThree lines of text",
                ][index]),
                TextColor(Color::WHITE),
                TextFont::from_font_size(18.),
            ));
        } else {
            if index == 2 {
                card.insert(BackgroundGradient(vec![LinearGradient::to_top_right(vec![
                    ColorStop::auto(NIGHT),
                    ColorStop::auto(color),
                ]).into()]));
            }
            let card_id = card.id();
            commands.spawn((
                ChildOf(card_id),
                Text::new(format!("{} {}", ["Grid", "Border", "Gradient"][index], i + 1)),
                TextFont::from_font_size(24.),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn setup(id: &str) -> (App, Entity) {
        let mut app = App::new();
        plugin(&mut app);
        let world = app.world_mut();
        world.init_resource::<ButtonInput<KeyCode>>();
        world.init_resource::<Time>();
        world.init_resource::<Time<Real>>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<StandardMaterial>>();
        let root = world.spawn((Node::default(), Transform::default())).id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        (app, root)
    }

    #[test]
    fn overlay_uses_real_elapsed_time_and_honors_blocked_input() {
        let (mut app, _) = setup("diagnostics_overlay");
        app.insert_resource(ControlsBlocked(true));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyF);
        app.world_mut().resource_mut::<Time<Real>>().advance_by(Duration::from_millis(125));
        app.update();
        app.update();
        let world = app.world_mut();
        let (text, node) = world.query_filtered::<(&Text, &Node), With<Meter>>().single(world).unwrap();
        assert!(text.0.starts_with("8.0 FPS   /   125.00 ms"));
        assert!(text.0.contains("Archetypes"));
        assert_ne!(node.display, Display::None);
    }

    #[test]
    fn schedule_is_read_after_update() {
        let (mut app, _) = setup("schedule_data");
        app.update();
        let world = app.world_mut();
        let count = world.resource::<Schedules>().get(Update).unwrap().systems_len();
        let text = world.query_filtered::<&Text, With<SchedulePanel>>().single(world).unwrap();
        assert!(text.0.contains(&format!("{count} systems")));
        assert!(text.0.contains("cycle  ->  spin"), "{}", text.0);
    }

    #[test]
    fn editor_only_changes_the_selected_sample() {
        let (mut app, _) = setup("custom_inspector_panel");
        let world = app.world_mut();
        world.resource_mut::<Time>().advance_by(Duration::from_millis(100));
        let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Tab);
        keys.press(KeyCode::ArrowUp);
        app.update();
        let world = app.world_mut();
        let inspector = world.query::<&Inspector>().single(world).unwrap();
        assert_eq!(inspector.selected, 1);
        assert_eq!(world.get::<Transform>(inspector.targets[0]).unwrap().scale, Vec3::ONE);
        assert!(world.get::<Transform>(inspector.targets[1]).unwrap().scale.x > 1.);
    }

    #[test]
    fn space_replaces_the_test_scene_and_despawns_its_camera() {
        let (mut app, root) = setup("testbed_3d");
        let world = app.world_mut();
        let page = world.get::<Testbed>(root).unwrap().page;
        let camera = world.query_filtered::<Entity, With<Camera3d>>().single(world).unwrap();
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Space);
        app.update();
        let world = app.world_mut();
        assert!(world.get_entity(page).is_err());
        assert!(world.get_entity(camera).is_err());
        assert_eq!(world.query::<&Camera3d>().iter(world).count(), 1);
        assert_eq!(world.get::<Testbed>(root).unwrap().index, 1);
    }

    #[test]
    fn render_starters_clean_up_with_their_root() {
        for id in [
            "infinite_grid",
            "infinite_grid_2d",
            "local_inspector",
            "testbed_2d",
            "testbed_3d",
            "testbed_text",
            "testbed_ui",
        ] {
            let (mut app, root) = setup(id);
            app.update();
            let world = app.world_mut();
            let children = world.get::<Children>(root).unwrap().to_vec();
            assert!(!children.is_empty());
            world.despawn(root);
            assert!(children.iter().all(|&entity| world.get_entity(entity).is_err()));
            assert_eq!(world.query::<&ChildOf>().iter(world).count(), 0);
        }
    }
}
