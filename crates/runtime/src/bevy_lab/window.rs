//! Native window examples. Only the sample windows receive changes and input.
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    input::{keyboard::KeyboardInput, mouse::MouseButtonInput},
    prelude::*,
    render::view::screenshot::{CapturedScreenshots, Screenshot, ScreenshotCaptured},
    window::{
        CursorGrabMode, CursorIcon, CursorOptions, Monitor, MonitorSelection, PresentMode,
        PrimaryWindow, RawHandleWrapper, SystemCursorIcon, WindowCloseRequested, WindowLevel,
        WindowRef, WindowResized, WindowTheme,
    },
};

mod drag;
use drag::Drag;

#[derive(Component, Clone, Copy, PartialEq)]
enum Demo {
    Clear,
    Views,
    Scale,
    Capture,
    Transparent,
    Settings,
    Drag,
    Resize,
    Displays,
}

#[derive(Component)]
struct Pending(Demo);

#[derive(Component)]
struct Readout(Entity);

#[derive(Component, Default)]
struct LastResize(Option<Vec2>);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            open_windows,
            keyboard,
            mouse.after(keyboard),
            close_windows,
            readouts.after(keyboard).after(mouse),
        ),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "clear_color" => Demo::Clear,
        "multiple_windows" => Demo::Views,
        "scale_factor_override" => Demo::Scale,
        "screenshot" => Demo::Capture,
        "transparent_window" => Demo::Transparent,
        "window_settings" => Demo::Settings,
        "window_drag_move" => Demo::Drag,
        "window_resizing" => Demo::Resize,
        "monitor_info" => Demo::Displays,
        _ => return false,
    };
    commands.spawn((
        Pending(demo),
        Text::new("Waiting for a native window…"),
        Node {
            position_type: PositionType::Absolute,
            top: px(28),
            left: px(28),
            ..default()
        },
        ChildOf(root),
    ));
    true
}

fn open_windows(
    mut commands: Commands,
    primary: Query<(), (With<PrimaryWindow>, With<RawHandleWrapper>)>,
    mut pending: Query<(Entity, &Pending, &ChildOf, &mut Text)>,
    monitors: Query<(Entity, &Monitor)>,
) {
    if primary.is_empty() {
        return;
    }
    for (status, &Pending(demo), parent, mut text) in &mut pending {
        let root = parent.parent();
        let count = match demo {
            Demo::Displays => monitors.iter().len(),
            Demo::Views => 2,
            _ => 1,
        };
        if count == 0 {
            continue;
        }
        commands.entity(status).remove::<Pending>();
        text.0 = "Press Esc in a sample window to close it.".into();
        let mut displays = monitors.iter();
        for index in 0..count {
            let mut window = Window {
                title: "Arcana • Window lab".into(),
                resolution: (640, 400).into(),
                decorations: !matches!(demo, Demo::Transparent | Demo::Drag),
                transparent: demo == Demo::Transparent,
                ..default()
            };
            let mut clear = Color::srgb(0.045, 0.10, 0.18);
            let mut label = String::new();
            match demo {
                Demo::Clear => {
                    window.title = "Clear color • Space to change".into();
                    clear = Color::srgb(0.5, 0.5, 0.9);
                }
                Demo::Transparent => {
                    clear = Color::NONE;
                    #[cfg(any(target_os = "macos", target_os = "linux"))]
                    {
                        window.composite_alpha_mode =
                            bevy::window::CompositeAlphaMode::PreMultiplied;
                    }
                }
                Demo::Drag => window.title = "Move and resize • A / S / D".into(),
                Demo::Settings => {
                    window.title = "Arcana • Window settings".into();
                    window.resolution = (720, 450).into();
                    window.present_mode = PresentMode::AutoVsync;
                    window.window_theme = Some(WindowTheme::Dark);
                }
                Demo::Resize => window.title = "Resize • 1 / 2 / 3".into(),
                Demo::Scale => {
                    window.title = "Scale override • Up / Down / Enter".into();
                    window.resolution.set_scale_factor_override(Some(1.0));
                }
                Demo::Views => {
                    window.title = format!("Arcana • Camera {}", index + 1);
                    window.resolution = (420, 320).into();
                }
                Demo::Capture => window.title = "Space • Save PNG and preview".into(),
                Demo::Displays => {
                    let Some((entity, monitor)) = displays.next() else {
                        break;
                    };
                    window.position = WindowPosition::Centered(MonitorSelection::Entity(entity));
                    window.title = monitor
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("Display {}", index + 1));
                    label = format!(
                        "{}\n{} × {} px • {:.2}× scale",
                        window.title,
                        monitor.physical_width,
                        monitor.physical_height,
                        monitor.scale_factor,
                    );
                }
            }

            let sample = commands
                .spawn((
                    window,
                    demo,
                    Transform::default(),
                    Visibility::default(),
                    ChildOf(root),
                ))
                .id();
            if demo == Demo::Settings {
                commands.entity(sample).insert(CursorIcon::default());
            } else if demo == Demo::Drag {
                commands.entity(sample).insert(Drag::default());
            } else if demo == Demo::Resize {
                commands.entity(sample).insert(LastResize::default());
            }
            let layers = RenderLayers::none().with(32 + index);
            let angle = if index == 1 && demo == Demo::Views {
                0.75
            } else {
                0.0
            };
            commands.spawn((
                Camera2d,
                Camera {
                    clear_color: ClearColorConfig::Custom(clear),
                    ..default()
                },
                RenderTarget::Window(WindowRef::Entity(sample)),
                Transform::from_rotation(Quat::from_rotation_z(angle)),
                layers.clone(),
                ChildOf(sample),
            ));
            if matches!(
                demo,
                Demo::Views | Demo::Capture | Demo::Transparent | Demo::Settings
            ) {
                for (i, color) in [
                    Color::srgb(0.14, 0.77, 0.8),
                    Color::srgb(1.0, 0.58, 0.21),
                    Color::srgb(0.95, 0.28, 0.48),
                ]
                .into_iter()
                .enumerate()
                {
                    let x = i as f32 - 1.0;
                    commands.spawn((
                        Sprite::from_color(color, Vec2::splat(76.0)),
                        Transform::from_xyz(102.0 * x, 30.0 - 35.0 * x * x, 0.0)
                            .with_rotation(Quat::from_rotation_z(x * 0.3)),
                        layers.clone(),
                        ChildOf(sample),
                    ));
                }
            }
            if !label.is_empty()
                || matches!(demo, Demo::Drag | Demo::Resize | Demo::Scale | Demo::Settings)
            {
                let y = if demo == Demo::Settings { -100.0 } else { 0.0 };
                commands.spawn((
                    Readout(sample),
                    Text2d::new(label),
                    TextLayout::justify(Justify::Center),
                    TextFont::from_font_size(18.0),
                    Transform::from_xyz(0.0, y, 1.0),
                    layers,
                    ChildOf(sample),
                ));
            }
        }
    }
}

fn readouts(
    drags: Query<Ref<Drag>>,
    events: Option<MessageReader<WindowResized>>,
    mut sizes: Query<&mut LastResize>,
    mut windows: Query<
        (
            &Demo,
            Ref<Window>,
            &mut CursorOptions,
            Option<Ref<CursorIcon>>,
        ),
        Without<PrimaryWindow>,
    >,
    mut labels: Query<(&Readout, &mut Text2d)>,
) {
    if let Some(mut events) = events {
        for event in events.read() {
            if let Ok(mut last) = sizes.get_mut(event.window) {
                last.0 = Some(Vec2::new(event.width, event.height));
            }
        }
    }
    for (owner, mut label) in &mut labels {
        let Ok((demo, window, mut cursor, icon)) = windows.get_mut(owner.0) else {
            continue;
        };
        let last = sizes.get_mut(owner.0).ok();
        let drag = drags.get(owner.0).ok();
        if !window.is_changed()
            && !drag.as_ref().is_some_and(|drag| drag.is_changed())
            && !cursor.is_changed()
            && !icon.as_ref().is_some_and(|icon| icon.is_changed())
            && !last.as_ref().is_some_and(|last| last.is_changed())
        {
            continue;
        }
        let message = match demo {
            Demo::Drag => {
                let Some(drag) = drag else { continue };
                drag.readout(&window)
            }
            Demo::Settings => {
                if !window.focused && cursor.grab_mode != CursorGrabMode::None {
                    cursor.grab_mode = CursorGrabMode::None;
                    cursor.visible = true;
                }
                let buttons = &window.enabled_buttons;
                format!(
                    "V • {:?}   F • {:?}   T • {:?}\n\
                     1 minimize: {}   2 maximize: {}   3 close: {}\n\
                     Space • cursor {:?}   Left/right click • {:?}\nEsc • close sample",
                    window.present_mode,
                    window.window_theme.unwrap_or(WindowTheme::Dark),
                    window.window_level,
                    buttons.minimize,
                    buttons.maximize,
                    buttons.close,
                    cursor.grab_mode,
                    icon.as_deref().unwrap_or(&CursorIcon::default()),
                )
            }
            Demo::Resize | Demo::Scale => format!(
                "{:.1} × {:.1} logical\n{} × {} px • {:.2}× {}",
                window.width(),
                window.height(),
                window.physical_width(),
                window.physical_height(),
                window.scale_factor(),
                if window.resolution.scale_factor_override().is_some() {
                    "override"
                } else {
                    "native"
                },
            ),
            _ => continue,
        };
        let message = if let Some(size) = last.and_then(|last| last.0) {
            format!("{message}\nWindowResized • {:.1} × {:.1}", size.x, size.y)
        } else {
            message
        };
        if label.0 != message {
            label.0 = message;
        }
    }
}

fn setting(key: KeyCode, window: &mut Window, cursor: &mut CursorOptions) {
    match key {
        KeyCode::KeyV => {
            window.present_mode = match window.present_mode {
                PresentMode::AutoVsync => PresentMode::AutoNoVsync,
                _ => PresentMode::AutoVsync,
            };
        }
        KeyCode::Space if window.focused => {
            cursor.visible = cursor.grab_mode != CursorGrabMode::None;
            cursor.grab_mode = if cursor.visible {
                CursorGrabMode::None
            } else {
                CursorGrabMode::Locked
            };
        }
        KeyCode::KeyT => {
            window.window_level = match window.window_level {
                WindowLevel::Normal => WindowLevel::AlwaysOnTop,
                WindowLevel::AlwaysOnTop => WindowLevel::AlwaysOnBottom,
                WindowLevel::AlwaysOnBottom => WindowLevel::Normal,
            };
        }
        KeyCode::KeyF => {
            window.window_theme = Some(match window.window_theme {
                Some(WindowTheme::Dark) => WindowTheme::Light,
                _ => WindowTheme::Dark,
            });
        }
        KeyCode::Digit1 => window.enabled_buttons.minimize ^= true,
        KeyCode::Digit2 => window.enabled_buttons.maximize ^= true,
        KeyCode::Digit3 => window.enabled_buttons.close ^= true,
        _ => {}
    }
}

fn keyboard(
    mut drags: Query<&mut Drag>,
    mut commands: Commands,
    events: Option<MessageReader<KeyboardInput>>,
    mut windows: Query<(&Demo, &mut Window, &ChildOf, &mut CursorOptions), Without<PrimaryWindow>>,
    mut cameras: Query<(&ChildOf, &mut Camera), With<Camera2d>>,
    captures: Option<Res<CapturedScreenshots>>,
) {
    let Some(mut events) = events else { return };
    for key in events
        .read()
        .filter(|key| key.state.is_pressed() && !key.repeat)
    {
        let Ok((&demo, mut window, parent, mut cursor)) = windows.get_mut(key.window) else {
            continue;
        };
        match (demo, key.key_code) {
            (_, KeyCode::Escape) => {
                commands.entity(key.window).try_despawn();
            }
            (Demo::Clear, KeyCode::Space) => {
                for (owner, mut camera) in &mut cameras {
                    if owner.parent() == key.window {
                        let purple = Color::srgb(0.5, 0.0, 0.5);
                        camera.clear_color = match camera.clear_color {
                            ClearColorConfig::Custom(c) if c == purple => {
                                ClearColorConfig::Custom(Color::srgb(0.5, 0.5, 0.9))
                            }
                            _ => ClearColorConfig::Custom(purple),
                        };
                    }
                }
            }
            (Demo::Drag, code) => {
                if let Ok(mut drag) = drags.get_mut(key.window) {
                    drag.key(code);
                }
            }
            (Demo::Settings, key) => setting(key, &mut window, &mut cursor),
            (Demo::Resize, KeyCode::Digit1) => window.resolution.set(640., 360.),
            (Demo::Resize, KeyCode::Digit2) => window.resolution.set(800., 600.),
            (Demo::Resize, KeyCode::Digit3) => window.resolution.set(1920., 1080.),
            (Demo::Scale, key) => {
                let current = window.resolution.scale_factor_override();
                let next = match key {
                    KeyCode::Enter if current.is_some() => None,
                    KeyCode::Enter => Some(1.0),
                    KeyCode::ArrowUp => current.map(|scale| scale + 1.0),
                    KeyCode::ArrowDown => current.map(|scale| (scale - 1.0).max(1.0)),
                    _ => continue,
                };
                window.resolution.set_scale_factor_override(next);
            }
            (Demo::Capture, KeyCode::Space) if captures.is_some() && window.focused => {
                let root = parent.parent();
                // The renderer owns the pending request until asynchronous readback completes.
                commands.spawn(Screenshot::window(key.window)).observe(
                    move |frame: On<ScreenshotCaptured>,
                          mut commands: Commands,
                          images: Option<ResMut<Assets<Image>>>,
                          roots: Query<(), With<Node>>| {
                        let Some(mut images) = images else { return };
                        if roots.contains(root) {
                            match save_capture(&frame.image, std::path::Path::new(".")) {
                                Ok(path) => info!("Saved {}", path.display()),
                                Err(e) => warn!("Cannot save screenshot: {e}"),
                            }
                            let preview = images.add(frame.image.clone());
                            commands.entity(root).try_insert(ImageNode::new(preview));
                        }
                    },
                );
            }
            _ => {}
        }
    }
}

fn save_capture(image: &Image, dir: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    use std::io::{Error, ErrorKind, Write};
    let mut png = std::io::Cursor::new(Vec::new());
    image.clone().try_into_dynamic().map_err(Error::other)?
        .write_to(&mut png, image::ImageFormat::Png).map_err(Error::other)?;
    for i in 0..10_000 {
        let path = dir.join(format!("screenshot-{i}.png"));
        match std::fs::File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(png.get_ref())?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(Error::new(ErrorKind::AlreadyExists, "screenshot slots full"))
}

#[test]
fn captures_preserve_previous_files_and_encode_real_pixels() {
    let dir = std::env::temp_dir().join(format!("arcana-screenshot-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let a = save_capture(&Image::default(), &dir).unwrap();
    let original = std::fs::read(&a).unwrap();
    let mut image = Image::default();
    image.data.as_mut().unwrap()[0] = 47;
    let b = save_capture(&image, &dir).unwrap();
    assert_ne!(a, b);
    assert_eq!(std::fs::read(&a).unwrap(), original);
    assert_eq!(image::open(&b).unwrap().into_rgba8().get_pixel(0, 0)[0], 47);
    for path in [a,b] { std::fs::remove_file(path).unwrap(); }
    std::fs::remove_dir(dir).unwrap();
}

fn mouse(
    events: Option<MessageReader<MouseButtonInput>>,
    mut drags: Query<&mut Drag>,
    mut windows: Query<(&Demo, &mut Window, Option<&mut CursorIcon>), Without<PrimaryWindow>>,
) {
    let Some(mut events) = events else { return };
    for click in events.read().filter(|e| e.state.is_pressed()) {
        let Ok((&demo, mut window, icon)) = windows.get_mut(click.window) else {
            continue;
        };
        if demo == Demo::Settings {
            let Some(mut icon) = icon else { continue };
            use SystemCursorIcon::{Crosshair, Pointer, Text, Wait};
            let icons = [SystemCursorIcon::Default, Pointer, Wait, Text, Crosshair];
            let index = icons
                .iter()
                .position(|&i| *icon == CursorIcon::System(i))
                .unwrap_or(0);
            let next = match click.button {
                MouseButton::Left => (index + 1) % icons.len(),
                MouseButton::Right => (index + icons.len() - 1) % icons.len(),
                _ => continue,
            };
            *icon = CursorIcon::System(icons[next]);
            continue;
        }
        if demo == Demo::Drag && click.button == MouseButton::Left {
            if let Ok(mut drag) = drags.get_mut(click.window) {
                drag.press(&mut window);
            }
        }
    }
}

// Studio handles primary-window close itself, whereas Player uses Bevy's window plugin.
fn close_windows(
    mut commands: Commands,
    events: Option<MessageReader<WindowCloseRequested>>,
    samples: Query<Entity, (With<Demo>, Without<PrimaryWindow>)>,
    primary: Query<(), With<PrimaryWindow>>,
) {
    if primary.is_empty() {
        for sample in &samples {
            commands.entity(sample).try_despawn();
        }
    }
    if let Some(mut events) = events {
        for event in events.read() {
            if samples.contains(event.window) {
                commands.entity(event.window).try_despawn();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::{keyboard::Key, ButtonState};

    fn press(app: &mut App, window: Entity, key_code: KeyCode) {
        app.world_mut().write_message(KeyboardInput {
            window,
            key_code,
            logical_key: Key::Space,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
        });
    }

    #[test]
    fn drag_uses_sample_keys_and_reports_backend_geometry_separately() {
        use bevy::math::CompassOctant::*;

        let mut app = App::new();
        app.add_message::<KeyboardInput>()
            .add_message::<MouseButtonInput>()
            .add_systems(Update, (keyboard, mouse, readouts).chain());
        let world = app.world_mut();
        let host = world.spawn((PrimaryWindow, Window::default())).id();
        let sample = world
            .spawn((Demo::Drag, Drag::default(), Window::default(), ChildOf(host)))
            .id();
        let label = world.spawn((Readout(sample), Text2d::default())).id();
        let click = |app: &mut App, window| {
            app.world_mut().write_message(MouseButtonInput {
                window,
                button: MouseButton::Left,
                state: ButtonState::Pressed,
            });
            app.update();
            let mut window = app.world_mut().get_mut::<Window>(window).unwrap();
            (
                window.internal.take_move_request(),
                window.internal.take_resize_request(),
            )
        };
        press(&mut app, host, KeyCode::KeyA);
        assert_eq!(click(&mut app, host), (false, None));
        assert_eq!(click(&mut app, sample), (true, None));
        app.world_mut()
            .get_mut::<Window>(sample)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(2., 100.)));
        assert_eq!(click(&mut app, sample), (false, Some(West)));
        press(&mut app, sample, KeyCode::KeyA);
        assert_eq!(click(&mut app, sample), (false, Some(NorthWest)));
        press(&mut app, sample, KeyCode::KeyD);
        assert_eq!(click(&mut app, sample), (false, Some(North)));
        press(&mut app, sample, KeyCode::KeyS);
        assert_eq!(click(&mut app, sample), (false, Some(NorthWest)));

        let mut window = app.world_mut().get_mut::<Window>(sample).unwrap();
        window.position = WindowPosition::At(IVec2::new(-34, 50));
        window.resolution.set_physical_resolution(590, 325);
        app.update();
        let result = &app.world().get::<Text2d>(label).unwrap().0;
        assert!(result.contains("Last request: Resize NorthWest"));
        assert!(result.contains("Position: -34, 50"));
        assert!(result.contains("Size: 590 × 325 px"));
        press(&mut app, sample, KeyCode::KeyA);
        assert_eq!(click(&mut app, sample), (false, None));
        press(&mut app, sample, KeyCode::KeyA);
        assert_eq!(click(&mut app, sample), (false, Some(West)));
    }

    #[test]
    fn scale_keys_step_by_one_only_while_overridden() {
        let mut app = App::new();
        app.add_message::<KeyboardInput>().add_systems(Update, keyboard);
        let world = app.world_mut();
        let host = world.spawn((PrimaryWindow, Window::default())).id();
        let sample = world
            .spawn((Demo::Scale, Window::default(), ChildOf(host)))
            .id();
        press(&mut app, host, KeyCode::Enter);
        for (key, expected) in [
            (KeyCode::ArrowUp, None),
            (KeyCode::Enter, Some(1.)),
            (KeyCode::ArrowDown, Some(1.)),
            (KeyCode::ArrowUp, Some(2.)),
            (KeyCode::ArrowDown, Some(1.)),
            (KeyCode::Enter, None),
            (KeyCode::ArrowDown, None),
        ] {
            press(&mut app, sample, key);
            app.update();
            let window = app.world().get::<Window>(sample).unwrap();
            assert_eq!(window.resolution.scale_factor_override(), expected);
        }
        let host = app.world().get::<Window>(host).unwrap();
        assert_eq!(host.resolution.scale_factor_override(), None);
    }

    #[test]
    fn settings_are_scoped_and_focus_loss_releases_the_cursor() {
        let mut app = App::new();
        app.add_message::<KeyboardInput>()
            .add_message::<MouseButtonInput>()
            .add_systems(Update, (keyboard, mouse, readouts).chain());
        let world = app.world_mut();
        let host = world.spawn((PrimaryWindow, Window::default())).id();
        let sample = world
            .spawn((
                Demo::Settings,
                Window {
                    focused: true,
                    window_theme: Some(WindowTheme::Dark),
                    ..default()
                },
                CursorIcon::default(),
                ChildOf(host),
            ))
            .id();
        world.spawn((Readout(sample), Text2d::default()));
        press(&mut app, host, KeyCode::KeyT);
        for key in [
            KeyCode::Space,
            KeyCode::KeyF,
            KeyCode::KeyT,
            KeyCode::Digit3,
        ] {
            press(&mut app, sample, key);
        }
        app.world_mut().write_message(MouseButtonInput {
            window: sample,
            button: MouseButton::Right,
            state: ButtonState::Pressed,
        });
        app.update();
        let world = app.world();
        let window = world.get::<Window>(sample).unwrap();
        assert_eq!(window.window_theme, Some(WindowTheme::Light));
        assert_eq!(window.window_level, WindowLevel::AlwaysOnTop);
        assert!(!window.enabled_buttons.close);
        assert_eq!(
            world.get::<Window>(host).unwrap().window_level,
            WindowLevel::Normal
        );
        assert_eq!(
            world.get::<CursorIcon>(sample),
            Some(&CursorIcon::System(SystemCursorIcon::Crosshair))
        );
        assert!(!world.get::<CursorOptions>(sample).unwrap().visible);
        app.world_mut().get_mut::<Window>(sample).unwrap().focused = false;
        app.update();
        let cursor = app.world().get::<CursorOptions>(sample).unwrap();
        assert!(cursor.visible);
        assert_eq!(cursor.grab_mode, CursorGrabMode::None);
    }

    #[test]
    fn resize_reports_the_last_logical_size_for_this_window() {
        let mut app = App::new();
        app.add_message::<KeyboardInput>()
            .add_message::<WindowResized>()
            .add_systems(Update, (keyboard, readouts).chain());
        let world = app.world_mut();
        let host = world.spawn((PrimaryWindow, Window::default())).id();
        let sample = world
            .spawn((
                Window::default(),
                Demo::Resize,
                LastResize::default(),
                ChildOf(host),
            ))
            .id();
        let label = world.spawn((Readout(sample), Text2d::default())).id();
        press(&mut app, sample, KeyCode::Digit3);
        app.update();
        assert_eq!(
            app.world().get::<Window>(sample).unwrap().size(),
            Vec2::new(1920., 1080.)
        );
        for (window, width) in [(sample, 320.), (sample, 468.5), (host, 800.)] {
            app.world_mut().write_message(WindowResized {
                window,
                width,
                height: 240.,
            });
        }
        app.update();
        assert!(app
            .world()
            .get::<Text2d>(label)
            .unwrap()
            .0
            .contains("468.5 × 240.0"));
    }
}
