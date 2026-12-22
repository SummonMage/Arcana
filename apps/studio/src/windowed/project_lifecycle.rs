use super::{chat, composer, live, save_scene, settings, Action, Editor, StudioSession};
use arcana_project::{Scene, MAIN_SCENE, PROJECT_MANIFEST};
use bevy::{
    input::keyboard::{Key, KeyCode, KeyboardInput},
    prelude::*,
    window::{PrimaryWindow, WindowCloseRequested},
};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Message, PartialEq, Eq)]
pub(super) enum Command {
    Menu,
    New,
    Open,
    Save,
    Close,
    Confirm,
    Discard,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Screen {
    #[default]
    Hidden,
    Menu,
    Unsaved(Command),
    Path(Command, Option<Command>),
}

#[derive(Resource, Default)]
pub(super) struct FileMenu {
    screen: Screen,
    path: composer::Composer,
    error: String,
}

impl FileMenu {
    pub(super) fn active(&self) -> bool {
        self.screen != Screen::Hidden
    }

    fn set(&mut self, screen: Screen) {
        self.screen = screen;
        self.error.clear();
        if matches!(screen, Screen::Path(_, _)) {
            self.path = default();
        }
    }
}

pub(crate) fn untitled() -> StudioSession {
    let scene = Scene::from_json(
        r#"{"name":"Main","entities":[
            {"id":"ground","components":[
                {"kind":"WalkablePlatform","data":{"top":[0,0,0],"size":[40,40]}}
            ]},
            {"id":"player","components":[
                {"kind":"PlayerController","data":{"spawn":[0,0,0],"size":1,"speed":4}}
            ]}
        ]}"#,
    )
    .expect("valid built-in starter scene");
    StudioSession::from_scene(&scene).expect("the starter scene is valid")
}

fn path_input(value: &str) -> Result<PathBuf, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("Enter a project folder path.".into());
    }
    if let Some(relative) = value.strip_prefix("~/") {
        let home = std::env::var_os("HOME").ok_or("Could not find your home folder.")?;
        return Ok(PathBuf::from(home).join(relative));
    }
    Ok(PathBuf::from(value))
}

fn open_path(path: &Path) -> &Path {
    if path.is_file()
        && path
            .file_name()
            .is_some_and(|name| name == PROJECT_MANIFEST)
    {
        path.parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        path
    }
}

fn dirty(editor: &Editor, session: &StudioSession) -> bool {
    session.scene() != editor.saved_content.as_ref() || session.race() != editor.saved_race.as_ref()
}

#[derive(Component)]
pub(super) struct Overlay;
#[derive(Component)]
pub(super) struct InputLabel;
#[derive(Component)]
pub(super) struct ErrorLabel;

pub(super) fn update(
    mut commands: MessageReader<Command>,
    mut close: MessageReader<WindowCloseRequested>,
    mut keyboard: MessageReader<KeyboardInput>,
    primary: Single<Entity, With<PrimaryWindow>>,
    mut modifiers: Local<[bool; 2]>,
    mut clipboard: Local<composer::Clipboard>,
    mut menu: ResMut<FileMenu>,
    mut editor: ResMut<Editor>,
    mut session: ResMut<StudioSession>,
    mut walking: ResMut<live::LiveWalk>,
    mut targeting: ResMut<super::SpawnTargeting>,
    settings: Res<settings::SettingsView>,
    mut exit: MessageWriter<AppExit>,
) {
    let mut requests = commands.read().copied().collect::<Vec<_>>();
    if close.read().any(|event| event.window == *primary) {
        requests.push(Command::Close);
    }
    for event in keyboard.read().filter(|event| event.window == *primary) {
        let control = match event.key_code {
            KeyCode::ControlLeft => Some(0),
            KeyCode::ControlRight => Some(1),
            _ => None,
        };
        if let Some(index) = control {
            modifiers[index] = event.state.is_pressed();
            continue;
        }
        if !event.state.is_pressed() {
            continue;
        }
        let control = modifiers.iter().any(|pressed| *pressed);
        if menu.active() && event.key_code == KeyCode::Escape {
            requests.push(Command::Cancel);
        } else if matches!(menu.screen, Screen::Path(_, _)) {
            match &event.logical_key {
                Key::Enter if !event.repeat => requests.push(Command::Confirm),
                Key::Backspace => menu.path.delete(false),
                Key::Delete => menu.path.delete(true),
                Key::ArrowLeft => menu.path.horizontal(false, control, false),
                Key::ArrowRight => menu.path.horizontal(true, control, false),
                Key::Character(_) if control && event.key_code == KeyCode::KeyA => {
                    menu.path.select_all()
                }
                Key::Character(_) if control && event.key_code == KeyCode::KeyV => {
                    if let Some(text) = clipboard.paste() {
                        menu.path.insert(text.trim());
                    }
                }
                Key::Character(text) if !control => menu.path.insert(text),
                Key::Space if !control => menu.path.insert(" "),
                _ => {}
            }
        } else if !menu.active() && !settings.is_open() && control && !event.repeat {
            match event.key_code {
                KeyCode::KeyS => requests.push(Command::Save),
                KeyCode::KeyN => requests.push(Command::New),
                KeyCode::KeyO => requests.push(Command::Open),
                _ => {}
            }
        }
    }

    for request in requests {
        let proceed = match request {
            Command::Menu if menu.active() => {
                menu.set(Screen::Hidden);
                None
            }
            Command::Menu => {
                editor.chat_focus = false;
                menu.set(Screen::Menu);
                None
            }
            Command::Cancel => {
                menu.set(Screen::Hidden);
                None
            }
            Command::New | Command::Open | Command::Close if dirty(&editor, &session) => {
                editor.chat_focus = false;
                menu.set(Screen::Unsaved(request));
                None
            }
            Command::Save => {
                let after = match menu.screen {
                    Screen::Unsaved(after) => Some(after),
                    _ => None,
                };
                if session.project_root().is_none() {
                    editor.chat_focus = false;
                    menu.set(Screen::Path(Command::Save, after));
                    None
                } else {
                    match save_scene(&mut editor, &mut session) {
                        Ok(()) => {
                            menu.set(Screen::Hidden);
                            editor.status = "Saved project scene".into();
                            after
                        }
                        Err(error) => {
                            editor.status = error.clone();
                            menu.set(Screen::Menu);
                            menu.error = error;
                            None
                        }
                    }
                }
            }
            Command::Confirm => match menu.screen {
                Screen::Path(Command::Save, after) => {
                    match path_input(menu.path.text()).and_then(|path| {
                        session
                            .save_new_project(&path)
                            .map_err(|error| error.to_string())
                    }) {
                        Ok(()) => {
                            editor.saved_content = session.scene().cloned();
                            editor.saved_race = session.race().cloned();
                            editor.status = "Saved new project".into();
                            chat::adopt_project(&mut editor, &session);
                            menu.set(Screen::Hidden);
                            after
                        }
                        Err(error) => {
                            menu.error = error;
                            None
                        }
                    }
                }
                Screen::Path(Command::Open, _) => {
                    match path_input(menu.path.text()).and_then(|path| {
                        StudioSession::from_project(open_path(&path))
                            .map_err(|error| error.to_string())
                    }) {
                        Ok(next) => {
                            replace(
                                next,
                                &mut editor,
                                &mut session,
                                &mut walking,
                                &mut targeting,
                            );
                            menu.set(Screen::Hidden);
                        }
                        Err(error) => menu.error = error,
                    }
                    None
                }
                _ => None,
            },
            Command::Discard => match menu.screen {
                Screen::Unsaved(after) => Some(after),
                _ => None,
            },
            other => Some(other),
        };
        match proceed {
            Some(Command::New) => {
                replace(
                    untitled(),
                    &mut editor,
                    &mut session,
                    &mut walking,
                    &mut targeting,
                );
                menu.set(Screen::Hidden);
            }
            Some(Command::Open) => {
                editor.chat_focus = false;
                menu.set(Screen::Path(Command::Open, None));
            }
            Some(Command::Close) => {
                exit.write(AppExit::Success);
            }
            _ => {}
        }
    }
}

fn replace(
    next: StudioSession,
    editor: &mut Editor,
    session: &mut StudioSession,
    walking: &mut live::LiveWalk,
    targeting: &mut super::SpawnTargeting,
) {
    session.replace_project(next);
    *walking = default();
    *targeting = default();
    editor.saved_content = session.scene().cloned();
    editor.saved_race = session.race().cloned();
    editor.selected = None;
    editor.pending = None;
    editor.asset_page = 0;
    editor.camera_request = Some(super::CameraRequest::Release);
    editor.status = "Ready".into();
    chat::reset_project(editor, session);
}

pub(super) fn render(
    mut commands: Commands,
    menu: Res<FileMenu>,
    style: Res<chat::Style>,
    overlays: Query<Entity, With<Overlay>>,
    mut input: Query<&mut Text, (With<InputLabel>, Without<ErrorLabel>)>,
    mut errors: Query<&mut Text, (With<ErrorLabel>, Without<InputLabel>)>,
    mut rendered: Local<Option<Screen>>,
) {
    let path = menu.path.text();
    if *rendered == Some(menu.screen) {
        if menu.is_changed() {
            for mut label in &mut input {
                label.0 = if path.is_empty() {
                    "Type or paste a path".into()
                } else {
                    path.into()
                };
            }
            for mut label in &mut errors {
                label.0.clone_from(&menu.error);
            }
        }
        return;
    }
    *rendered = Some(menu.screen);
    for entity in &overlays {
        commands.entity(entity).despawn();
    }
    if !menu.active() {
        return;
    }
    use chat::ButtonStyle::Secondary;
    let button = |parent: &mut ChildSpawnerCommands, label, action| {
        style.button(parent, label, Action::File(action), Secondary);
    };
    commands
        .spawn((
            Overlay,
            super::viewport::PointerOverlay,
            bevy::ui::RelativeCursorPosition::default(),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect {
                    top: Val::Px(super::TITLE_HEIGHT + 8.0),
                    left: Val::Px(8.0),
                    ..default()
                },
                justify_content: if menu.screen == Screen::Menu {
                    JustifyContent::Start
                } else {
                    JustifyContent::Center
                },
                align_items: if menu.screen == Screen::Menu {
                    AlignItems::Start
                } else {
                    AlignItems::Center
                },
                ..default()
            },
            BackgroundColor(Color::srgba(0., 0., 0., 0.36)),
            bevy::ui::FocusPolicy::Block,
            GlobalZIndex(100),
        ))
        .with_children(|overlay| {
            overlay
                .spawn((
                    Node {
                        width: Val::Px(if menu.screen == Screen::Menu {
                            215.0
                        } else {
                            520.0
                        }),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(9.0),
                        padding: UiRect::all(Val::Px(12.0)),
                        border_radius: BorderRadius::px(5.0, 5.0, 5.0, 5.0),
                        ..default()
                    },
                    BackgroundColor(style.surface()),
                ))
                .with_children(|panel| {
                    match menu.screen {
                        Screen::Menu => {
                            button(panel, "New Project", Command::New);
                            button(panel, "Open Project", Command::Open);
                            button(panel, "Save Project", Command::Save);
                        }
                        Screen::Unsaved(_) => {
                            panel.spawn(style.heading("Save changes before continuing?", 19.0));
                            button(panel, "Save Project", Command::Save);
                            button(panel, "Discard changes", Command::Discard);
                        }
                        Screen::Path(action, _) => {
                            let label = if action == Command::Open {
                                "Open Project"
                            } else {
                                "Save Project"
                            };
                            panel.spawn(style.heading(label, 19.0));
                            panel.spawn(style.quiet(
                        &if action == Command::Open {
                            format!("Project folder or {PROJECT_MANIFEST}")
                        } else {
                            format!("New or empty folder. The scene will be saved as {MAIN_SCENE}.")
                        },
                        13.0,
                    ));
                            panel
                                .spawn((
                                    Node {
                                        padding: UiRect::all(Val::Px(9.0)),
                                        overflow: Overflow::clip(),
                                        ..default()
                                    },
                                    BackgroundColor(style.canvas()),
                                ))
                                .with_children(|field| {
                                    field.spawn((
                                        InputLabel,
                                        style.body(
                                            if path.is_empty() {
                                                "Type or paste a path"
                                            } else {
                                                path
                                            },
                                            14.0,
                                        ),
                                    ));
                                });
                            button(panel, label, Command::Confirm);
                        }
                        Screen::Hidden => {}
                    }
                    panel.spawn((ErrorLabel, style.body(&menu.error, 13.0)));
                    button(panel, "Cancel", Command::Cancel);
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untitled_saves_and_reopens_without_overwriting_an_existing_project() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("new-project");
        let mut session = untitled();
        assert!(session.project_root().is_none());
        session.save_new_project(&root).unwrap();
        let next = StudioSession::from_project(open_path(&root.join(PROJECT_MANIFEST))).unwrap();
        assert_eq!(session.scene(), next.scene());
        assert_eq!(session.project_root(), next.project_root());
        assert!(untitled().save_new_project(&root).is_err());
    }
}
