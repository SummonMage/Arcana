//! Interactive UI examples. State and observers live under the lab root, not in a shared demo.
use bevy::{
    input::mouse::MouseScrollUnit,
    input_focus::{
        AutoFocus, InputFocus,
        directional_navigation::{DirectionalNavigationMap, DirectionalNavigationPlugin},
        tab_navigation::{TabGroup, TabIndex, TabNavigationPlugin},
    },
    math::CompassOctant,
    picking::hover::Hovered,
    prelude::*,
    ui::{
        Checked, InteractionDisabled, Pressed, Selected,
        auto_directional_navigation::{AutoDirectionalNavigation, AutoDirectionalNavigator},
    },
    ui_widgets as widgets,
};

const PANEL: Color = Color::srgb(0.055, 0.09, 0.15);
const IDLE: Color = Color::srgb(0.14, 0.23, 0.34);
const HOVER: Color = Color::srgb(0.21, 0.39, 0.55);
const ACTIVE: Color = Color::srgb(0.02, 0.45, 0.42);
const FOCUS: Color = Color::srgb(1.0, 0.76, 0.35);

pub(super) fn plugin(app: &mut App) {
    // DefaultPlugins provides focus dispatch and the headless widget plugins in both clients.
    if !app.is_plugin_added::<TabNavigationPlugin>() {
        app.add_plugins(TabNavigationPlugin);
    }
    if !app.is_plugin_added::<DirectionalNavigationPlugin>() {
        app.add_plugins(DirectionalNavigationPlugin);
    }
    app.add_systems(Update, (paint, show_slider, show_tab, update_routes))
        .add_systems(
            Update,
            toggle_widgets.before(paint).run_if(resource_exists::<ButtonInput<KeyCode>>),
        )
        .add_systems(
            Update,
            navigate
                .after(update_routes)
                .run_if(resource_exists::<InputFocus>)
                .run_if(resource_exists::<ButtonInput<KeyCode>>),
        );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let setup: fn(&mut Commands, Entity) = match id {
        "button" => |c, p| {
            let status = text(c, p, "Activations: 0");
            let button = counter(c, p, status, "Press me");
            c.entity(button).insert(AutoFocus);
        },
        "ui_drag_and_drop" => tiles,
        "vertical_slider" => levels,
        "scroll" => nested_scroll,
        "drag_to_scroll" => |c, p| scroll(c, p, false),
        "scrollbars" => |c, p| scroll(c, p, true),
        "headless_tree" => tree,
        "headless_split_pane" => |c, p| panes(c, p, false),
        "headless_tabs" => |c, p| tabs(c, p, &["Home", "Edit", "View"], false),
        "dock" => |c, p| panes(c, p, true),
        "standard_widgets" => |c, p| controls(c, p, false),
        "standard_widgets_observers" => |c, p| controls(c, p, true),
        "tab_navigation" => tab_order,
        "directional_navigation" => |c, p| grid(c, p, false),
        "directional_navigation_overrides" => |c, p| grid(c, p, true),
        _ => return false,
    };
    let panel = commands.spawn((
        ChildOf(root),
        Node {
            position_type: PositionType::Absolute,
            top: percent(22),
            bottom: percent(3),
            left: percent(7),
            right: percent(7),
            ..stack()
        },
        TabGroup::new(0),
        Pickable::IGNORE,
    )).id();
    setup(commands, panel);
    true
}

fn stack() -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        row_gap: px(10),
        ..default()
    }
}

fn row(c: &mut Commands, parent: Entity) -> Entity {
    c.spawn((ChildOf(parent), Node {
        column_gap: px(8),
        align_items: AlignItems::Center,
        ..default()
    })).id()
}

fn text(c: &mut Commands, parent: Entity, value: &str) -> Entity {
    c.spawn((
        ChildOf(parent),
        Text::new(value),
        TextFont::from_font_size(17.),
        Pickable::IGNORE,
    )).id()
}

#[derive(Component)]
struct Control;

fn control(c: &mut Commands, parent: Entity, title: &str) -> Entity {
    let entity = c.spawn((
        ChildOf(parent),
        Control,
        Hovered::default(),
        Node {
            height: px(42),
            min_width: px(76),
            padding: UiRect::horizontal(px(14)),
            border: UiRect::all(px(2)),
            border_radius: BorderRadius::all(px(6)),
            ..stack()
        },
        BackgroundColor(IDLE),
        BorderColor::all(Color::NONE),
    )).id();
    text(c, entity, title);
    entity
}

fn paint(
    focus: Option<Res<InputFocus>>,
    mut controls: Query<(
        Entity, &Hovered, Has<Pressed>, Has<Selected>, Has<Checked>, Has<InteractionDisabled>,
        &mut BackgroundColor, &mut BorderColor,
    ), With<Control>>,
) {
    let focus = focus.and_then(|f| f.get());
    for (e, hover, pressed, selected, checked, disabled, mut bg, mut border) in &mut controls {
        let color = if disabled {
            PANEL
        } else if pressed {
            Color::srgb(0.64, 0.32, 0.13)
        } else if selected || checked {
            ACTIVE
        } else if hover.get() {
            HOVER
        } else {
            IDLE
        };
        bg.set_if_neq(BackgroundColor(color));
        border.set_if_neq(BorderColor::all(if focus == Some(e) { FOCUS } else { Color::NONE }));
    }
}

#[derive(Component, Default)]
struct Clicks(u32);

fn counter(c: &mut Commands, parent: Entity, status: Entity, title: &'static str) -> Entity {
    let button = control(c, parent, title);
    c.entity(button)
        .insert((widgets::Button, TabIndex(0), Clicks::default()))
        .observe(move |on: On<widgets::Activate>, mut clicks: Query<&mut Clicks>, mut labels: Query<&mut Text>| {
            if let (Ok(mut count), Ok(mut label)) = (clicks.get_mut(on.entity), labels.get_mut(status)) {
                count.0 += 1;
                label.0 = format!("{title}  /  Activations: {}", count.0);
            }
        });
    button
}

#[derive(Component)]
struct StandardWidgets {
    controls: Vec<Entity>,
    disabled: bool,
}

fn toggle_widgets(
    keys: Res<ButtonInput<KeyCode>>,
    mut panels: Query<(&mut StandardWidgets, &mut Text)>,
    mut commands: Commands,
) {
    if !keys.just_pressed(KeyCode::KeyD) {
        return;
    }
    for (mut panel, mut hint) in &mut panels {
        panel.disabled = !panel.disabled;
        for &entity in &panel.controls {
            if panel.disabled {
                commands.entity(entity).insert(InteractionDisabled);
            } else {
                commands.entity(entity).remove::<InteractionDisabled>();
            }
        }
        hint.0 = if panel.disabled { "Disabled · D to enable" } else { "Enabled · D to disable" }.into();
    }
}

#[derive(Component)]
struct TrackMode(widgets::TrackClick);

fn controls(c: &mut Commands, p: Entity, events: bool) {
    use widgets::TrackClick::{Drag, Snap, Step};

    let status = text(c, p, if events { "Waiting for widget events" } else { "Activations: 0" });
    let buttons = row(c, p);
    let button = counter(c, buttons, status, "Press me");
    c.entity(button).insert(AutoFocus);
    let check = control(c, buttons, "Checkbox");
    c.entity(check)
        .insert((widgets::Checkbox, TabIndex(0)))
        .observe(widgets::checkbox_self_update)
        .observe(move |on: On<widgets::ValueChange<bool>>, mut labels: Query<&mut Text>| {
            if let Ok(mut label) = labels.get_mut(status) {
                label.set_if_neq(Text::new(format!("Checkbox changed: {}", on.value)));
            }
        });
    let slider = slider(c, p, false, 50., if events { Drag } else { Snap });
    let mut controls = vec![button, check, slider];
    if events {
        c.entity(slider).observe(move |on: On<widgets::ValueChange<f32>>, mut labels: Query<&mut Text>| {
            if let Ok(mut label) = labels.get_mut(status) {
                label.set_if_neq(Text::new(format!("Slider changed: {:.0}", on.value)));
            }
        });
    } else {
        let group = row(c, p);
        text(c, group, "Track Click:");
        for mode in [Drag, Step, Snap] {
            let radio = control(c, group, &format!("{mode:?}"));
            c.entity(radio).insert((widgets::RadioButton, TrackMode(mode)));
            if mode == Snap {
                c.entity(radio).insert(Checked);
            }
            controls.push(radio);
        }
        c.entity(group)
            .insert((widgets::RadioGroup, TabIndex(0)))
            .observe(widgets::radio_self_update)
            .observe(move |on: On<widgets::ValueChange<Entity>>, modes: Query<&TrackMode>,
                           mut sliders: Query<&mut widgets::Slider>, mut labels: Query<&mut Text>| {
                if let (Ok(mode), Ok(mut slider), Ok(mut label)) =
                    (modes.get(on.value), sliders.get_mut(slider), labels.get_mut(status)) {
                    slider.track_click = mode.0;
                    label.set_if_neq(Text::new(format!("Track Click: {:?}", mode.0)));
                }
            });
    }
    let hint = text(c, p, "Enabled · D to disable");
    c.entity(hint).insert(StandardWidgets { controls, disabled: false });
}

#[derive(Component)]
struct Meter {
    thumb: Entity,
    label: Entity,
    vertical: bool,
}

fn levels(c: &mut Commands, p: Entity) {
    let group = row(c, p);
    for value in [20., 65., 90.] {
        slider(c, group, true, value, widgets::TrackClick::Snap);
    }
    slider(c, p, false, 50., widgets::TrackClick::Snap);
}

fn slider(
    c: &mut Commands, parent: Entity, vertical: bool, value: f32, track_click: widgets::TrackClick,
) -> Entity {
    let group = c.spawn((ChildOf(parent), Node {
        flex_direction: if vertical { FlexDirection::Column } else { FlexDirection::Row },
        column_gap: px(12),
        ..stack()
    })).id();
    let label = text(c, group, "");
    c.entity(label).insert(Node { width: px(46), ..default() });
    let (width, height) = if vertical { (32., 170.) } else { (226., 28.) };
    let track = c.spawn((
        ChildOf(group),
        Node { width: px(width), height: px(height), ..default() },
        BackgroundColor(IDLE),
        widgets::Slider {
            track_click,
            orientation: if vertical { widgets::SliderOrientation::Vertical } else { widgets::SliderOrientation::Horizontal },
        },
        widgets::SliderValue(value),
        widgets::SliderRange::new(0., 100.),
        widgets::SliderStep(1.),
        widgets::SliderPrecision(0),
        TabIndex(0),
    )).observe(widgets::slider_self_update).id();
    // Percent travel is measured inside a rail one thumb shorter than the track.
    let rail = c.spawn((ChildOf(track), Pickable::IGNORE, Node {
        position_type: PositionType::Absolute,
        width: px(if vertical { width } else { width - 18. }),
        height: px(if vertical { height - 18. } else { height }),
        ..default()
    })).id();
    let thumb = c.spawn((
        ChildOf(rail),
        widgets::SliderThumb,
        Node {
            position_type: PositionType::Absolute,
            width: px(if vertical { width } else { 18. }),
            height: px(if vertical { 18. } else { height }),
            ..default()
        },
        BackgroundColor(ACTIVE),
    )).id();
    c.entity(track).insert(Meter { thumb, label, vertical });
    track
}

fn show_slider(
    meters: Query<(&Meter, &widgets::SliderValue), Changed<widgets::SliderValue>>,
    mut nodes: Query<&mut Node>,
    mut labels: Query<&mut Text>,
) {
    for (meter, value) in &meters {
        if let Ok(mut node) = nodes.get_mut(meter.thumb) {
            if meter.vertical {
                node.top = percent(100. - value.0);
            } else {
                node.left = percent(value.0);
            }
        }
        if let Ok(mut label) = labels.get_mut(meter.label) {
            label.set_if_neq(Text::new(format!("{:.0}%", value.0)));
        }
    }
}

#[derive(Component)]
struct Tile;

#[derive(Component)]
struct TileSlot;

fn tiles(c: &mut Commands, p: Entity) {
    let board = c.spawn((ChildOf(p), Node {
        display: Display::Grid,
        row_gap: px(6),
        column_gap: px(6),
        ..default()
    })).id();
    for i in 0..12 {
        let mut slot = c.spawn((
            ChildOf(board),
            TileSlot,
            Node {
                width: px(72),
                height: px(64),
                grid_row: GridPlacement::start(i / 4 + 1),
                grid_column: GridPlacement::start(i % 4 + 1),
                ..stack()
            },
            BackgroundColor(PANEL),
        ));
        // A blank slot trades positions with the dropped tile just like a numbered one.
        slot.observe(|on: On<PointerDragDrop>, mut slots: Query<(&mut Node, Has<Tile>), With<TileSlot>>| {
            if let Ok([(mut target, _), (mut source, true)]) = slots.get_many_mut([on.event_target(), on.dropped]) {
                std::mem::swap(&mut target.grid_row, &mut source.grid_row);
                std::mem::swap(&mut target.grid_column, &mut source.grid_column);
            }
        });
        if i >= 8 {
            continue;
        }
        let tile = slot.insert((
            Tile,
            Pickable { should_block_lower: false, is_hoverable: true },
            BackgroundColor(if (i + i / 4) % 2 == 0 { ACTIVE } else { IDLE }),
            GlobalZIndex::default(),
        ))
        .observe(|on: On<PointerDrag>, mut tiles: Query<(&mut UiTransform, &mut GlobalZIndex), With<Tile>>| {
            if let Ok((mut transform, mut z)) = tiles.get_mut(on.event_target()) {
                transform.translation = Val2::px(on.distance.x, on.distance.y);
                z.0 = 1;
            }
        })
        .observe(|on: On<PointerDragEnd>, mut tiles: Query<(&mut UiTransform, &mut GlobalZIndex), With<Tile>>| {
            if let Ok((mut transform, mut z)) = tiles.get_mut(on.event_target()) {
                transform.translation = Val2::ZERO;
                z.0 = 0;
            }
        }).id();
        text(c, tile, &(i + 1).to_string());
    }
}

#[cfg(test)]
mod tile_tests {
    use super::*;
    use bevy::{
        camera::NormalizedRenderTarget,
        picking::{backend::HitData, pointer::{Location, PointerId}},
    };

    #[test]
    fn empty_slots_move_to_the_source_and_occupied_slots_swap() {
        let mut world = World::new();
        let root = world.spawn_empty().id();
        tiles(&mut world.commands(), root);
        world.flush();
        let mut slots = world.query_filtered::<(Entity, Has<Tile>), With<TileSlot>>();
        let mut items = slots.iter(&world).filter_map(|(id, filled)| filled.then_some(id));
        let a = items.next().unwrap();
        let b = items.next().unwrap();
        let blank = slots.iter(&world).find(|(_, filled)| !filled).unwrap().0;
        let position = |world: &World, id| {
            let node = world.get::<Node>(id).unwrap();
            (node.grid_row, node.grid_column)
        };
        let start = [a, b, blank].map(|id| position(&world, id));
        let drop_on = |world: &mut World, dropped, entity| {
            world.trigger(PointerDragDrop {
                entity,
                dropped,
                pointer: Pointer::new(PointerId::Mouse, Location {
                    target: NormalizedRenderTarget::None { width: 800, height: 600 },
                    position: Vec2::ZERO,
                }),
                button: PointerButton::Primary,
                hit: HitData::new(root, 0., None, None),
            });
        };

        drop_on(&mut world, a, blank);
        assert_eq!([blank, b, a].map(|id| position(&world, id)), start);
        drop_on(&mut world, blank, b);
        assert_eq!([blank, b, a].map(|id| position(&world, id)), start);
        drop_on(&mut world, a, b);
        assert_eq!([blank, a, b].map(|id| position(&world, id)), start);
    }
}

fn scroll_limit(node: &ComputedNode) -> Vec2 {
    (node.content_size - node.size).max(Vec2::ZERO) * node.inverse_scale_factor
}

fn wheel(
    mut on: On<PointerScroll>,
    keys: Res<ButtonInput<KeyCode>>,
    mut lists: Query<(&Node, &ComputedNode, &mut ScrollPosition)>,
) {
    let Ok((style, node, mut pos)) = lists.get_mut(on.event_target()) else { return };
    let limit = scroll_limit(node);
    let step = match on.unit {
        MouseScrollUnit::Line => 21.,
        MouseScrollUnit::Pixel => 1.,
    };
    let event = on.event_mut();
    let (x, y) = if keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) {
        (&mut event.y, &mut event.x)
    } else {
        (&mut event.x, &mut event.y)
    };
    // Only consume axes that moved. An enclosing scroller can use the other
    // axis or take over when a list has reached its edge.
    for (axis, overflow, delta) in [(0, style.overflow.x, x), (1, style.overflow.y, y)] {
        if overflow != OverflowAxis::Scroll || *delta == 0. {
            continue;
        }
        let next = (pos.0[axis] - *delta * step).clamp(0., limit[axis]);
        if next != pos.0[axis] {
            pos.0[axis] = next;
            *delta = 0.;
        }
    }
    if on.x == 0. && on.y == 0. {
        on.propagate(false);
    }
}

fn nested_scroll(c: &mut Commands, p: Entity) {
    text(c, p, "Nested lists");
    let panel = c.spawn((
        ChildOf(p),
        Node {
            width: px(440),
            max_width: percent(100),
            height: px(240),
            overflow: Overflow::scroll(),
            column_gap: px(12),
            ..default()
        },
        ScrollPosition::default(),
    )).observe(wheel).id();
    for column in 0..5 {
        scroll_list(c, panel, 180, 320, column * 32);
    }
}

fn scroll_list(c: &mut Commands, p: Entity, width: i32, height: i32, offset: i32) -> Entity {
    let list = c.spawn((
        ChildOf(p),
        Node {
            width: px(width),
            height: px(height),
            flex_shrink: 0.,
            overflow: Overflow::scroll_y(),
            flex_direction: FlexDirection::Column,
            ..default()
        },
        ScrollPosition::default(),
        BackgroundColor(PANEL),
    )).observe(wheel).id();
    for i in 1..=32 {
        let stripe = c.spawn((
            ChildOf(list),
            Pickable::IGNORE,
            Node {
                height: px(40),
                flex_shrink: 0.,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(px(14)),
                ..default()
            },
            BackgroundColor(if i % 2 == 0 { IDLE } else { PANEL }),
        )).id();
        text(c, stripe, &format!("Item  {:02}", offset + i));
    }
    list
}

#[derive(Component, Default)]
struct DragOrigin(f32);

fn scroll(c: &mut Commands, p: Entity, bars: bool) {
    let frame = row(c, p);
    let list = scroll_list(c, frame, 298, 240, 0);
    if !bars {
        c.entity(list)
            .insert((DragOrigin::default(), super::layout::ScaleSample::default()))
            .observe(start_scroll)
            .observe(drag_scroll);
    }
    if bars {
        let track = c.spawn((
            ChildOf(frame),
            Node { width: px(20), height: px(240), ..default() },
            BackgroundColor(IDLE),
            widgets::Scrollbar {
                target: list,
                orientation: widgets::ControlOrientation::Vertical,
                min_thumb_length: 28.,
            },
        )).id();
        // With ghost_nodes, Bevy 0.20 only puts Node children on the UI picking
        // stack. Keep the thumb out of flow; Scrollbar sets its final bounds.
        c.spawn((
            ChildOf(track),
            widgets::ScrollbarThumb::default(),
            Node { position_type: PositionType::Absolute, ..default() },
            BackgroundColor(ACTIVE),
        ));
    }
}

fn start_scroll(
    on: On<PointerDragStart>,
    mut lists: Query<(&ComputedNode, &mut DragOrigin)>,
) {
    if let Ok((node, mut origin)) = lists.get_mut(on.entity) {
        origin.0 = node.scroll_position.y * node.inverse_scale_factor;
    }
}

fn drag_scroll(
    on: On<PointerDrag>,
    scale: Res<UiScale>,
    mut lists: Query<(&ComputedNode, &DragOrigin, &mut ScrollPosition)>,
) {
    if let Ok((node, origin, mut pos)) = lists.get_mut(on.entity) {
        pos.0.y = (origin.0 - on.distance.y / scale.0).clamp(0., scroll_limit(node).y);
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;
    use bevy::{
        camera::NormalizedRenderTarget,
        input::touch::TouchPhase,
        picking::{backend::HitData, pointer::{Location, PointerId}},
    };

    fn pointer() -> Pointer {
        Pointer::new(PointerId::Mouse, Location {
            target: NormalizedRenderTarget::None { width: 800, height: 600 },
            position: Vec2::ZERO,
        })
    }

    fn begin(world: &mut World, entity: Entity) {
        world.trigger(PointerDragStart {
            entity,
            pointer: pointer(),
            button: PointerButton::Primary,
            hit: HitData::new(entity, 0., None, None),
        });
    }

    fn drag(world: &mut World, entity: Entity, distance: Vec2) {
        world.trigger(PointerDrag {
            entity,
            pointer: pointer(),
            button: PointerButton::Primary,
            distance,
            delta: Vec2::ZERO,
        });
        world.flush();
    }

    fn standard_app(example: &str) -> App {
        let mut app = App::new();
        app.add_plugins((
            widgets::ButtonPlugin,
            widgets::CheckboxPlugin,
            widgets::RadioGroupPlugin,
            widgets::SliderPlugin,
        ))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<UiScale>()
        .init_resource::<PointerCaptureMap>()
        .add_systems(Update, (toggle_widgets, show_slider));
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(spawn(example, root, &mut world.commands()));
        world.flush();
        let (track, meter) = world.query::<(Entity, &Meter)>().single(world).unwrap();
        let thumb = meter.thumb;
        let mut node = world.get_mut::<ComputedNode>(track).unwrap();
        node.size = Vec2::new(220., 28.);
        node.inverse_scale_factor = 1.;
        world.get_mut::<ComputedNode>(thumb).unwrap().size = Vec2::splat(20.);
        app.update();
        app
    }

    fn click(world: &mut World, entity: Entity) {
        let mut pointer = pointer();
        pointer.position.x = 50.;
        let button = PointerButton::Primary;
        let hit = || HitData::new(entity, 0., None, None);
        world.trigger(PointerPress { entity, pointer: pointer.clone(), button, hit: hit(), count: 1 });
        world.flush();
        world.trigger(PointerClick {
            entity, pointer: pointer.clone(), button, hit: hit(), duration: default(), count: 1,
        });
        world.trigger(PointerRelease { entity, pointer, button, hit: hit() });
        world.flush();
    }

    fn label_with(world: &mut World, value: &str) -> Entity {
        world.query::<(Entity, &Text)>().iter(world)
            .find(|(_, text)| text.0 == value).unwrap().0
    }

    #[test]
    fn standard_controls_activate_once_and_d_disables_only_the_panel() {
        for example in ["standard_widgets", "standard_widgets_observers"] {
            let mut app = standard_app(example);
            let world = app.world_mut();
            let (hint, panel) = world.query::<(Entity, &StandardWidgets)>().single(world).unwrap();
            let controls = panel.controls.clone();
            let [button, check, track, ..] = controls[..] else { panic!() };
            let other = world.spawn(widgets::Button).id();
            click(world, button);
            let status = label_with(world, "Press me  /  Activations: 1");
            click(world, check);
            assert!(world.get::<Checked>(check).is_some());
            assert_eq!(world.get::<Text>(status).unwrap().0, "Checkbox changed: true");
            world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyD);
            app.update();
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
            app.update();
            let world = app.world_mut();
            assert_eq!(world.get::<Text>(hint).unwrap().0, "Disabled · D to enable");
            assert!(world.get::<InteractionDisabled>(other).is_none());
            for &control in &controls {
                assert!(world.get::<InteractionDisabled>(control).is_some());
                click(world, control);
            }
            assert_eq!(world.get::<Text>(status).unwrap().0, "Checkbox changed: true");
            assert!(world.get::<Checked>(check).is_some());
            assert_eq!(world.get::<widgets::SliderValue>(track).unwrap().0, 50.);
            let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
            keys.release(KeyCode::KeyD);
            keys.press(KeyCode::KeyD);
            app.update();
            let world = app.world_mut();
            assert!(controls.iter().all(|&e| world.get::<InteractionDisabled>(e).is_none()));
            click(world, button);
            assert_eq!(world.get::<Text>(status).unwrap().0, "Press me  /  Activations: 2");
            click(world, check);
            assert_eq!(world.get::<Text>(status).unwrap().0, "Checkbox changed: false");
        }
    }

    #[test]
    fn standard_radio_selection_changes_real_track_click_behavior() {
        use widgets::TrackClick::{Drag, Snap, Step};
        let mut app = standard_app("standard_widgets");
        let world = app.world_mut();
        let track = world.query_filtered::<Entity, With<Meter>>().single(world).unwrap();
        let label = world.get::<Meter>(track).unwrap().label;
        assert_eq!(world.get::<widgets::Slider>(track).unwrap().track_click, Snap);
        for (mode, expected) in [(Drag, "50%"), (Step, "51%"), (Snap, "75%")] {
            let world = app.world_mut();
            let radio = world.query::<(Entity, &TrackMode)>().iter(world)
                .find(|(_, value)| value.0 == mode).unwrap().0;
            click(world, radio);
            assert_eq!(world.query_filtered::<Entity, (With<TrackMode>, With<Checked>)>()
                .single(world).unwrap(), radio);
            assert_eq!(world.get::<widgets::Slider>(track).unwrap().track_click, mode);
            click(world, track);
            app.update();
            assert_eq!(app.world().get::<Text>(label).unwrap().0, expected);
        }
    }

    #[test]
    fn observer_drag_final_event_does_not_rewrite_visible_labels() {
        let mut app = standard_app("standard_widgets_observers");
        let world = app.world_mut();
        assert!(world.query::<&widgets::RadioGroup>().iter(world).next().is_none());
        let track = world.query_filtered::<Entity, With<Meter>>().single(world).unwrap();
        let label = world.get::<Meter>(track).unwrap().label;
        let status = label_with(world, "Waiting for widget events");
        assert_eq!(world.get::<widgets::Slider>(track).unwrap().track_click, widgets::TrackClick::Drag);
        begin(world, track);
        let distance = Vec2::new(50., 0.);
        drag(world, track, distance);
        app.update();
        let world = app.world_mut();
        assert_eq!(world.get::<Text>(status).unwrap().0, "Slider changed: 75");
        assert_eq!(world.get::<Text>(label).unwrap().0, "75%");
        let changed = |world: &World| [status, label].map(|entity| {
            world.entity(entity).get_ref::<Text>().unwrap().last_changed()
        });
        let before_release = changed(world);
        world.trigger(PointerDragEnd {
            entity: track, pointer: pointer(), button: PointerButton::Primary, distance,
        });
        world.flush();
        app.update();
        assert_eq!(changed(app.world()), before_release);
    }

    #[test]
    fn slider_drags_round_the_value_before_updating_the_thumb_and_label() {
        let mut app = App::new();
        app.add_plugins(widgets::SliderPlugin)
            .init_resource::<UiScale>()
            .init_resource::<PointerCaptureMap>()
            .add_systems(Update, show_slider);
        let root = app.world_mut().spawn_empty().id();
        for vertical in [false, true] {
            let world = app.world_mut();
            let track = slider(&mut world.commands(), root, vertical, 50., widgets::TrackClick::Snap);
            world.flush();
            let mut node = world.get_mut::<ComputedNode>(track).unwrap();
            node.size = Vec2::splat(100.);
            node.inverse_scale_factor = 1.;
            begin(world, track);
            drag(world, track, if vertical { Vec2::NEG_Y } else { Vec2::X } * 2.7);
            app.update();
            let world = app.world();
            let meter = world.get::<Meter>(track).unwrap();
            let thumb = world.get::<Node>(meter.thumb).unwrap();
            assert_eq!(world.get::<widgets::SliderValue>(track).unwrap().0, 53.);
            assert_eq!(world.get::<Text>(meter.label).unwrap().0, "53%");
            assert_eq!(if vertical { thumb.top } else { thumb.left },
                percent(if vertical { 47. } else { 53. }));
        }
    }

    fn bounds(world: &mut World, entity: Entity) {
        let mut node = world.get_mut::<ComputedNode>(entity).unwrap();
        node.size = Vec2::splat(200.);
        node.content_size = Vec2::splat(400.);
        node.inverse_scale_factor = 0.5;
    }

    fn offset(world: &World, entity: Entity) -> Vec2 {
        world.get::<ScrollPosition>(entity).unwrap().0
    }

    #[test]
    fn drag_uses_the_start_offset_and_logical_distance_at_each_scale() {
        let mut world = World::new();
        let root = world.spawn_empty().id();
        scroll(&mut world.commands(), root, false);
        world.flush();
        let list = world.query_filtered::<Entity, With<DragOrigin>>().single(&world).unwrap();
        bounds(&mut world, list);
        for scale in [1., 2.] {
            world.insert_resource(UiScale(scale));
            world.get_mut::<ComputedNode>(list).unwrap().scroll_position.y = 30.;
            begin(&mut world, list);
            drag(&mut world, list, Vec2::ZERO);
            assert_eq!(offset(&world, list).y, 15.);
            drag(&mut world, list, Vec2::NEG_Y * 300.);
            assert_eq!(offset(&world, list).y, 100.);
            drag(&mut world, list, Vec2::NEG_Y * 30.);
            assert_eq!(offset(&world, list).y, 15. + 30. / scale);
        }
    }

    #[test]
    fn wheel_routes_each_axis_to_the_nearest_list_that_can_scroll() {
        let mut world = World::new();
        // PointerTraversal reads both ChildOf and Window, including when
        // the event starts on a descendant in a headless test.
        world.register_component::<Window>();
        world.init_resource::<ButtonInput<KeyCode>>();
        let root = world.spawn_empty().id();
        nested_scroll(&mut world.commands(), root);
        world.flush();
        let panel = world.query::<(Entity, &Node)>().iter(&world)
            .find(|(_, node)| node.overflow == Overflow::scroll()).unwrap().0;
        let list = world.get::<Children>(panel).unwrap()[0];
        let item = world.get::<Children>(list).unwrap()[0];
        bounds(&mut world, panel);
        bounds(&mut world, list);
        let wheel = |world: &mut World, unit, x, y| world.trigger(PointerScroll {
            entity: item,
            pointer: pointer(),
            unit, x, y,
            phase: TouchPhase::Moved,
            hit: HitData::new(item, 0., None, None),
        });
        wheel(&mut world, MouseScrollUnit::Line, -2., -1.);
        assert_eq!(offset(&world, list), Vec2::new(0., 21.));
        assert_eq!(offset(&world, panel), Vec2::new(42., 0.));
        wheel(&mut world, MouseScrollUnit::Pixel, 0., -90.);
        assert_eq!(offset(&world, list).y, 100.);
        wheel(&mut world, MouseScrollUnit::Pixel, 0., -8.);
        assert_eq!(offset(&world, panel).y, 8.);
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ControlRight);
        wheel(&mut world, MouseScrollUnit::Line, 0., 1.);
        assert_eq!(offset(&world, panel), Vec2::new(21., 8.));
        assert_eq!(offset(&world, list).y, 100.);
    }
}

fn tree(c: &mut Commands, p: Entity) {
    let list = c.spawn((ChildOf(p), Node {
        align_items: AlignItems::Start,
        ..stack()
    }, widgets::ListBox)).observe(widgets::listbox_update_selection).id();
    let camera = control(c, list, "Camera");
    c.entity(camera).insert((widgets::ListItem, Selected));
    for (name, items) in [("Scene", ["Ground", "Player"]), ("Lights", ["Key light", "Fill light"])] {
        let toggle = control(c, list, name);
        let branch = c.spawn((ChildOf(list), Node {
            display: Display::None,
            margin: UiRect::left(px(32)),
            align_items: AlignItems::Start,
            ..stack()
        })).id();
        for title in items {
            let item = control(c, branch, title);
            c.entity(item).insert(widgets::ListItem);
        }
        c.entity(toggle)
            .insert((widgets::Checkbox, TabIndex(0)))
            .observe(widgets::checkbox_self_update)
            .observe(move |change: On<widgets::ValueChange<bool>>, mut nodes: Query<&mut Node>| {
                if let Ok(mut node) = nodes.get_mut(branch) {
                    node.display = if change.value { Display::Flex } else { Display::None };
                }
            });
    }
}

fn panes(c: &mut Commands, p: Entity, dock: bool) {
    let container = c.spawn((ChildOf(p), Node {
        width: percent(96),
        max_width: px(760),
        height: percent(75),
        ..default()
    })).id();
    let pane = Node {
        overflow: Overflow::clip(),
        min_width: px(110),
        ..stack()
    };
    let left = c.spawn((ChildOf(container), Node {
        flex_basis: percent(48),
        ..pane.clone()
    }, BackgroundColor(PANEL))).id();
    c.spawn((ChildOf(container), Node {
        width: px(12),
        flex_shrink: 0.,
        ..default()
    }, BackgroundColor(ACTIVE)))
        .observe(move |on: On<PointerDrag>, sizes: Query<&ComputedNode>, mut nodes: Query<&mut Node>| {
            let Ok([outer, inner]) = sizes.get_many([container, left]) else { return };
            let width = outer.size().x * outer.inverse_scale_factor();
            let current = inner.size().x * inner.inverse_scale_factor();
            if let Ok(mut pane) = nodes.get_mut(left) {
                pane.flex_basis = px((current + on.delta.x).clamp(110., (width - 122.).max(110.)));
            }
        });
    let right = c.spawn((ChildOf(container), Node { flex_grow: 1., flex_basis: px(0), ..pane }, BackgroundColor(Color::srgb(0.08, 0.14, 0.22)))).id();
    if dock {
        tabs(c, left, &["Scene", "Assets"], true);
        tabs(c, right, &["Inspector", "Log"], true);
    } else {
        text(c, left, "Left pane");
        text(c, right, "Right pane");
    }
}

#[derive(Component)]
struct Pages {
    body: Entity,
    dock: bool,
}

#[derive(Component)]
struct Page(&'static str);

fn tabs(c: &mut Commands, p: Entity, titles: &[&'static str], dock: bool) {
    let list = row(c, p);
    let body = text(c, p, "");
    c.entity(list)
        .insert((widgets::TabList::default(), Pages { body, dock }))
        .observe(widgets::tablist_self_update);
    if dock {
        c.entity(p).observe(move |on: On<PointerDragDrop>,
                                  pages: Query<&ChildOf, With<Page>>,
                                  strips: Query<&Pages>,
                                  children: Query<&Children>,
                                  mut selected: Query<&mut widgets::SelectedTab>,
                                  mut commands: Commands| {
            let Ok(parent) = pages.get(on.dropped) else { return };
            let from = parent.parent();
            if from == list || !strips.get(from).is_ok_and(|s| s.dock) {
                return;
            }
            if let Ok([mut source, mut dest]) = selected.get_many_mut([from, list]) {
                if source.0 == Some(on.dropped) {
                    source.0 = children.get(from).ok().and_then(|items| items.iter().find(|&child| child != on.dropped));
                }
                dest.0 = Some(on.dropped);
                commands.entity(on.dropped).insert(ChildOf(list));
            }
        });
    }
    for (i, &title) in titles.iter().enumerate() {
        let tab = control(c, list, title);
        c.entity(tab).insert((widgets::Tab, Page(title)));
        if i == 0 {
            c.entity(list).insert(widgets::SelectedTab(Some(tab)));
            if !dock {
                c.entity(tab).insert(AutoFocus);
            }
        }
    }
}

fn show_tab(
    lists: Query<(&Pages, &widgets::SelectedTab), Changed<widgets::SelectedTab>>,
    tabs: Query<&Page>,
    mut labels: Query<&mut Text>,
) {
    for (pages, selected) in &lists {
        let body = match selected.0.and_then(|e| tabs.get(e).ok()).map(|page| page.0) {
            Some("Scene") => "Camera   /   Cube   /   Light",
            Some("Inspector") => "Transform   /   0, 0, 0",
            Some("Assets") => "Meshes   /   Materials",
            Some("Log") => "Scene loaded",
            Some("Home") => "Welcome to the workspace",
            Some("Edit") => "Cut   /   Copy   /   Paste",
            Some("View") => "Perspective   /   Orthographic",
            _ => "Drop a tab here",
        };
        if let Ok(mut text) = labels.get_mut(pages.body) {
            text.0 = body.into();
        }
    }
}

fn tab_order(c: &mut Commands, p: Entity) {
    let status = text(c, p, "Tab / Shift+Tab    |    Space to activate");
    let group = row(c, p);
    for (i, title) in ["First", "Disabled", "Second", "Third"].into_iter().enumerate() {
        let e = counter(c, group, status, title);
        if i == 0 {
            c.entity(e).insert(AutoFocus);
        } else if i == 1 {
            c.entity(e).insert((InteractionDisabled, TabIndex(-1)));
        }
    }
}

#[derive(Component)]
struct GridButton;

#[derive(Component)]
struct Route(CompassOctant, Entity);

fn grid(c: &mut Commands, p: Entity, wrap: bool) {
    let status = text(c, p, if wrap { "Left / Right wrap across each row" } else { "Arrow keys to navigate" });
    for names in [["A", "B", "C"], ["D", "E", "F"], ["G", "H", "I"]] {
        let line = row(c, p);
        let [left, _, right] = names.map(|name| {
            let e = counter(c, line, status, name);
            c.entity(e).insert((GridButton, AutoDirectionalNavigation::default()));
            if name == "A" {
                c.entity(e).insert(AutoFocus);
            }
            e
        });
        if wrap {
            c.entity(left).insert(Route(CompassOctant::West, right));
            c.entity(right).insert(Route(CompassOctant::East, left));
        }
    }
}

fn update_routes(
    mut map: ResMut<DirectionalNavigationMap>,
    added: Query<(Entity, &Route), Added<Route>>,
    mut removed: RemovedComponents<Route>,
) {
    for e in removed.read() {
        map.remove(e);
    }
    for (e, route) in &added {
        map.add_edge(e, route.1, route.0);
    }
}

fn navigate(
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    buttons: Query<(), With<GridButton>>,
    mut nav: AutoDirectionalNavigator,
    mut commands: Commands,
) {
    if blocked.is_some_and(|b| b.0) || !nav.input_focus().is_some_and(|e| buttons.contains(e)) {
        return;
    }
    let pressed = |button| pads.iter().any(|pad| pad.just_pressed(button));
    for (key, button, direction) in [
        (KeyCode::ArrowLeft, GamepadButton::DPadLeft, CompassOctant::West),
        (KeyCode::ArrowRight, GamepadButton::DPadRight, CompassOctant::East),
        (KeyCode::ArrowUp, GamepadButton::DPadUp, CompassOctant::North),
        (KeyCode::ArrowDown, GamepadButton::DPadDown, CompassOctant::South),
    ] {
        if keys.just_pressed(key) || pressed(button) {
            let _ = nav.navigate(direction);
            break;
        }
    }
    if pressed(GamepadButton::South) {
        if let Some(entity) = nav.input_focus().filter(|e| buttons.contains(*e)) {
            commands.trigger(widgets::Activate { entity });
        }
    }
}

#[test]
fn gamepad_follows_override_and_activates_focused_button() {
    use bevy::input_focus::{directional_navigation::AutoNavigationConfig, FocusCause};
    let mut app = App::new();
    app.init_resource::<InputFocus>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<AutoNavigationConfig>()
        .init_resource::<DirectionalNavigationMap>()
        .add_systems(Update, (update_routes, navigate).chain());
    let right = app.world_mut().spawn((GridButton, Clicks::default()))
        .observe(|event: On<widgets::Activate>, mut clicks: Query<&mut Clicks>| {
            clicks.get_mut(event.entity).unwrap().0 += 1;
        }).id();
    let left = app.world_mut().spawn((GridButton, Route(CompassOctant::West, right))).id();
    app.world_mut().resource_mut::<InputFocus>().set(left, FocusCause::Navigated);
    let mut pad = Gamepad::default();
    pad.digital_mut().press(GamepadButton::DPadLeft);
    pad.digital_mut().press(GamepadButton::South);
    app.world_mut().spawn(pad);
    app.insert_resource(crate::bevy_controls::ControlsBlocked(true));
    app.update();
    assert_eq!(app.world().resource::<InputFocus>().get(), Some(left));
    app.world_mut().resource_mut::<crate::bevy_controls::ControlsBlocked>().0 = false;
    app.update();
    assert_eq!(app.world().resource::<InputFocus>().get(), Some(right));
    assert_eq!(app.world().get::<Clicks>(right).unwrap().0, 1);
}
