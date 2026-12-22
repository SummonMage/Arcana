//! The window is a view of the session, not a second editable scene.

mod author;
mod chat;
mod composer;
mod game_capture;
mod live;
mod material_tools;
mod preferences;
mod project_lifecycle;
mod scene_tools;
mod scene_tree;
pub(super) use project_lifecycle::untitled;
mod settings;
mod viewport;

use std::process::{ExitCode, Termination};

use arcana_mage_bridge::{Change, ChangeProposal};
use arcana_project::{
    Component as SceneComponent, Entity as SceneEntity, EntityId, SkyEnvironment,
};
use arcana_runtime::sky::{self, ActiveSky};
use arcana_runtime::{fog, materials, sun_shafts};
use arcana_studio::edit_history::EditSource;
use arcana_studio::input::camera::SceneCameraPlugin;
use arcana_studio::plugin::StudioPlugin;
use arcana_studio::session::StudioSession;
use arcana_studio::spawn_targeting::SpawnTargeting;
use bevy::prelude::*;
use bevy::ui::{DeprecatedInteraction as Interaction, FocusPolicy, RelativeCursorPosition};
use bevy::window::{CursorIcon, PrimaryWindow, SystemCursorIcon};
use bevy::{ecs::system::NonSendMarker, input::keyboard::KeyboardInput};
use serde_json::json;

const TITLE_HEIGHT: f32 = 42.0;
const DIVIDER_WIDTH: f32 = 6.0;

#[derive(Resource)]
struct DockLayout {
    scene_tree_open: bool,
    inspector: f32,
    inspector_open: bool,
    drag: Option<(f32, f32)>,
}

impl Default for DockLayout {
    fn default() -> Self {
        Self {
            scene_tree_open: false,
            inspector: 260.0,
            inspector_open: false,
            drag: None,
        }
    }
}

impl DockLayout {
    fn limits(&self, window_width: f32) -> (f32, f32) {
        let max = (window_width - self.left_width() - DIVIDER_WIDTH - 220.0).max(0.0);
        (180.0_f32.min(max), max)
    }

    fn inspector_width(&self, window_width: f32) -> f32 {
        let (min, max) = self.limits(window_width);
        self.inspector.clamp(min, max)
    }

    fn right_width(&self, window_width: f32) -> f32 {
        if self.inspector_open {
            self.inspector_width(window_width) + DIVIDER_WIDTH
        } else {
            0.0
        }
    }

    fn left_width(&self) -> f32 {
        if self.scene_tree_open {
            scene_tree::WIDTH
        } else {
            0.0
        }
    }
}

#[derive(Component)]
struct Inspector;

#[derive(Component)]
struct InspectorDivider;

#[derive(Component)]
struct InspectorRestore;

#[derive(Resource, Default)]
struct Editor {
    selected: Option<EntityId>,
    command: composer::Composer,
    chat_open: bool,
    chat_focus: bool,
    status: String,
    pending: Option<Pending>,
    pending_chat: Option<u64>,
    author_job: Option<author::Job>,
    author_revision: u64,
    author_conversation: u64,
    chat_history: chat::History,
    chat_epoch: u64,
    camera_request: Option<CameraRequest>,
    saved_content: Option<arcana_project::Scene>,
    saved_race: Option<arcana_project::Race>,
    asset_page: usize,
}

impl Editor {
    fn has_visible_proposal(&self) -> bool {
        self.pending.is_some()
            && self
                .pending_chat
                .is_none_or(|id| id == self.chat_history.active_id())
    }
}

struct Pending {
    proposal: ChangeProposal,
    race: scene_tools::RaceUpdate,
    candidate: arcana_project::Scene,
    source: EditSource,
    review: String,
}

enum CameraRequest {
    Frame,
    Follow,
    Release,
    Spawn(Vec<EntityId>),
}

#[derive(Component, Clone, Copy)]
enum Action {
    ChatTab(chat::TabAction),
    Settings,
    MoveWindow,
    Minimize,
    Maximize,
    Close,
    Author,
    Previous,
    Next,
    Nudge(usize, f32),
    Frame,
    Follow,
    Release,
    Undo,
    Redo,
    File(project_lifecycle::Command),
    Compose,
    OpenChat,
    ToggleInspector,
    ToggleSceneTree,
    Apply,
    Reject,
    AssetPrevious,
    AssetNext,
    AssetRefresh,
}

#[derive(Component)]
enum Readout {
    Scene,
    Inspector,
    Input,
    Proposal,
    Assets,
}

pub(super) fn run(session: StudioSession) -> ExitCode {
    let preferences = preferences::InteractionPreferences::load();
    let editor = Editor {
        saved_content: session.scene().cloned(),
        saved_race: session.race().cloned(),
        chat_open: preferences.chat_starts_open,
        status: "Ready".into(),
        ..default()
    };
    let layout = DockLayout {
        inspector_open: preferences.inspector_starts_open,
        ..default()
    };
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            close_when_requested: false,
            exit_condition: bevy::window::ExitCondition::OnPrimaryClosed,
            primary_window: Some(Window {
                title: "Arcana Studio".into(),
                decorations: false,
                resolution: (1240, 780).into(),
                resize_constraints: WindowResizeConstraints {
                    min_width: 850.,
                    min_height: 700.,
                    ..default()
                },
                ..default()
            }),
            ..default()
        }))
        .add_plugins((
            StudioPlugin,
            SceneCameraPlugin,
            sky::SkyRenderPlugin,
            materials::SceneMaterialPlugin,
            sun_shafts::SunShaftsRenderPlugin,
            fog::FogPlugin,
        ))
        .add_plugins(settings::SettingsPlugin)
        .insert_resource(session)
        .insert_resource(editor)
        .insert_resource(preferences)
        .insert_resource(layout)
        .init_resource::<project_lifecycle::FileMenu>()
        .add_message::<project_lifecycle::Command>()
        .init_resource::<live::LiveWalk>()
        .init_resource::<SpawnTargeting>()
        .init_resource::<ActiveSky>()
        .add_message::<game_capture::Request>()
        .add_systems(
            PostUpdate,
            (prepare_sky, prepare_materials, sky::sync, materials::sync).chain(),
        )
        .add_systems(
            PostUpdate,
            live::drive.before(bevy::transform::TransformSystems::Propagate),
        )
        .add_systems(
            Startup,
            (chat::load_style, build_ui, viewport::setup).chain(),
        )
        .add_systems(
            PreUpdate,
            viewport::route_focus
                .after(bevy::input::InputSystems)
                .after(bevy::ui::UiSystems::Focus),
        )
        .add_systems(
            Update,
            (
                panel_actions(),
                (project_lifecycle::update, project_lifecycle::render).chain(),
                keyboard,
                chat::sync_visibility,
                dropped_proposals,
                (author::poll, game_capture::update).chain(),
                sync_inspector_visibility,
                (scene_tree::select, scene_tree::sync, scene_tree::scroll).chain(),
                resize_inspector,
                chat::resize_panel,
                viewport::resize,
                viewport::pick,
                viewport::sync_scene,
                viewport::camera_requests,
                update_readouts,
                composer::paint,
                chat::animate_activity,
                chat::refresh_tabs,
                chat::refresh,
                chat::scroll,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (viewport::grid, viewport::preview_edits, resize_window),
        )
        .add_systems(
            PostUpdate,
            viewport::show_spawn_markers
                .after(live::drive)
                .before(bevy::transform::TransformSystems::Propagate)
                .before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
        )
        .run()
        .report()
}

fn prepare_sky(session: Res<StudioSession>, mut active: ResMut<ActiveSky>) {
    if session.is_changed() {
        let environment = session.scene().and_then(SkyEnvironment::from_scene);
        active.set_if_neq(ActiveSky(environment));
    }
}

fn prepare_materials(
    session: Res<StudioSession>,
    mut materials: ResMut<materials::ActiveSceneMaterials>,
    mut shafts: ResMut<sun_shafts::ActiveSunShafts>,
    mut active_fog: ResMut<fog::ActiveFog>,
) {
    if session.is_changed() {
        materials.set_if_neq(
            session
                .scene()
                .map(|scene| {
                    let active = materials::ActiveSceneMaterials::from_scene(scene);
                    match session.scene_path() {
                        Some(path) => active.with_scope(path.to_string_lossy().into_owned()),
                        None => active,
                    }
                })
                .unwrap_or_default(),
        );
        active_fog.set_if_neq(fog::ActiveFog(
            session.scene().and_then(arcana_project::Fog::from_scene),
        ));
        shafts.set_if_neq(sun_shafts::ActiveSunShafts(
            session
                .scene()
                .and_then(arcana_project::SunShafts::from_scene),
        ));
    }
}

#[derive(Component)]
struct StudioRoot;

#[derive(Component)]
struct EditorBody;

fn build_ui(
    mut commands: Commands,
    style: Res<chat::Style>,
    editor: Res<Editor>,
    layout: Res<DockLayout>,
) {
    use chat::ButtonStyle::Secondary;

    commands.insert_resource(ClearColor(style.canvas()));
    commands.spawn((
        Camera2d,
        Camera {
            order: 1,
            clear_color: ClearColorConfig::None,
            ..default()
        },
        bevy::ui::IsDefaultUiCamera,
    ));
    commands
        .spawn((
            StudioRoot,
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    height: Val::Px(TITLE_HEIGHT),
                    flex_shrink: 0.0,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(5.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::ZERO),
                    ..default()
                },
                BackgroundColor(style.raised()),
            ))
            .with_children(|title| {
                style.button(
                    title,
                    "File",
                    Action::File(project_lifecycle::Command::Menu),
                    Secondary,
                );
                title
                    .spawn((
                        Interaction::None,
                        FocusPolicy::Block,
                        Action::MoveWindow,
                        BackgroundColor(Color::NONE),
                        Node {
                            flex_grow: 1.0,
                            align_self: AlignSelf::Stretch,
                            align_items: AlignItems::Center,
                            padding: UiRect::left(Val::Px(10.0)),
                            ..default()
                        },
                    ))
                    .with_children(|drag| {
                        drag.spawn(style.heading("Arcana Studio  ·  ", 13.0));
                        readout(drag, &style, Readout::Scene, 13.0);
                    });
                style.button(title, "Settings", Action::Settings, Secondary);
                style.button(title, "−", Action::Minimize, Secondary);
                style.button(title, "□", Action::Maximize, Secondary);
                style.button(title, "×", Action::Close, Secondary);
            });
            root.spawn((
                EditorBody,
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::ZERO,
                    min_height: Val::ZERO,
                    ..default()
                },
            ))
            .with_children(|body| {
                scene_tree::build(body, &style);
                body.spawn(Node {
                    flex_grow: 1.0,
                    flex_basis: Val::ZERO,
                    min_width: Val::ZERO,
                    padding: UiRect::all(Val::Px(12.0)),
                    flex_direction: FlexDirection::Column,
                    ..default()
                })
                .with_children(|view| {
                    chat::build(view, &style, editor.chat_open);
                    scene_tree::build_launcher(view, &style);
                    view.spawn((
                        InspectorRestore,
                        viewport::PointerOverlay,
                        RelativeCursorPosition::default(),
                        chat::visibility(!layout.inspector_open),
                        Node {
                            position_type: PositionType::Absolute,
                            top: Val::Px(12.0),
                            right: Val::Px(12.0),
                            ..default()
                        },
                    ))
                    .with_children(|launcher| {
                        style.button(launcher, "Inspector", Action::ToggleInspector, Secondary);
                    });
                });
                body.spawn((
                    InspectorDivider,
                    RelativeCursorPosition::default(),
                    Node {
                        display: dock_display(layout.inspector_open),
                        width: Val::Px(DIVIDER_WIDTH),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BackgroundColor(style.raised()),
                ));
                let (mut inspector_node, background) = panel(layout.inspector, &style);
                inspector_node.display = dock_display(layout.inspector_open);
                body.spawn((Inspector, inspector_node, background))
                    .with_children(|inspector| {
                        inspector
                            .spawn(Node {
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                ..default()
                            })
                            .with_children(|header| {
                                header.spawn(style.heading("Inspector", 23.0));
                                style.button(header, "Hide", Action::ToggleInspector, Secondary);
                            });
                        inspector.spawn(row()).with_children(|buttons| {
                            style.button(buttons, "Previous", Action::Previous, Secondary);
                            style.button(buttons, "Next", Action::Next, Secondary);
                        });
                        readout(inspector, &style, Readout::Inspector, 15.0);
                        inspector.spawn(style.quiet("Translation · 1 unit", 14.0));
                        inspector.spawn(row()).with_children(|buttons| {
                            for (axis, names) in [["−X", "+X"], ["−Y", "+Y"], ["−Z", "+Z"]]
                                .into_iter()
                                .enumerate()
                            {
                                style.button(
                                    buttons,
                                    names[0],
                                    Action::Nudge(axis, -1.0),
                                    Secondary,
                                );
                                style.button(
                                    buttons,
                                    names[1],
                                    Action::Nudge(axis, 1.0),
                                    Secondary,
                                );
                            }
                        });
                        inspector.spawn(row()).with_children(|buttons| {
                            style.button(buttons, "Frame", Action::Frame, Secondary);
                            style.button(buttons, "Follow", Action::Follow, Secondary);
                            style.button(buttons, "Release", Action::Release, Secondary);
                        });
                        inspector.spawn(row()).with_children(|buttons| {
                            style.button(buttons, "Undo", Action::Undo, Secondary);
                            style.button(buttons, "Redo", Action::Redo, Secondary);
                            style.button(
                                buttons,
                                "Save",
                                Action::File(project_lifecycle::Command::Save),
                                Secondary,
                            );
                        });
                        inspector.spawn(style.heading("Assets", 18.0));
                        inspector.spawn(row()).with_children(|buttons| {
                            style.button(buttons, "Prev", Action::AssetPrevious, Secondary);
                            style.button(buttons, "Next", Action::AssetNext, Secondary);
                        });
                        style.button(inspector, "Refresh", Action::AssetRefresh, Secondary);
                        readout(inspector, &style, Readout::Assets, 13.0);
                    });
            });
        });
}

fn panel(width: f32, style: &chat::Style) -> (Node, BackgroundColor) {
    (
        Node {
            width: Val::Px(width),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(10.0),
            padding: UiRect::all(Val::Px(12.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(style.surface()),
    )
}

fn row() -> Node {
    Node {
        flex_wrap: FlexWrap::Wrap,
        column_gap: Val::Px(5.0),
        row_gap: Val::Px(5.0),
        ..default()
    }
}

fn readout(parent: &mut ChildSpawnerCommands, style: &chat::Style, kind: Readout, font_size: f32) {
    parent.spawn((kind, style.body("", font_size)));
}

fn panel_actions() -> bevy::ecs::schedule::ScheduleConfigs<bevy::ecs::system::ScheduleSystem> {
    // A launcher press is outside the panel. Dismiss only the chat that was
    // already open, before applying that press's action.
    (chat::dismiss_on_click_away, button_actions).chain()
}

fn button_actions(
    mut buttons: Query<
        (
            &Interaction,
            &Action,
            &mut BackgroundColor,
            Option<&chat::ButtonStyle>,
        ),
        Changed<Interaction>,
    >,
    mut editor: ResMut<Editor>,
    mut layout: ResMut<DockLayout>,
    mut session: ResMut<StudioSession>,
    style: Res<chat::Style>,
    mut window: Single<(Entity, &mut Window), With<PrimaryWindow>>,
    _main_thread: NonSendMarker,
    mut title_click: Local<Option<(std::time::Instant, Vec2)>>,
    mut file: MessageWriter<project_lifecycle::Command>,
    menu: Res<project_lifecycle::FileMenu>,
    mut settings: ResMut<settings::SettingsView>,
) {
    let (window_entity, window) = &mut *window;
    let toggle_maximized = |window: &mut Window| {
        let maximized = bevy::winit::WINIT_WINDOWS.with_borrow(|windows| {
            windows
                .get_window(*window_entity)
                .is_some_and(|native| native.is_maximized())
        });
        window.set_maximized(!maximized);
    };
    for (&interaction, &action, mut color, themed) in &mut buttons {
        if let Some(themed) = themed {
            color.0 = style.button_color(*themed, interaction);
        }
        if interaction == Interaction::Pressed {
            match action {
                Action::Settings => {
                    if menu.active() {
                        continue;
                    }
                    editor.chat_focus = false;
                    settings.toggle();
                }
                Action::ToggleInspector if !settings.is_open() => {
                    layout.inspector_open = !layout.inspector_open;
                    layout.drag = None;
                    editor.chat_focus = false;
                }
                Action::ToggleSceneTree if !settings.is_open() => {
                    layout.scene_tree_open = !layout.scene_tree_open;
                    editor.chat_focus = false;
                }
                Action::MoveWindow => {
                    let now = std::time::Instant::now();
                    let position = window.cursor_position().unwrap_or_default();
                    if title_click.take().is_some_and(|(then, previous)| {
                        now.duration_since(then) <= std::time::Duration::from_millis(400)
                            && position.distance(previous) <= 6.
                    }) {
                        toggle_maximized(window);
                    } else {
                        *title_click = Some((now, position));
                        window.start_drag_move();
                    }
                }
                Action::Minimize => window.set_minimized(true),
                Action::Maximize => {
                    *title_click = None;
                    toggle_maximized(window);
                }
                Action::Close => {
                    file.write(project_lifecycle::Command::Close);
                }
                Action::File(command) if !settings.is_open() || menu.active() => {
                    file.write(command);
                }
                _ if !settings.is_open() && !menu.active() => {
                    execute(action, &mut editor, &mut session)
                }
                _ => {}
            }
        }
    }
}

fn save_scene(editor: &mut Editor, session: &mut StudioSession) -> Result<(), String> {
    session.save().map_err(|error| error.to_string())?;
    editor.saved_content = session.scene().cloned();
    editor.saved_race = session.race().cloned();
    Ok(())
}

fn dock_display(open: bool) -> Display {
    if open {
        Display::Flex
    } else {
        Display::None
    }
}

fn sync_inspector_visibility(
    layout: Res<DockLayout>,
    mut dock: Query<&mut Node, Or<(With<Inspector>, With<InspectorDivider>)>>,
    mut launcher: Single<&mut Visibility, With<InspectorRestore>>,
) {
    if layout.is_changed() {
        for mut node in &mut dock {
            node.display = dock_display(layout.inspector_open);
        }
        **launcher = chat::visibility(!layout.inspector_open);
    }
}

fn resize_inspector(
    mut commands: Commands,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<(Entity, &Window, Option<&CursorIcon>), With<PrimaryWindow>>,
    divider: Single<(&RelativeCursorPosition, &mut BackgroundColor), With<InspectorDivider>>,
    mut inspector: Single<&mut Node, With<Inspector>>,
    mut layout: ResMut<DockLayout>,
    settings: Res<settings::SettingsView>,
    style: Res<chat::Style>,
) {
    let (entity, window, icon) = *window;
    let (hit, mut color) = divider.into_inner();
    let cursor = window.cursor_position();
    let hovered =
        layout.inspector_open && !settings.is_open() && cursor.is_some() && hit.cursor_over();
    if !layout.inspector_open
        || settings.is_open()
        || !window.focused
        || !mouse.pressed(MouseButton::Left)
    {
        if layout.drag.is_some() {
            layout.drag = None;
        }
    } else if let Some(cursor) = cursor {
        if hovered && mouse.just_pressed(MouseButton::Left) {
            layout.drag = Some((cursor.x, layout.inspector_width(window.width())));
        }
        if let Some((start, width)) = layout.drag {
            let (min, max) = layout.limits(window.width());
            layout.inspector = (width + start - cursor.x).clamp(min, max);
        }
    }
    let width = Val::Px(layout.inspector_width(window.width()));
    if inspector.width != width {
        inspector.width = width;
    }
    let resize = CursorIcon::System(SystemCursorIcon::EwResize);
    let has_resize = matches!(icon, Some(CursorIcon::System(SystemCursorIcon::EwResize)));
    let active = hovered || layout.drag.is_some();
    if active && !has_resize {
        commands.entity(entity).insert(resize);
    } else if !active && has_resize {
        commands.entity(entity).insert(CursorIcon::default());
    }
    let fill = if active {
        style.button_color(chat::ButtonStyle::Accent, Interaction::Hovered)
    } else {
        style.raised()
    };
    if color.0 != fill {
        color.0 = fill;
    }
}

fn resize_window(
    mouse: Res<ButtonInput<MouseButton>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    use bevy::math::CompassOctant::*;
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let edge = 5.0;
    let left = cursor.x < edge;
    let right = cursor.x > window.width() - edge;
    let top = cursor.y < edge;
    let bottom = cursor.y > window.height() - edge;
    let direction = match (left, right, top, bottom) {
        (true, _, true, _) => NorthWest,
        (_, true, true, _) => NorthEast,
        (true, _, _, true) => SouthWest,
        (_, true, _, true) => SouthEast,
        (true, _, _, _) => West,
        (_, true, _, _) => East,
        (_, _, true, _) => North,
        (_, _, _, true) => South,
        _ => return,
    };
    window.start_drag_resize(direction);
}

fn keyboard(
    mut events: MessageReader<KeyboardInput>,
    mut paste: MessageReader<bevy::window::Ime>,
    keys: Res<ButtonInput<KeyCode>>,
    mut editor: ResMut<Editor>,
    mut session: ResMut<StudioSession>,
    primary: Single<Entity, With<PrimaryWindow>>,
    settings: Res<settings::SettingsView>,
    file_menu: Res<project_lifecycle::FileMenu>,
    mut transcript_scroll: Query<(&mut ScrollPosition, &mut chat::Scrollback)>,
    mut clipboard: Local<composer::Clipboard>,
    mut layout: composer::Layout,
    mut previous_modifiers: Local<[bool; 6]>,
) {
    use bevy::input::keyboard::Key;
    const MODIFIERS: [KeyCode; 6] = [
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
    ];
    let current = MODIFIERS.map(|key| keys.pressed(key));
    let mut modifiers = current;
    // ButtonInput has already processed the entire batch. Replay modifier
    // events in order so a quick press and release still registers a chord.
    let batch: Vec<_> = events
        .read()
        .filter(|event| event.window == *primary)
        .collect();
    for event in &batch {
        if let Some(index) = MODIFIERS.iter().position(|key| *key == event.key_code) {
            modifiers[index] = previous_modifiers[index];
        }
    }
    *previous_modifiers = current;
    for event in batch {
        if let Some(index) = MODIFIERS.iter().position(|key| *key == event.key_code) {
            modifiers[index] = event.state.is_pressed();
            continue;
        }
        if settings.is_open() || file_menu.active() || !event.state.is_pressed() {
            continue;
        }
        let control = modifiers[0] || modifiers[1];
        let shift = modifiers[2] || modifiers[3];
        let super_key = modifiers[4] || modifiers[5];
        let history_paste = if chat::history_open(&editor)
            && control
            && !event.repeat
            && matches!(event.key_code, KeyCode::KeyP | KeyCode::KeyV)
        {
            clipboard.paste()
        } else {
            None
        };
        if chat::history_input(&mut editor, event, control || super_key, history_paste) {
            continue;
        }
        let action = if control && event.key_code == KeyCode::Space {
            (!event.repeat).then_some(Action::OpenChat)
        } else if shift
            && editor.chat_open
            && matches!(event.key_code, KeyCode::Home | KeyCode::End)
        {
            for (mut position, mut scrollback) in &mut transcript_scroll {
                scrollback.jump(&mut position, event.key_code == KeyCode::End);
            }
            None
        } else if editor.chat_focus {
            let command = &mut editor.command;
            match event.key_code {
                KeyCode::KeyA if control => command.select_all(),
                KeyCode::KeyC | KeyCode::KeyX if control && !event.repeat => {
                    if let Some(selection) = command.selected_text() {
                        clipboard.copy(selection);
                        if event.key_code == KeyCode::KeyX {
                            command.insert("");
                        }
                    }
                }
                KeyCode::KeyP | KeyCode::KeyV if control && !event.repeat => {
                    if let Some(text) = clipboard.paste() {
                        command.insert(&text);
                    }
                }
                KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                    command.horizontal(event.key_code == KeyCode::ArrowRight, control, shift);
                }
                KeyCode::Home | KeyCode::End => {
                    let rows = layout.rows(command.text());
                    command.edge(&rows, event.key_code == KeyCode::End);
                }
                KeyCode::ArrowUp | KeyCode::ArrowDown if !control => {
                    let rows = layout.rows(command.text());
                    command.vertical(&rows, event.key_code == KeyCode::ArrowDown, shift);
                }
                _ => {
                    let action = match &event.logical_key {
                        Key::Enter if !control && !super_key && shift => {
                            command.insert("\n");
                            None
                        }
                        Key::Enter if !control && !super_key && !event.repeat => {
                            Some(Action::Author)
                        }
                        Key::Escape => {
                            chat::dismiss(&mut editor);
                            None
                        }
                        Key::Backspace => {
                            command.delete(false);
                            None
                        }
                        Key::Delete => {
                            command.delete(true);
                            None
                        }
                        Key::Space if !control && !super_key => {
                            command.insert(" ");
                            None
                        }
                        Key::Character(text) if !control && !super_key => {
                            command.insert(text);
                            None
                        }
                        _ => None,
                    };
                    if let Some(action) = action {
                        execute(action, &mut editor, &mut session);
                    }
                }
            }
            None
        } else if control {
            match event.key_code {
                KeyCode::KeyZ if shift => Some(Action::Redo),
                KeyCode::KeyZ => Some(Action::Undo),
                KeyCode::KeyY => Some(Action::Redo),
                _ => None,
            }
        } else if event.key_code == KeyCode::KeyF {
            Some(Action::Frame)
        } else {
            None
        };
        if let Some(action) = action {
            execute(action, &mut editor, &mut session);
        }
    }
    for event in paste.read() {
        if let bevy::window::Ime::Commit { window, value } = event {
            if *window == *primary && editor.chat_focus && !settings.is_open() {
                editor.command.insert(value);
            }
        }
    }
}

fn dropped_proposals(
    mut events: MessageReader<bevy::window::FileDragAndDrop>,
    mut editor: ResMut<Editor>,
    session: Res<StudioSession>,
    settings: Res<settings::SettingsView>,
) {
    const MAX_PROPOSAL_BYTES: u64 = 256 * 1024;
    for event in events.read() {
        if settings.is_open() {
            continue;
        }
        let bevy::window::FileDragAndDrop::DroppedFile { path_buf, .. } = event else {
            continue;
        };
        let result = (|| -> Result<Pending, String> {
            use std::io::Read;

            if !std::fs::symlink_metadata(path_buf)
                .map_err(|err| err.to_string())?
                .is_file()
            {
                return Err("Drop a regular proposal JSON file".into());
            }
            let file = std::fs::File::open(path_buf).map_err(|err| err.to_string())?;
            let mut text = String::new();
            file.take(MAX_PROPOSAL_BYTES + 1)
                .read_to_string(&mut text)
                .map_err(|err| err.to_string())?;
            if text.len() as u64 > MAX_PROPOSAL_BYTES {
                return Err("Proposal JSON is larger than 256 KiB".into());
            }
            let proposal = serde_json::from_str(&text).map_err(|err| err.to_string())?;
            review_proposal(&session, proposal, EditSource::Generated)
        })();
        editor.chat_focus = false;
        stage_review(&mut editor, result);
    }
}

fn execute(action: Action, editor: &mut Editor, session: &mut StudioSession) {
    if !matches!(action, Action::Compose) {
        editor.chat_focus = false;
    }
    match action {
        Action::MoveWindow
        | Action::Minimize
        | Action::Maximize
        | Action::Close
        | Action::Settings
        | Action::ToggleInspector
        | Action::ToggleSceneTree
        | Action::File(_) => {}
        Action::ChatTab(action) => chat::tab_action(editor, action),
        Action::Compose | Action::OpenChat => {
            editor.chat_open = true;
            editor.chat_focus = true;
        }
        Action::AssetPrevious => editor.asset_page = editor.asset_page.saturating_sub(1),
        Action::AssetNext => {
            editor.asset_page =
                (editor.asset_page + 1).min(session.assets().len().saturating_sub(1) / ASSET_PAGE);
        }
        Action::AssetRefresh => {
            editor.status = match session.refresh_assets() {
                Ok(()) => {
                    editor.asset_page = editor
                        .asset_page
                        .min(session.assets().len().saturating_sub(1) / ASSET_PAGE);
                    "Refreshed tracked assets".into()
                }
                Err(error) => error.to_string(),
            };
        }
        Action::Previous | Action::Next => {
            let Some(scene) = session.scene() else { return };
            let len = scene.entities.len();
            if len != 0 {
                let index = scene
                    .entities
                    .iter()
                    .position(|entity| Some(&entity.id) == editor.selected.as_ref());
                let index = match (index, action) {
                    (Some(index), Action::Previous) => (index + len - 1) % len,
                    (Some(index), _) => (index + 1) % len,
                    (None, Action::Previous) => len - 1,
                    (None, _) => 0,
                };
                editor.selected = Some(scene.entities[index].id.clone());
            }
        }
        Action::Frame => editor.camera_request = Some(CameraRequest::Frame),
        Action::Follow => editor.camera_request = Some(CameraRequest::Follow),
        Action::Release => editor.camera_request = Some(CameraRequest::Release),
        Action::Undo | Action::Redo => {
            let (verb, result) = if matches!(action, Action::Undo) {
                ("Undo", session.undo())
            } else {
                ("Redo", session.redo())
            };
            editor.status = match result {
                Ok(Some(edit)) => format!("{verb}: {}", edit.summary),
                Ok(None) => format!("{verb}: nothing to do"),
                Err(err) => err.to_string(),
            };
        }
        Action::Nudge(axis, delta) => {
            let Some(entity) = selected_entity(session, editor) else {
                return;
            };
            let mut xyz = translation(entity);
            xyz[axis] += delta;
            let proposal = ChangeProposal::new(
                "inspector-translation",
                session.revision(),
                vec![move_entity(entity, xyz)],
            );
            editor.status = match session.apply(proposal, EditSource::Manual) {
                Ok(report) => report.edit.summary,
                Err(err) => err.to_string(),
            };
        }
        Action::Author => {
            if editor.author_job.is_some() {
                editor.status = "MAGE is already replying.".into();
            } else if editor.pending.is_some() {
                editor.status = "Apply or discard the pending proposal before sending.".into();
            } else {
                match author::start(editor, session) {
                    Ok(job) => {
                        editor.author_job = Some(job);
                        editor.author_revision = session.revision();
                        let conversation = editor.chat_history.active_id();
                        editor.author_conversation = conversation;
                        let prompt = editor.command.text().trim().to_owned();
                        editor.command.submitted(prompt.clone());
                        editor
                            .chat_history
                            .turns_mut(conversation)
                            .push(author::Turn {
                                prompt,
                                streaming: true,
                                ..default()
                            });
                        editor.status = "Working on it".into();
                        chat::persist(editor);
                    }
                    Err(error) => editor.status = error,
                }
            }
        }
        Action::Apply if editor.has_visible_proposal() => {
            let pending = editor.pending.take().unwrap();
            editor.pending_chat = None;
            editor.status =
                apply_pending(editor, session, pending, true).unwrap_or_else(|error| error);
        }
        Action::Reject => {
            if editor.has_visible_proposal() && editor.pending.take().is_some() {
                editor.pending_chat = None;
                editor.status = "Proposal rejected; scene unchanged".into();
            }
        }
        Action::Apply => {}
    }
}

fn apply_pending(
    editor: &mut Editor,
    session: &mut StudioSession,
    pending: Pending,
    frame_additions: bool,
) -> Result<String, String> {
    let requested = if frame_additions {
        pending
            .proposal
            .changes
            .iter()
            .filter_map(|change| match change {
                Change::AddEntity { entity } => Some(entity.id.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let report = session
        .apply_with_race(pending.proposal, pending.source, pending.race)
        .map_err(|error| error.to_string())?;
    if !requested.is_empty() {
        editor.camera_request = Some(CameraRequest::Spawn(requested));
    }
    Ok(report.edit.summary)
}

fn stage_review(editor: &mut Editor, result: Result<Pending, String>) -> bool {
    editor.pending_chat = None;
    match result {
        Ok(pending) => {
            editor.pending = Some(pending);
            editor.status = "Review the proposal before applying".into();
            true
        }
        Err(err) => {
            editor.pending = None;
            editor.status = err;
            false
        }
    }
}

fn selected_entity<'a>(session: &'a StudioSession, editor: &Editor) -> Option<&'a SceneEntity> {
    let id = editor.selected.as_ref()?;
    session
        .scene()?
        .entities
        .iter()
        .find(|entity| &entity.id == id)
}

fn translation(entity: &SceneEntity) -> [f32; 3] {
    if let Some(player) = arcana_project::PlayerController::from_entity(entity) {
        return player.center();
    }
    entity
        .components
        .iter()
        .find(|component| component.kind == "Transform")
        .and_then(|component| arcana_runtime::scene::parse_transform(&component.data))
        .map(|transform| transform.translation.to_array())
        .unwrap_or_default()
}

fn move_entity(entity: &SceneEntity, xyz: [f32; 3]) -> Change {
    if let Some(mut player) = arcana_project::PlayerController::from_entity(entity) {
        player.spawn = [xyz[0], xyz[1] - player.size / 2.0, xyz[2]];
        return Change::SetComponent {
            entity: entity.id.clone(),
            component: SceneComponent {
                kind: arcana_project::PlayerController::KIND.into(),
                data: json!(player),
            },
        };
    }
    let mut data = entity
        .components
        .iter()
        .find(|component| component.kind == "Transform")
        .and_then(|component| component.data.as_object().cloned())
        .unwrap_or_default();
    data.insert("translation".into(), json!(xyz));
    Change::SetComponent {
        entity: entity.id.clone(),
        component: SceneComponent {
            kind: "Transform".into(),
            data: data.into(),
        },
    }
}

fn review_proposal(
    session: &StudioSession,
    proposal: ChangeProposal,
    source: EditSource,
) -> Result<Pending, String> {
    review_with_race(session, proposal, source, None)
}

fn review_with_race(
    session: &StudioSession,
    proposal: ChangeProposal,
    source: EditSource,
    race: scene_tools::RaceUpdate,
) -> Result<Pending, String> {
    let diff = session
        .preview_with_race(proposal.clone(), race.clone())
        .map_err(|err| err.to_string())?;
    let candidate = session
        .candidate_scene(&proposal)
        .map_err(|err| err.to_string())?;
    let review = session.review(&proposal).map_err(|err| err.to_string())?;
    let description = format!(
        "{}\nAffected: {}\nBuild: {:?}\nExport: {:?}",
        diff.summary,
        review.affected_objects.join(", "),
        if review.compilation.requires_build {
            "required"
        } else {
            "not required"
        },
        review.export_compat.verdict,
    );
    let mut description = format!("{description}\nGreen: new or changed · Red: deleted");
    if let Some(current) = session.scene() {
        use std::fmt::Write;
        const MAX_DETAIL: usize = 5000;
        let affected: std::collections::BTreeSet<_> = proposal
            .changes
            .iter()
            .map(|change| match change {
                Change::AddEntity { entity } => entity.id.0.as_str(),
                Change::RemoveEntity { entity }
                | Change::SetComponent { entity, .. }
                | Change::RemoveComponent { entity, .. } => entity.0.as_str(),
            })
            .collect();
        'entities: for id in affected {
            let before = current.entities.iter().find(|entity| entity.id.0 == id);
            let after = candidate.entities.iter().find(|entity| entity.id.0 == id);
            if before == after {
                continue;
            }
            let _ = write!(description, "\n{id}");
            let kinds: std::collections::BTreeSet<_> = before
                .into_iter()
                .chain(after)
                .flat_map(|entity| entity.components.iter().map(|component| &component.kind))
                .collect();
            for kind in kinds {
                let value = |entity: Option<&SceneEntity>| {
                    entity
                        .and_then(|entity| entity.components.iter().find(|c| &c.kind == kind))
                        .map(|c| c.data.to_string())
                };
                let (old, new) = (value(before), value(after));
                if old != new {
                    let old = old.as_deref().unwrap_or("—");
                    let new = new.as_deref().unwrap_or("—");
                    if description.len() + old.len() + new.len() + kind.len() > MAX_DETAIL {
                        description.push_str("\n… additional scene details omitted");
                        break 'entities;
                    }
                    let _ = write!(description, "\n  {kind}: {old} → {new}");
                }
            }
        }
    }
    let description = match &race {
        Some(Some(race)) => format!(
            "{description}\nCheckpoint order: {}\nTime limit: {}",
            race.checkpoints
                .iter()
                .map(|id| id.0.as_str())
                .collect::<Vec<_>>()
                .join(" → "),
            race.time_limit_ms
                .map_or_else(|| "none".into(), |ms| format!("{ms} ms"))
        ),
        Some(None) => format!("{description}\nRemove race configuration"),
        None => description,
    };
    Ok(Pending {
        proposal,
        race,
        candidate,
        source,
        review: description,
    })
}

const ASSET_PAGE: usize = 5;

fn update_readouts(
    mut labels: Query<(&Readout, &mut Text)>,
    session: Res<StudioSession>,
    editor: Res<Editor>,
) {
    if !editor.is_changed() && !session.is_changed() {
        return;
    }
    for (label, mut text) in &mut labels {
        let value = match label {
            Readout::Scene => session.scene().map_or_else(|| "Viewport · no scene".into(), |scene| {
                let dirty = if Some(scene) == editor.saved_content.as_ref() && session.race() == editor.saved_race.as_ref() { "" } else { " *" };
                format!("{}{} · revision {} · {} objects", session.project_name().unwrap_or(&scene.name), dirty, session.revision(), scene.entities.len())
            }),
            Readout::Inspector => selected_entity(&session, &editor).map_or_else(
                || "No selection".into(),
                |entity| {
                    let [x, y, z] = translation(entity);
                    let components = entity.components.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>().join(", ");
                    format!("{}\nTranslation: {x:.2}, {y:.2}, {z:.2}\nPrefab: {}\nComponents: {components}",
                        entity.id.0, entity.prefab.as_deref().unwrap_or("—"))
                },
            ),
            Readout::Assets => {
                let assets = session.assets();
                if assets.is_empty() {
                    "No tracked assets".into()
                } else {
                    let start = editor.asset_page * ASSET_PAGE;
                    let mut description = format!("{} tracked", assets.len());
                    for asset in assets.iter().skip(start).take(ASSET_PAGE) {
                        use std::fmt::Write as _;
                        let _ = write!(description, "\n{} · {}", asset.id, asset.content_type);
                    }
                    description
                }
            }
            Readout::Input => {
                let draft = editor.command.text();
                if draft.is_empty() {
                    if editor.chat_focus { "▏".into() } else { "Message MAGE…".into() }
                } else {
                    composer::display(draft)
                }
            }
            Readout::Proposal => editor.pending.as_ref().map_or_else(|| "No proposal awaiting review".into(), |pending| {
                if pending.proposal.base_revision != session.revision() {
                    format!("Stale — preview again against the current revision\n{}", pending.review)
                } else {
                    pending.review.clone()
                }
            }),
        };
        if text.0 != value {
            text.0 = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_space_opens_and_focuses_chat_without_editing_the_draft() {
        use bevy::input::{keyboard::Key, ButtonState};

        let mut app = App::new();
        app.insert_resource(Editor {
            command: "draft".into(),
            ..default()
        })
        .insert_resource(StudioSession::new())
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<settings::SettingsView>()
        .init_resource::<project_lifecycle::FileMenu>()
        .add_message::<KeyboardInput>()
        .add_message::<bevy::window::Ime>()
        .add_systems(Update, keyboard);
        let world = app.world_mut();
        let primary = world.spawn((Window::default(), PrimaryWindow)).id();
        let secondary = world.spawn(Window::default()).id();
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ControlRight);

        let press_space = |app: &mut App, window, repeat| {
            app.world_mut().write_message(KeyboardInput {
                key_code: KeyCode::Space,
                logical_key: Key::Space,
                state: ButtonState::Pressed,
                text: None,
                repeat,
                window,
            });
            app.update();
        };

        press_space(&mut app, secondary, false);
        assert!(!app.world().resource::<Editor>().chat_open);

        app.world_mut()
            .resource_mut::<settings::SettingsView>()
            .toggle();
        press_space(&mut app, primary, false);
        assert!(!app.world().resource::<Editor>().chat_open);
        app.world_mut()
            .resource_mut::<settings::SettingsView>()
            .toggle();

        press_space(&mut app, primary, true);
        assert!(!app.world().resource::<Editor>().chat_open);
        press_space(&mut app, primary, false);
        let editor = app.world().resource::<Editor>();
        assert!(editor.chat_open && editor.chat_focus);
        assert_eq!(editor.command.text(), "draft");

        app.world_mut().resource_mut::<Editor>().chat_focus = false;
        press_space(&mut app, primary, false);
        press_space(&mut app, primary, true);
        let editor = app.world().resource::<Editor>();
        assert!(editor.chat_open && editor.chat_focus);
        assert_eq!(editor.command.text(), "draft");

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::ControlRight);
        press_space(&mut app, primary, false);
        assert_eq!(app.world().resource::<Editor>().command.text(), "draft ");

        app.world_mut().resource_mut::<Editor>().chat_focus = false;
        for (key_code, logical_key, state) in [
            (KeyCode::ControlLeft, Key::Control, ButtonState::Pressed),
            (KeyCode::Space, Key::Space, ButtonState::Pressed),
            (KeyCode::ControlLeft, Key::Control, ButtonState::Released),
        ] {
            app.world_mut().write_message(KeyboardInput {
                key_code,
                logical_key,
                state,
                text: None,
                repeat: false,
                window: primary,
            });
        }
        app.update();
        let editor = app.world().resource::<Editor>();
        assert!(editor.chat_focus);
        assert_eq!(editor.command.text(), "draft ");
    }

    #[test]
    fn chat_launcher_reopens_after_clicking_away() {
        let mut app = App::new();
        app.insert_resource(Editor {
            chat_open: true,
            chat_focus: true,
            command: "draft".into(),
            ..default()
        })
        .insert_resource(StudioSession::new())
        .init_resource::<Assets<Font>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<DockLayout>()
        .init_resource::<preferences::InteractionPreferences>()
        .init_resource::<settings::SettingsView>()
        .init_resource::<live::LiveWalk>()
        .init_resource::<project_lifecycle::FileMenu>()
        .add_message::<project_lifecycle::Command>()
        .add_systems(Startup, chat::load_style)
        .add_systems(Update, (panel_actions(), chat::sync_visibility).chain());
        let world = app.world_mut();
        world.spawn((Window::default(), PrimaryWindow));
        let panel = world
            .spawn((
                chat::ChatOverlay,
                Visibility::Inherited,
                bevy::ui::RelativeCursorPosition::default(),
            ))
            .id();
        let launcher = world
            .spawn((
                chat::ChatLauncher,
                Action::OpenChat,
                BackgroundColor::default(),
                Visibility::Hidden,
                Interaction::None,
            ))
            .id();

        for _ in 0..3 {
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            app.update();
            let world = app.world_mut();
            assert!(!world.resource::<Editor>().chat_open);
            assert_eq!(
                world.get::<Visibility>(launcher),
                Some(&Visibility::Inherited)
            );
            world.resource_mut::<ButtonInput<MouseButton>>().reset_all();
            world
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            world.entity_mut(launcher).insert(Interaction::Pressed);
            app.update();
            let world = app.world_mut();
            let editor = world.resource::<Editor>();
            assert!(editor.chat_open && editor.chat_focus);
            assert_eq!(editor.command.text(), "draft");
            assert_eq!(world.get::<Visibility>(panel), Some(&Visibility::Inherited));
            world.resource_mut::<ButtonInput<MouseButton>>().reset_all();
            world.entity_mut(launcher).insert(Interaction::None);
        }
    }

    #[test]
    fn reviewing_without_applying_does_not_change_the_scene() {
        let mut session = StudioSession::new();
        session.set_scene("main").unwrap();
        let mut editor = Editor::default();
        let before = session.revision();
        let proposal = ChangeProposal::new(
            "studio-test",
            before,
            vec![Change::AddEntity {
                entity: SceneEntity {
                    id: EntityId("marker".into()),
                    prefab: None,
                    components: vec![SceneComponent {
                        kind: "Transform".into(),
                        data: json!({"translation": [1.0, 2.0, 3.0]}),
                    }],
                },
            }],
        );
        let review = |session: &StudioSession| {
            review_proposal(session, proposal.clone(), EditSource::Generated)
        };
        assert!(stage_review(&mut editor, review(&session)));
        assert_eq!(session.revision(), before);
        assert!(session.scene().unwrap().entities.is_empty());

        execute(Action::Reject, &mut editor, &mut session);
        assert!(editor.pending.is_none());
        assert_eq!(session.revision(), before);

        assert!(stage_review(&mut editor, review(&session)));
        execute(Action::Apply, &mut editor, &mut session);
        assert!(editor.pending.is_none());
        assert!(session.revision() > before);
        assert_eq!(
            translation(&session.scene().unwrap().entities[0]),
            [1.0, 2.0, 3.0]
        );
        assert!(matches!(
            editor.camera_request,
            Some(CameraRequest::Spawn(_))
        ));
    }
}
