use crate::bevy_controls::ControlsBlocked;
use bevy::{prelude::*, ui::experimental::GhostNode};

const SLATE: Color = Color::srgb_u8(39, 52, 76);
const BLUE: Color = Color::srgb_u8(45, 91, 179);
const TEAL: Color = Color::srgb_u8(16, 123, 119);
const PURPLE: Color = Color::srgb_u8(112, 73, 175);
const GOLD: Color = Color::srgb_u8(255, 191, 71);
const CYAN: Color = Color::srgb_u8(81, 224, 224);

#[derive(Component)]
enum Motion {
    Slide,
    Rotate(f32),
    Tile,
}

#[derive(Component)]
enum Control {
    Shadow,
    ClipMargin,
    Remove,
    Hide,
    ImageFrame,
}

#[derive(Component, Default)]
pub(super) struct ScaleSample(Option<f32>);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (animate, adjust, scale_ui, update_overflow_debug))
        .add_observer(restore_scale);
}

fn centered(width: Val, height: Val) -> Node {
    Node {
        width,
        height,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        column_gap: px(12),
        row_gap: px(12),
        ..default()
    }
}

fn panel(commands: &mut Commands, parent: Entity, node: Node, color: Color) -> Entity {
    commands
        .spawn((node, BackgroundColor(color), ChildOf(parent)))
        .id()
}

fn label(commands: &mut Commands, parent: Entity, text: &str) {
    commands.spawn((
        Text::new(text),
        TextFont::from_font_size(17.),
        ChildOf(parent),
    ));
}

fn tile(commands: &mut Commands, parent: Entity, text: &str, color: Color) -> Entity {
    let node = centered(px(112), px(68));
    let id = panel(commands, parent, node, color);
    label(commands, id, text);
    id
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let mut stage = centered(percent(100), percent(100));
    match id {
        "display_and_visibility" | "size_constraints" | "flex_layout" | "image_node_resizing" => {
            stage.flex_direction = FlexDirection::Column;
        }
        "overflow" | "overflow_clip_margin" | "box_shadow" => stage.column_gap = px(96),
        "grid" | "named_grid" | "overflow_debug" | "overflow_transform" | "fixed_node"
        | "ghost_nodes" | "ui_scaling" | "ui_transform" => {}
        _ => return false,
    }
    let stage = panel(commands, root, stage, Color::NONE);
    match id {
        "box_shadow" => {
            for (caption, blur) in [("Hard", 0.), ("Soft", 12.), ("Adjustable", 28.)] {
                let card = tile(commands, stage, caption, SLATE);
                commands.entity(card).insert(shadow(blur));
                if caption == "Adjustable" {
                    commands.entity(card).insert(Control::Shadow);
                }
            }
        }
        "display_and_visibility" => {
            for (name, control) in [("Visibility", Control::Hide), ("Display", Control::Remove)] {
                let row = panel(commands, stage, centered(percent(80), px(96)), SLATE);
                tile(commands, row, name, BLUE);
                let middle = tile(commands, row, "Space", PURPLE);
                commands.entity(middle).insert(control);
                tile(commands, row, "Next", TEAL);
            }
        }
        "overflow" | "overflow_clip_margin" => {
            for right in [false, true] {
                let mut node = centered(px(160), px(128));
                if right || id == "overflow_clip_margin" {
                    node.overflow = Overflow::clip();
                }
                let adjustable = right && id == "overflow_clip_margin";
                if adjustable {
                    node.overflow_clip_margin.margin = 20.;
                }
                let frame = panel(commands, stage, node, SLATE);
                commands
                    .entity(frame)
                    .insert(Outline::new(px(2), px(0), GOLD));
                if adjustable {
                    commands.entity(frame).insert(Control::ClipMargin);
                }
                // Flex shrinking would consume the overflow before clipping.
                let mut node = centered(px(244), px(60));
                node.flex_shrink = 0.;
                let bar = panel(commands, frame, node, BLUE);
                commands
                    .entity(bar)
                    .insert(UiTransform::from_rotation(Rot2::radians(0.35)));
                label(commands, bar, "Overflow");
            }
        }
        "overflow_debug" => overflow_debug(commands, stage),
        "overflow_transform" => {
            let mut parent = stage;
            for (size, color, edge, speed) in [(282, SLATE, GOLD, 0.25), (226, BLUE, CYAN, -0.6)] {
                let mut node = centered(px(size), px(size));
                node.overflow = Overflow::clip();
                node.flex_shrink = 0.;
                parent = panel(commands, parent, node, color);
                commands
                    .entity(parent)
                    .insert(Outline::new(px(3), px(0), edge));
                commands.entity(parent).insert(Motion::Rotate(speed));
            }
            for n in ["A", "B", "C", "D", "E"] {
                let mut stripe = centered(px(58), px(320));
                stripe.flex_shrink = 0.;
                let child = panel(commands, parent, stripe, TEAL);
                label(commands, child, n);
            }
        }
        "size_constraints" => {
            for (name, min, max, color) in [
                ("70%", Val::Auto, Val::Auto, SLATE),
                ("Min 240", px(240), Val::Auto, BLUE),
                ("Max 600", Val::Auto, px(600), PURPLE),
                ("Both", px(240), px(600), TEAL),
            ] {
                let mut bar = centered(percent(70), px(54));
                bar.min_width = min;
                bar.max_width = max;
                let child = panel(commands, stage, bar, color);
                label(commands, child, name);
            }
        }
        "flex_layout" => {
            for (justify, align) in [
                (JustifyContent::Start, AlignItems::Start),
                (JustifyContent::Center, AlignItems::Center),
                (JustifyContent::SpaceBetween, AlignItems::End),
                (JustifyContent::SpaceAround, AlignItems::Stretch),
            ] {
                let mut node = centered(percent(82), px(86));
                node.justify_content = justify;
                node.align_items = align;
                let row = panel(commands, stage, node, SLATE);
                for (color, height) in [(TEAL, px(42)), (BLUE, Val::Auto), (PURPLE, px(62))] {
                    let block = panel(commands, row, centered(percent(18), height), color);
                    label(commands, block, if color == BLUE { "Auto" } else { "Px" });
                }
            }
        }
        "fixed_node" => {
            let parent = panel(commands, stage, centered(percent(60), percent(50)), SLATE);
            commands.entity(parent).insert(Motion::Slide);
            for (name, color) in [("Absolute", BLUE), ("Fixed", TEAL)] {
                let mut node = centered(px(108), px(60));
                node.position_type = PositionType::Absolute;
                node.left = px(20);
                node.bottom = px(20);
                let badge = panel(commands, parent, node, color);
                if name == "Fixed" {
                    commands.entity(badge).insert(FixedNode);
                }
                label(commands, badge, name);
            }
        }
        "ghost_nodes" => {
            tile(commands, stage, "A", BLUE);
            let ghost = commands.spawn((GhostNode, ChildOf(stage))).id();
            tile(commands, ghost, "B", PURPLE);
            tile(commands, ghost, "C", PURPLE);
            tile(commands, stage, "D", BLUE);
        }
        "grid" | "named_grid" => grid(commands, stage, id == "named_grid"),
        "ui_scaling" => {
            let card = panel(commands, stage, centered(px(320), px(100)), SLATE);
            commands.entity(card).insert(ScaleSample(None));
            tile(commands, card, "320 x 100", TEAL);
            label(commands, card, "UI scale");
        }
        "ui_transform" => {
            tile(commands, stage, "Left", BLUE);
            let center = tile(commands, stage, "Middle", TEAL);
            commands.entity(center).insert(Motion::Tile);
            tile(commands, stage, "Right", BLUE);
        }
        "image_node_resizing" => image_frames(commands, stage),
        _ => unreachable!(),
    }
    true
}

fn shadow(blur: f32) -> BoxShadow {
    BoxShadow::new(CYAN, px(8), px(12), px(2), px(blur))
}

// Bevy 0.20 uses numeric line placements. Resolve the demo's named template
// and line labels to one-based, end-exclusive tracks before passing it to UI.
const AREAS: [[&str; 3]; 3] = [
    ["header", "header", "header"],
    ["sidebar", "main", "inspector"],
    ["footer", "footer", "footer"],
];

fn area(name: &str) -> Option<(GridPlacement, GridPlacement)> {
    for (index, row) in AREAS.iter().enumerate() {
        if let Some(start) = row.iter().position(|&cell| cell == name) {
            let width = row[start..]
                .iter()
                .take_while(|&&cell| cell == name)
                .count();
            return Some((
                GridPlacement::start(index as i16 + 1),
                GridPlacement::start_span(start as i16 + 1, width as u16),
            ));
        }
    }
    None
}

fn grid(commands: &mut Commands, stage: Entity, named: bool) {
    let mut node = centered(percent(86), percent(68));
    node.display = Display::Grid;
    node.align_items = AlignItems::Stretch;
    node.grid_template_columns = vec![GridTrack::flex(1.), GridTrack::flex(3.)];
    if named {
        node.grid_template_columns.push(GridTrack::flex(1.));
    }
    node.grid_template_rows = vec![GridTrack::px(58.), GridTrack::flex(1.), GridTrack::px(44.)];
    let parent = panel(commands, stage, node, Color::NONE);
    for (name, color) in [
        ("header", BLUE),
        ("sidebar", PURPLE),
        ("main", SLATE),
        ("inspector", TEAL),
        ("footer", BLUE),
    ] {
        let mut cell = centered(Val::Auto, Val::Auto);
        if named {
            (cell.grid_row, cell.grid_column) = area(name).expect("demo template contains panel");
        } else if name == "inspector" {
            continue;
        } else if matches!(name, "header" | "footer") {
            cell.grid_column = GridPlacement::span(2);
        }
        if name == "main" {
            cell.display = Display::Grid;
            cell.align_items = AlignItems::Stretch;
            cell.grid_template_columns = RepeatedGridTrack::flex(3, 1.);
            cell.grid_template_rows = RepeatedGridTrack::flex(2, 1.);
            cell.padding = UiRect::all(px(12));
        }
        let child = panel(commands, parent, cell, color);
        if name != "main" {
            label(commands, child, name);
        } else if named {
            let lines = ["left", "center", "detail", "right"];
            let line = |name| lines.iter().position(|&v| v == name).unwrap() as i16 + 1;
            for (start, end) in [("left", "right"), ("left", "center"), ("center", "right")] {
                let mut item = centered(Val::Auto, Val::Auto);
                item.grid_column = GridPlacement::start_end(line(start), line(end));
                let block = panel(commands, child, item, BLUE);
                label(commands, block, &format!("{start} / {end}"));
            }
        } else {
            for color in [BLUE, TEAL, PURPLE, TEAL, PURPLE, BLUE] {
                panel(commands, child, Node::default(), color);
            }
        }
    }
}

#[derive(Component, Default)]
struct OverflowDebug {
    mode: usize,
    size: usize,
    playing: bool,
    elapsed: f32,
}

#[derive(Component)]
struct ClipFrame;

#[derive(Component)]
enum ClipMotion {
    Move,
    Scale,
    Rotate,
}

fn overflow_debug(commands: &mut Commands, stage: Entity) {
    commands.spawn((
        ChildOf(stage),
        OverflowDebug::default(),
        Text::default(),
        TextFont::from_font_size(17.),
        Node {
            position_type: PositionType::Absolute,
            bottom: percent(3),
            ..default()
        },
    ));
    let grid = panel(
        commands,
        stage,
        Node {
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::px(3, 150.),
            grid_template_rows: RepeatedGridTrack::px(2, 150.),
            row_gap: px(80),
            column_gap: px(80),
            ..default()
        },
        Color::NONE,
    );
    commands.queue(move |world: &mut World| {
        let image = world.resource_mut::<Assets<Image>>().add(roundel());
        let mut commands = world.commands();
        for row in 0..2 {
            for motion in [ClipMotion::Move, ClipMotion::Scale, ClipMotion::Rotate] {
                let mut node = centered(percent(100), percent(100));
                node.overflow = Overflow::clip();
                let frame = panel(&mut commands, grid, node, SLATE);
                commands
                    .entity(frame)
                    .insert((ClipFrame, Outline::new(px(2), px(0), CYAN)));
                let mut content = commands.spawn((
                    ChildOf(frame),
                    motion,
                    Node {
                        flex_shrink: 0.,
                        ..default()
                    },
                ));
                if row == 0 {
                    content.insert(ImageNode::new(image.clone()));
                } else {
                    content.insert((
                        Text::new("Bevy"),
                        TextLayout::no_wrap(),
                        TextFont::from_font_size(90.),
                    ));
                }
            }
        }
    });
}

fn update_overflow_debug(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut status: Query<(&mut OverflowDebug, &mut Text)>,
    mut frames: Query<&mut Node, With<ClipFrame>>,
    mut items: Query<(&ClipMotion, &mut UiTransform)>,
) {
    let Ok((mut state, mut text)) = status.single_mut() else {
        return;
    };
    let modes = [
        (Overflow::clip(), "Clip X + Y"),
        (Overflow::visible(), "Visible"),
        (Overflow::clip_y(), "Clip Y"),
        (Overflow::clip_x(), "Clip X"),
    ];
    let sizes = [(100, 100), (100, 30), (30, 100)];
    if let Some(keys) = keys.filter(|_| !blocked.is_some_and(|b| b.0)) {
        if keys.just_pressed(KeyCode::KeyO) {
            state.mode = (state.mode + 1) % modes.len();
        }
        if keys.just_pressed(KeyCode::KeyS) {
            state.size = (state.size + 1) % sizes.len();
        }
        if keys.just_pressed(KeyCode::Space) {
            state.playing = !state.playing;
        }
    }
    if state.is_changed() {
        let (overflow, mode) = modes[state.mode];
        let (width, height) = sizes[state.size];
        for mut frame in &mut frames {
            frame.overflow = overflow;
            frame.width = percent(width);
            frame.height = percent(height);
        }
        let playback = if state.playing { "Playing" } else { "Paused" };
        text.0 = format!("{mode}   |   {width}% × {height}%   |   {playback}");
    }
    if state.playing {
        state.elapsed = (state.elapsed + time.delta_secs()) % 4.;
    } else if !state.is_added() {
        return;
    }
    let (sin, cos) = (state.elapsed * std::f32::consts::TAU / 4.).sin_cos();
    for (motion, mut transform) in &mut items {
        match motion {
            ClipMotion::Move => transform.translation = Val2::percent(-50. * cos, -50. * sin),
            ClipMotion::Scale => {
                transform.scale = Vec2::new(1. + 0.5 * cos.max(0.), 1. + 0.5 * (-cos).max(0.));
            }
            ClipMotion::Rotate => transform.rotation = Rot2::radians(cos * 45.),
        }
    }
}

fn roundel() -> Image {
    let mut image = Image::default();
    let mut size = image.texture_descriptor.size;
    size.width = 160;
    size.height = 96;
    image.resize(size);
    for y in 0..size.height {
        for x in 0..size.width {
            let r = Vec2::new(x as f32 - 80., y as f32 - 48.).length();
            let color = if r < 30. {
                GOLD
            } else if r < 38. {
                TEAL
            } else {
                BLUE
            };
            image
                .set_color_at(x, y, color)
                .expect("in-bounds RGBA pixel");
        }
    }
    image
}

fn image_frames(commands: &mut Commands, stage: Entity) {
    // Use a locally generated roundel so nonuniform stretching is easy to see.
    commands.queue(move |world: &mut World| {
        let handle = world.resource_mut::<Assets<Image>>().add(roundel());
        let mut commands = world.commands();
        for (name, mode) in [
            ("Auto", NodeImageMode::Auto),
            ("Stretch", NodeImageMode::Stretch),
        ] {
            label(&mut commands, stage, name);
            let frame = panel(&mut commands, stage, centered(px(330), px(126)), SLATE);
            commands.entity(frame).insert(Control::ImageFrame);
            let node = if matches!(mode, NodeImageMode::Auto) {
                Node {
                    max_width: percent(100),
                    max_height: percent(100),
                    ..default()
                }
            } else {
                centered(percent(100), percent(100))
            };
            commands.spawn((
                node,
                ImageNode {
                    image_mode: mode,
                    ..ImageNode::new(handle.clone())
                },
                ChildOf(frame),
            ));
        }
    });
}

fn animate(time: Res<Time>, mut items: Query<(&Motion, &mut UiTransform)>) {
    let t = time.elapsed_secs();
    for (motion, mut transform) in &mut items {
        match motion {
            Motion::Slide => transform.translation = Val2::px(72. * t.sin(), 0.),
            Motion::Rotate(speed) => {
                transform.rotation = Rot2::radians(t * speed);
                transform.scale = Vec2::splat(1. + 0.12 * t.sin());
            }
            Motion::Tile => {
                transform.rotation = Rot2::radians(0.45 * t.sin());
                transform.translation = Val2::px(0., 52. * t.cos());
                transform.scale = Vec2::splat(1. + 0.2 * t.sin());
            }
        }
    }
}

fn adjust(
    keys: Res<ButtonInput<KeyCode>>,
    mut items: Query<(&Control, &mut Node, &mut Visibility, Option<&mut BoxShadow>)>,
) {
    let pressed = |key| i32::from(keys.just_pressed(key)) as f32;
    let dy = pressed(KeyCode::ArrowUp) - pressed(KeyCode::ArrowDown);
    let dx = pressed(KeyCode::ArrowRight) - pressed(KeyCode::ArrowLeft);
    let toggle = keys.just_pressed(KeyCode::Space);
    for (control, mut node, mut visible, shadow) in &mut items {
        match control {
            Control::Remove if toggle => {
                node.display = if node.display == Display::None {
                    Display::Flex
                } else {
                    Display::None
                };
            }
            Control::Hide if toggle => {
                *visible = if *visible == Visibility::Hidden {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
            }
            Control::Shadow if dy != 0. => {
                if let Some(mut shadow) = shadow {
                    if let Val::Px(blur) = shadow.0[0].blur_radius {
                        shadow.0[0].blur_radius = px((blur + dy * 4.).clamp(0., 64.));
                    }
                }
            }
            Control::ClipMargin if dy != 0. => {
                let margin = &mut node.overflow_clip_margin.margin;
                *margin = (*margin + dy * 4.).clamp(0., 48.);
            }
            Control::ImageFrame if dx != 0. || dy != 0. => {
                if let (Val::Px(w), Val::Px(h)) = (node.width, node.height) {
                    node.width = px((w + dx * 24.).clamp(80., 600.));
                    node.height = px((h + dy * 12.).clamp(48., 220.));
                }
            }
            _ => {}
        }
    }
}

fn scale_ui(
    keys: Res<ButtonInput<KeyCode>>,
    mut scale: ResMut<UiScale>,
    mut samples: Query<&mut ScaleSample>,
) {
    for mut sample in &mut samples {
        let base = *sample.0.get_or_insert(scale.0);
        if keys.just_pressed(KeyCode::ArrowUp) {
            scale.0 = (scale.0 * 1.25).min(base * 2.);
        } else if keys.just_pressed(KeyCode::ArrowDown) {
            scale.0 = (scale.0 / 1.25).max(base * 0.5);
        }
    }
}

fn restore_scale(
    event: On<Remove<ScaleSample>>,
    samples: Query<&ScaleSample>,
    mut scale: ResMut<UiScale>,
) {
    if let Ok(ScaleSample(Some(base))) = samples.get(event.entity) {
        scale.0 = *base;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn debug_app() -> App {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, update_overflow_debug);
        let world = app.world_mut();
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs(1));
        let root = world.spawn(Node::default()).id();
        assert!(spawn("overflow_debug", root, &mut world.commands()));
        world.flush();
        app.update();
        app
    }

    fn press(app: &mut App, keys: &[KeyCode]) {
        for &key in keys {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
        }
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
    }

    #[test]
    fn debug_frames_cycle_clipping_and_size() {
        let mut app = debug_app();
        let mut frames = app.world_mut().query_filtered::<&Node, With<ClipFrame>>();
        for (mode, width, height) in [
            (Overflow::clip(), 100, 100),
            (Overflow::visible(), 100, 30),
            (Overflow::clip_y(), 30, 100),
            (Overflow::clip_x(), 100, 100),
            (Overflow::clip(), 100, 30),
        ] {
            assert_eq!(frames.iter(app.world()).count(), 6);
            for node in frames.iter(app.world()) {
                assert_eq!(node.overflow, mode);
                assert_eq!(node.width, percent(width));
                assert_eq!(node.height, percent(height));
            }
            press(&mut app, &[KeyCode::KeyO, KeyCode::KeyS]);
        }
    }

    #[test]
    fn debug_controls_respect_gate_and_pause_motion() {
        let mut app = debug_app();
        let mut items = app
            .world_mut()
            .query_filtered::<&UiTransform, With<ClipMotion>>();
        let initial: Vec<_> = items.iter(app.world()).copied().collect();
        assert_eq!(initial.len(), 6);
        app.insert_resource(ControlsBlocked(true));
        press(&mut app, &[KeyCode::KeyO, KeyCode::KeyS, KeyCode::Space]);
        let mut status = app.world_mut().query::<&OverflowDebug>();
        let state = status.single(app.world()).unwrap();
        assert_eq!((state.mode, state.size, state.playing), (0, 0, false));
        assert!(items.iter(app.world()).eq(&initial));
        app.insert_resource(ControlsBlocked(false));
        press(&mut app, &[KeyCode::Space]);
        let moved: Vec<_> = items.iter(app.world()).copied().collect();
        assert!(initial.iter().zip(&moved).all(|(a, b)| a != b));
        press(&mut app, &[KeyCode::Space]);
        app.update();
        assert!(items.iter(app.world()).eq(&moved));
        press(&mut app, &[KeyCode::Space]);
        assert_eq!(status.single(app.world()).unwrap().elapsed, 2.);
    }

    #[test]
    fn named_areas_span_template_tracks() {
        assert_eq!(
            area("footer"),
            Some((GridPlacement::start(3), GridPlacement::start_span(1, 3)))
        );
        assert_eq!(
            area("main"),
            Some((GridPlacement::start(2), GridPlacement::start_span(2, 1)))
        );
        assert_eq!(area("unknown"), None);
    }

    #[test]
    fn display_and_visibility_toggle_independently() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, adjust);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("display_and_visibility", root, &mut world.commands()));
        world.flush();
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Space);
        app.update();
        let world = app.world_mut();
        let mut items = world.query::<(&Control, &Node, &Visibility)>();
        assert_eq!(items.iter(world).count(), 2);
        for (control, node, visibility) in items.iter(world) {
            match control {
                Control::Hide => {
                    assert_eq!(node.display, Display::Flex);
                    assert_eq!(*visibility, Visibility::Hidden);
                }
                Control::Remove => {
                    assert_eq!(node.display, Display::None);
                    assert_ne!(*visibility, Visibility::Hidden);
                }
                _ => panic!("unexpected control"),
            }
        }
    }

    #[test]
    fn removing_sample_restores_original_ui_scale() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(UiScale(1.5))
            .add_systems(Update, scale_ui)
            .add_observer(restore_scale);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("ui_scaling", root, &mut world.commands()));
        world.flush();
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ArrowUp);
        app.update();
        assert!(app.world().resource::<UiScale>().0 > 1.5);
        app.world_mut().despawn(root);
        assert_eq!(app.world().resource::<UiScale>().0, 1.5);
    }
}
