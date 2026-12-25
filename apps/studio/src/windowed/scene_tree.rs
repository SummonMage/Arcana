//! The left dock lists the authored entities under the scene root. Selection
//! uses the same entity ID as the viewport and Inspector.

use super::{
    chat, dock_display, panel, settings, Action, DockLayout, Editor, Interaction, StudioSession,
};
use arcana_project::EntityId;
use bevy::{
    input::mouse::{MouseScrollUnit, MouseWheel},
    prelude::*,
    ui::{RelativeCursorPosition, ScrollPosition},
};

pub(super) const WIDTH: f32 = 228.0;

#[derive(Component)]
pub(super) struct Dock;
#[derive(Component)]
pub(super) struct Launcher;
#[derive(Component)]
pub(super) struct SceneName;
#[derive(Component)]
pub(super) struct List;
#[derive(Component)]
pub(super) struct Scroll;
#[derive(Component)]
pub(super) struct Row(EntityId);

pub(super) fn build(parent: &mut ChildSpawnerCommands, style: &chat::Style) {
    let (mut node, background) = panel(WIDTH, style);
    node.display = Display::None;
    node.align_self = AlignSelf::Stretch;
    node.border = UiRect::right(Val::Px(1.0));
    node.padding = UiRect::all(Val::Px(14.0));
    parent
        .spawn((Dock, node, background, BorderColor::all(style.raised())))
        .insert(super::DockSide::Tree)
        .with_children(|dock| {
            dock.spawn(Node {
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::bottom(Val::Px(10.0)),
                border: UiRect::bottom(Val::Px(1.0)),
                ..default()
            })
            .insert(BorderColor::all(style.raised()))
            .with_children(|header| {
                header.spawn(style.heading("Scene Tree", 20.0));
                style.button(
                    header,
                    "Hide",
                    Action::ToggleSceneTree,
                    chat::ButtonStyle::Secondary,
                );
            });
            dock.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                ..default()
            })
            .with_children(|scene| {
                scene.spawn(style.quiet("ACTIVE SCENE", 10.0));
                scene.spawn((SceneName, style.heading("", 15.0)));
            });
            dock.spawn((
                Scroll,
                Node {
                    flex_grow: 1.0,
                    min_height: Val::ZERO,
                    flex_direction: FlexDirection::Column,
                    overflow: Overflow::scroll_y(),
                    ..default()
                },
                ScrollPosition::default(),
                RelativeCursorPosition::default(),
            ))
            .with_children(|scroll| {
                scroll.spawn((
                    List,
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(4.0),
                        flex_shrink: 0.0,
                        ..default()
                    },
                ));
            });
        });
}

pub(super) fn build_launcher(parent: &mut ChildSpawnerCommands, style: &chat::Style) {
    parent
        .spawn((
            Launcher,
            super::viewport::PointerOverlay,
            RelativeCursorPosition::default(),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(12.0),
                left: Val::Px(12.0),
                ..default()
            },
        ))
        .with_children(|launcher| {
            style.button(
                launcher,
                "Scene Tree",
                Action::ToggleSceneTree,
                chat::ButtonStyle::Secondary,
            );
        });
}

pub(super) fn select(
    buttons: Query<(&Interaction, &Row), Changed<Interaction>>,
    mut editor: ResMut<Editor>,
    layout: Res<DockLayout>,
    settings: Res<settings::SettingsView>,
) {
    if layout.scene_tree_open && !settings.is_open() {
        for (interaction, row) in &buttons {
            if *interaction == Interaction::Pressed {
                editor.selected = Some(row.0.clone());
                editor.chat_mut().chat_focus = false;
            }
        }
    }
}

type Snapshot = (String, Vec<(EntityId, String)>);

pub(super) fn sync(
    mut commands: Commands,
    layout: Res<DockLayout>,
    session: Res<StudioSession>,
    editor: Res<Editor>,
    style: Res<chat::Style>,
    mut dock: Single<&mut Node, With<Dock>>,
    mut launcher: Single<&mut Visibility, With<Launcher>>,
    mut scene_name: Single<&mut Text, With<SceneName>>,
    list: Single<(Entity, Option<&Children>), With<List>>,
    mut rows: Query<(&Row, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut rendered: Local<Option<Snapshot>>,
) {
    let display = dock_display(layout.scene_tree_open);
    let toggled = dock.display != display;
    if toggled {
        dock.display = display;
        **launcher = chat::visibility(!layout.scene_tree_open);
    }
    if !layout.scene_tree_open {
        return;
    }

    if toggled || session.is_changed() || rendered.is_none() {
        let snapshot = session.scene().map_or_else(
            || ("No scene".into(), Vec::new()),
            |scene| {
                (
                    scene.name.clone(),
                    scene
                        .entities
                        .iter()
                        .map(|entity| (entity.id.clone(), entity.id.0.clone()))
                        .collect::<Vec<_>>(),
                )
            },
        );
        if rendered.as_ref() != Some(&snapshot) {
            let (entity, children) = *list;
            if let Some(children) = children {
                for child in children.iter() {
                    commands.entity(child).despawn();
                }
            }
            scene_name.0.clone_from(&snapshot.0);
            commands.entity(entity).with_children(|list| {
                if snapshot.1.is_empty() {
                    list.spawn(style.quiet("No objects in this scene", 12.0));
                }
                for (id, label) in &snapshot.1 {
                    list.spawn((
                        Interaction::None,
                        bevy::ui::FocusPolicy::Block,
                        Row(id.clone()),
                        Node {
                            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                            min_height: Val::Px(28.0),
                            align_items: AlignItems::Center,
                            border: UiRect::left(Val::Px(2.0)),
                            border_radius: BorderRadius::px(4.0, 4.0, 4.0, 4.0),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::NONE),
                        BorderColor::default(),
                    ))
                    .with_children(|row| {
                        row.spawn(style.body(label, 13.0));
                    });
                }
            });
            *rendered = Some(snapshot);
        }
    }

    for (row, interaction, mut background, mut border) in &mut rows {
        let selected = editor.selected.as_ref() == Some(&row.0);
        let color = if selected {
            style.button_color(chat::ButtonStyle::Secondary, Interaction::Pressed)
        } else if *interaction != Interaction::None {
            style.raised()
        } else {
            Color::NONE
        };
        if background.0 != color {
            background.0 = color;
        }
        let rail = if selected {
            style.button_color(chat::ButtonStyle::Accent, Interaction::None)
        } else {
            Color::NONE
        };
        if border.left != rail {
            border.left = rail;
        }
    }
}

pub(super) fn scroll(
    mut wheel: MessageReader<MouseWheel>,
    mut scroll: Single<(&mut ScrollPosition, &ComputedNode, &RelativeCursorPosition), With<Scroll>>,
    list: Single<&ComputedNode, With<List>>,
    layout: Res<DockLayout>,
    settings: Res<settings::SettingsView>,
) {
    let (position, viewport, pointer) = &mut *scroll;
    let hovered = layout.scene_tree_open && !settings.is_open() && pointer.cursor_over();
    let max = ((list.size().y - viewport.size().y) * viewport.inverse_scale_factor()).max(0.0);
    let delta = wheel
        .read()
        .filter(|_| hovered)
        .map(|event| match event.unit {
            MouseScrollUnit::Line => event.y * 32.0,
            MouseScrollUnit::Pixel => event.y,
        })
        .sum::<f32>();
    let offset = (position.y - delta).clamp(0.0, max);
    if layout.scene_tree_open && position.y != offset {
        position.y = offset;
    }
}
