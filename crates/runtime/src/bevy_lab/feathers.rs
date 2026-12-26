//! Feathers controls and their state belong to the current lab tree.
use bevy::{
    feathers::{
        FeathersCorePlugin,
        containers::{pane, pane_body, pane_header},
        controls::{
            ButtonVariant, FeathersButton, FeathersCheckbox, FeathersNumberInput, FeathersSlider,
            FeathersRadio, FeathersToggleSwitch, NumberInputPrecision, NumberInputStep, NumberInputValue,
        },
        dark_theme::create_dark_theme,
        display::{caption, label},
        theme::{ThemeBackgroundColor, UiTheme},
        tokens,
    },
    input_focus::tab_navigation::TabGroup,
    picking::cursor::{DefaultCursor, OverrideCursor},
    prelude::*,
    text::FontSource,
    ui::{Checked, InteractionDisabled},
    ui_widgets::{Activate, RadioGroup, SliderValue, ValueChange, checkbox_self_update, radio_self_update, slider_self_update},
};

pub(super) fn plugin(app: &mut App) {
    // widgets::plugin already installs tab navigation.
    app.add_systems(Update, cycle_testbed);
    if !app.is_plugin_added::<FeathersCorePlugin>() {
        if !app.world().contains_resource::<UiTheme>() {
            app.insert_resource(UiTheme(create_dark_theme()));
        }
        // Core installs a desktop-wide pointer style. Preserve the host's choice.
        let cursor = app.world().get_resource::<DefaultCursor>().cloned();
        app.add_plugins(FeathersCorePlugin);
        if let Some(cursor) = cursor {
            app.insert_resource(cursor)
                .init_resource::<OverrideCursor>();
        }
    }
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let setup: fn(&mut Commands, Entity) = match id {
        "feathers_gallery" => gallery,
        "feathers_system_fonts" => system_fonts,
        "feathers_fallback_fonts" => fallback_fonts,
        "feathers_counter" => counter,
        "feathers_dock" => dock,
        "feathers_number_input" => numbers,
        "testbed_feathers" => testbed,
        _ => return false,
    };
    let panel = commands
        .spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                top: percent(22),
                bottom: percent(3),
                left: percent(7),
                right: percent(7),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: px(12),
                ..default()
            },
            TabGroup::new(0),
            ThemeBackgroundColor(tokens::WINDOW_BG),
        ))
        .id();
    setup(commands, panel);
    true
}

#[derive(Component)]
struct Count(i32);

fn row(commands: &mut Commands, panel: Entity) -> Entity {
    commands
        .spawn((
            ChildOf(panel),
            Node {
                column_gap: px(14),
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .id()
}

fn counter(commands: &mut Commands, panel: Entity) {
    let row = row(commands, panel);
    let output = commands.spawn_scene(label("0")).insert(Count(0)).id();
    for (title, delta) in [("-1", -1), ("+1", 1)] {
        commands
            .spawn_scene(bsn! {
                @FeathersButton {
                    @variant: ButtonVariant::selected(delta > 0),
                    @caption: bsn! { @caption(title) },
                }
            })
            .insert(ChildOf(row))
            .observe(
                move |_: On<Activate>, mut labels: Query<(&mut Count, &mut Text)>| {
                    if let Ok((mut count, mut text)) = labels.get_mut(output) {
                        count.0 += delta;
                        text.0 = count.0.to_string();
                    }
                },
            );
        if delta < 0 {
            commands.entity(output).insert(ChildOf(row));
        }
    }
}

fn numbers(commands: &mut Commands, panel: Entity) {
    for (title, precision, step) in [("Whole units", 0, 1.0), ("Hundredths", 2, 0.01)] {
        commands.spawn_scene(label(title)).insert(ChildOf(panel));
        let controls = row(commands, panel);
        let input = commands
            .spawn_scene(bsn! {
                @FeathersNumberInput
                NumberInputValue::F32(6.0)
                NumberInputPrecision(precision)
                NumberInputStep(step)
                Node { width: px(160) }
            })
            .insert(ChildOf(controls))
            .observe(|change: On<ValueChange<f32>>, mut commands: Commands| {
                commands
                    .entity(change.event_target())
                    .insert(NumberInputValue::F32(change.value));
            })
            .id();
        for (title, direction) in [("-", -1.0), ("+", 1.0)] {
            commands
                .spawn_scene(bsn! {
                    @FeathersButton { @caption: bsn! { @caption(title) } }
                })
                .insert(ChildOf(controls))
                .observe(
                    move |_: On<Activate>,
                          inputs: Query<(&NumberInputValue, &NumberInputStep)>,
                          mut commands: Commands| {
                        if let Ok((&NumberInputValue::F32(value), step)) = inputs.get(input) {
                            commands.trigger(ValueChange {
                                source: input,
                                value: (f64::from(value) + direction * step.0) as f32,
                                is_final: true,
                            });
                        }
                    },
                );
        }
    }
}

#[test]
fn cycling_testbed_replaces_controls_and_respects_blocked_input() {
    use crate::bevy_controls::ControlsBlocked;
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), bevy::scene::ScenePlugin))
        .init_resource::<bevy::input_focus::InputFocus>()
        .init_resource::<bevy::feathers::controls::UnitsRegistry>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_asset::<Font>()
        .init_asset::<Image>()
        .insert_resource(ControlsBlocked(true))
        .add_systems(Update, cycle_testbed);
    app.insert_resource(UiTheme(create_dark_theme()));
    let panel = app.world_mut().spawn(Node::default()).id();
    testbed(&mut app.world_mut().commands(), panel);
    app.world_mut().flush();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Space);
    app.update();
    assert_eq!(app.world().get::<TestPage>(panel).unwrap().0, 0);
    app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
    for page in [1, 2, 3, 4, 0] {
        let old = app.world().get::<Children>(panel).unwrap()[1];
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(KeyCode::Space);
        app.update();
        assert!(app.world().get_entity(old).is_err());
        assert_eq!(app.world().get::<TestPage>(panel).unwrap().0, page);
        let row = app.world().get::<Children>(panel).unwrap()[1];
        assert_eq!(app.world().get::<Children>(row).unwrap().len(), 3);
    }
}

#[test]
fn number_buttons_step_from_the_edited_value() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), bevy::scene::ScenePlugin))
        .init_resource::<bevy::input_focus::InputFocus>()
        .init_resource::<bevy::feathers::theme::UiTheme>()
        .init_resource::<bevy::feathers::controls::UnitsRegistry>()
        .init_asset::<Font>()
        .init_asset::<Image>();
    let world = app.world_mut();
    world.init_resource::<bevy::feathers::controls::UnitsRegistry>();
    world.insert_resource(UiTheme(create_dark_theme()));
    let panel = world.spawn_empty().id();
    numbers(&mut world.commands(), panel);
    world.flush();

    for (row_index, next) in [(1, 13.0), (3, 12.01)] {
        let row = world.get::<Children>(panel).unwrap()[row_index];
        let children = world.get::<Children>(row).unwrap();
        let (input, minus, plus) = (children[0], children[1], children[2]);
        world.trigger(ValueChange {
            source: input,
            value: 12.0_f32,
            is_final: true,
        });
        world.flush();
        for (entity, expected) in [(plus, next), (minus, 12.0)] {
            world.trigger(Activate { entity });
            world.flush();
            assert_eq!(
                world.get::<NumberInputValue>(input),
                Some(&NumberInputValue::F32(expected))
            );
        }
    }
}

fn gallery(commands: &mut Commands, panel: Entity) {
    counter(commands, panel);
    let controls = row(commands, panel);
    commands
        .spawn_scene(bsn! {
            @FeathersCheckbox { @caption: bsn! { @caption("Snap") } }
        })
        .insert((ChildOf(controls), Checked))
        .observe(checkbox_self_update);
    commands
        .spawn_scene(label("Grid"))
        .insert(ChildOf(controls));
    commands
        .spawn_scene(bsn! { @FeathersToggleSwitch })
        .insert(ChildOf(controls))
        .observe(checkbox_self_update);
    let gain = row(commands, panel);
    commands.spawn_scene(label("Gain")).insert(ChildOf(gain));
    commands
        .spawn_scene(bsn! {
            @FeathersSlider
            SliderValue(0.6)
            Node { width: px(180) }
        })
        .insert(ChildOf(gain))
        .observe(slider_self_update);
}

#[derive(Component)]
struct TestPage(usize);

fn testbed(commands: &mut Commands, panel: Entity) {
    commands.entity(panel).insert(TestPage(0));
    draw_page(commands, panel, 0);
}

fn cycle_testbed(
    mut commands: Commands,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    mut focus: Option<ResMut<bevy::input_focus::InputFocus>>,
    parents: Query<&ChildOf>,
    mut pages: Query<(Entity, &mut TestPage)>,
) {
    if blocked.is_some_and(|b| b.0) || !keys.is_some_and(|k| k.just_pressed(KeyCode::Space)) {
        return;
    }
    for (panel, mut page) in &mut pages {
        if let Some(focus) = focus.as_deref_mut() {
            if focus.get().is_some_and(|id| parents.iter_ancestors(id).any(|e| e == panel)) {
                focus.clear();
            }
        }
        commands.entity(panel).despawn_related::<Children>();
        page.0 = (page.0 + 1) % 5;
        draw_page(&mut commands, panel, page.0);
    }
}

fn draw_page(commands: &mut Commands, panel: Entity, page: usize) {
    let title = ["Buttons", "Checkboxes", "Radio buttons", "Toggle switches", "Sliders"][page];
    commands.spawn_scene(label(title)).insert(ChildOf(panel));
    if page != 0 {
        let controls = row(commands, panel);
        if page == 2 {
            commands.entity(controls).insert(RadioGroup).observe(radio_self_update);
        }
        for (index, name) in ["First", "Second", "Disabled"].into_iter().enumerate() {
            let id = match page {
                1 => commands.spawn_scene(bsn! {
                    @FeathersCheckbox { @caption: bsn! { @caption(name) } }
                }).observe(checkbox_self_update).id(),
                2 => commands.spawn_scene(bsn! {
                    @FeathersRadio { @caption: bsn! { @caption(name) } }
                }).id(),
                3 => commands.spawn_scene(bsn! { @FeathersToggleSwitch })
                    .observe(checkbox_self_update).id(),
                _ => commands.spawn_scene(bsn! {
                    @FeathersSlider
                    SliderValue(0.25)
                    Node { width: px(80) }
                }).observe(slider_self_update).id(),
            };
            commands.entity(id).insert(ChildOf(controls));
            if index == 1 && page != 4 {
                commands.entity(id).insert(Checked);
            }
            if index == 2 {
                commands.entity(id).insert(InteractionDisabled);
            }
        }
        return;
    }
    let buttons = row(commands, panel);
    let checks = row(commands, panel);
    for (title, selected) in [("Normal", false), ("Primary", true), ("Disabled", false)] {
        let button = commands
            .spawn_scene(bsn! {
                @FeathersButton {
                    @variant: ButtonVariant::selected(selected),
                    @caption: bsn! { @caption(title) },
                }
            })
            .insert(ChildOf(buttons))
            .id();
        let mut check = commands.spawn_scene(bsn! {
            @FeathersCheckbox { @caption: bsn! { @caption("Check") } }
        });
        check.insert(ChildOf(checks)).observe(checkbox_self_update);
        if selected {
            check.insert(Checked);
        }
        if title == "Disabled" {
            check.insert(InteractionDisabled);
            commands.entity(button).insert(InteractionDisabled);
        } else {
            let target = check.id();
            commands.entity(button).observe(
                move |_: On<Activate>, checks: Query<(), With<Checked>>, mut commands: Commands| {
                    if checks.contains(target) {
                        commands.entity(target).remove::<Checked>();
                    } else {
                        commands.entity(target).insert(Checked);
                    }
                },
            );
        }
    }
}

fn sample(commands: &mut Commands, panel: Entity, text: &'static str, font: FontSource) {
    commands.spawn_scene(label(text)).insert((
        ChildOf(panel),
        TextFont {
            font,
            font_size: 20.0.into(),
            ..default()
        },
    ));
}

fn system_fonts(commands: &mut Commands, panel: Entity) {
    for (text, font) in [
        ("System UI    Aa Bb Cc 01234", FontSource::system_ui()),
        ("Serif    Aa Bb Cc 01234", FontSource::serif()),
        ("Monospace    Aa Bb Cc 01234", FontSource::monospace()),
    ] {
        sample(
            commands,
            panel,
            text,
            FontSource::List(vec![font, FontSource::default()]),
        );
    }
}

fn fallback_fonts(commands: &mut Commands, panel: Entity) {
    const TEXT: &str = "Latin    Καλημέρα    Привет    こんにちは";
    for text in [
        "Fira Sans / bundled",
        TEXT,
        "Default + Noto Sans + system UI",
    ] {
        commands.spawn_scene(label(text)).insert(ChildOf(panel));
    }
    sample(
        commands,
        panel,
        TEXT,
        FontSource::List(vec![
            FontSource::default(),
            FontSource::family("Noto Sans"),
            FontSource::family("Noto Sans CJK JP"),
            FontSource::system_ui(),
        ]),
    );
}

#[derive(Component)]
struct DockTab(&'static str);

#[derive(Component)]
struct DockBody(Entity);

fn select_tab(
    on: On<Activate>,
    tabs: Query<(&DockTab, &ChildOf)>,
    strips: Query<&DockBody>,
    mut labels: Query<&mut Text>,
) {
    let Ok((tab, parent)) = tabs.get(on.entity) else {
        return;
    };
    let Ok(body) = strips.get(parent.parent()) else {
        return;
    };
    if let Ok(mut label) = labels.get_mut(body.0) {
        label.0 = tab.0.to_owned();
    }
}

fn dock(commands: &mut Commands, panel: Entity) {
    let workspace = row(commands, panel);
    for (first, second) in [("Scene", "Assets"), ("Inspector", "Log")] {
        let frame = commands
            .spawn_scene(bsn! { @pane() Node { width: px(235), height: px(150) } })
            .insert(ChildOf(workspace))
            .id();
        let strip = commands
            .spawn_scene(bsn! { @pane_header() Node { flex_wrap: FlexWrap::Wrap } })
            .insert(ChildOf(frame))
            .id();
        let body = commands
            .spawn_scene(pane_body())
            .insert(ChildOf(frame))
            .id();
        let text = commands
            .spawn_scene(label(first))
            .insert(ChildOf(body))
            .id();
        commands
            .entity(strip)
            .insert(DockBody(text))
            .observe(drop_tab);
        for title in [first, second] {
            commands
                .spawn_scene(bsn! { @FeathersButton { @caption: bsn! { @caption(title) } } })
                .insert((ChildOf(strip), DockTab(title)))
                .observe(select_tab);
        }
    }
}

fn drop_tab(
    on: On<PointerDragDrop>,
    tabs: Query<(&DockTab, &ChildOf)>,
    strips: Query<&DockBody>,
    mut labels: Query<&mut Text>,
    mut commands: Commands,
) {
    let Ok((tab, from)) = tabs.get(on.dropped) else {
        return;
    };
    let Ok([previous, next]) = strips.get_many([from.parent(), on.entity]) else {
        return;
    };
    let Ok([mut old, mut new]) = labels.get_many_mut([previous.0, next.0]) else {
        return;
    };
    if old.0 == tab.0 {
        old.0 = tabs
            .iter()
            .find(|(item, parent)| parent.parent() == from.parent() && item.0 != tab.0)
            .map_or("Drop a tab here", |(item, _)| item.0)
            .to_owned();
    }
    new.0 = tab.0.to_owned();
    commands.entity(on.dropped).insert(ChildOf(on.entity));
}
