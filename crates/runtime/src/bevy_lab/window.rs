//! Native window examples. Only the sample windows receive changes and input.
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    input::{keyboard::KeyboardInput, mouse::MouseButtonInput},
    math::CompassOctant,
    prelude::*,
    render::view::screenshot::{CapturedScreenshots, Screenshot, ScreenshotCaptured},
    window::{
        Monitor, MonitorSelection, PresentMode, PrimaryWindow, RawHandleWrapper,
        WindowCloseRequested, WindowRef,
    },
};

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

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (open_windows, keyboard, drag, close_windows, readouts),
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
                Demo::Drag => {
                    label = "Drag inside to move\nDrag edges to resize • Esc closes".into();
                }
                Demo::Settings => {
                    window.title = "Arcana • Present mode".into();
                    window.resolution = (720, 450).into();
                    window.present_mode = PresentMode::AutoVsync;
                }
                Demo::Resize => window.title = "Resize • 1 / 2 / 3".into(),
                Demo::Scale => {
                    window.title = "Scale override • Up / Down / Enter".into();
                    window.resolution.set_scale_factor_override(Some(1.5));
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
            if !label.is_empty() || matches!(demo, Demo::Resize | Demo::Scale | Demo::Settings) {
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
    windows: Query<(&Demo, &Window), Changed<Window>>,
    mut labels: Query<(&Readout, &mut Text2d)>,
) {
    for (owner, mut label) in &mut labels {
        let Ok((demo, window)) = windows.get(owner.0) else {
            continue;
        };
        let message = match demo {
            Demo::Settings => format!("V • {:?}", window.present_mode),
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
        if label.0 != message {
            label.0 = message;
        }
    }
}

fn keyboard(
    mut commands: Commands,
    events: Option<MessageReader<KeyboardInput>>,
    mut windows: Query<(&Demo, &mut Window, &ChildOf), Without<PrimaryWindow>>,
    mut cameras: Query<(&ChildOf, &mut Camera), With<Camera2d>>,
    captures: Option<Res<CapturedScreenshots>>,
) {
    let Some(mut events) = events else { return };
    for key in events
        .read()
        .filter(|key| key.state.is_pressed() && !key.repeat)
    {
        let Ok((&demo, mut window, parent)) = windows.get_mut(key.window) else {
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
            (Demo::Settings, KeyCode::KeyV) => {
                window.present_mode = match window.present_mode {
                    PresentMode::AutoVsync => PresentMode::AutoNoVsync,
                    _ => PresentMode::AutoVsync,
                };
            }
            (Demo::Resize, KeyCode::Digit1) => window.resolution.set(640., 360.),
            (Demo::Resize, KeyCode::Digit2) => window.resolution.set(800., 600.),
            (Demo::Resize, KeyCode::Digit3) => window.resolution.set(480., 480.),
            (Demo::Scale, key) => {
                let current = window.resolution.scale_factor_override();
                let scale = window.scale_factor();
                let next = match key {
                    KeyCode::Enter if current.is_some() => None,
                    KeyCode::Enter => Some(1.5),
                    KeyCode::ArrowUp => Some((scale + 0.25).min(3.0)),
                    KeyCode::ArrowDown => Some((scale - 0.25).max(1.0)),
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

fn drag(
    events: Option<MessageReader<MouseButtonInput>>,
    mut windows: Query<(&Demo, &mut Window), Without<PrimaryWindow>>,
) {
    use CompassOctant::*;
    let Some(mut events) = events else { return };
    for click in events
        .read()
        .filter(|e| e.button == MouseButton::Left && e.state.is_pressed())
    {
        let Ok((&Demo::Drag, mut window)) = windows.get_mut(click.window) else {
            continue;
        };
        let Some(p) = window.cursor_position() else {
            continue;
        };
        let edge = |distance: f32, extent: f32| {
            if distance < 16.0 {
                -1
            } else if distance > extent - 16.0 {
                1
            } else {
                0
            }
        };
        let direction = match (edge(p.x, window.width()), edge(p.y, window.height())) {
            (-1, -1) => NorthWest,
            (0, -1) => North,
            (1, -1) => NorthEast,
            (-1, 0) => West,
            (1, 0) => East,
            (-1, 1) => SouthWest,
            (0, 1) => South,
            (1, 1) => SouthEast,
            _ => {
                window.start_drag_move();
                continue;
            }
        };
        window.start_drag_resize(direction);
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
