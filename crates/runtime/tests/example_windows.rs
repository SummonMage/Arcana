//! Native Window examples. Run with `--ignored --test-threads=1` on Linux with
//! Xvfb and a Vulkan driver (e.g. lavapipe). Some probes also need xdotool
//! or Python 3 and libXfixes. Never target the caller's display.
#![cfg(target_os = "linux")]

use bevy::{
    camera::RenderTarget,
    diagnostic::FrameCount,
    ecs::system::NonSendMarker,
    image::{CompressedImageFormats, ImageSampler, ImageType},
    prelude::*,
    render::{
        render_resource::TextureFormat,
        view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured},
        RenderPlugin,
    },
    window::{
        CursorIcon, CustomCursor, CustomCursorImage, Monitor, PrimaryMonitor,
        PrimaryWindow, WindowRef, WindowResized,
    },
    winit::{
        EventLoopProxyWrapper, UpdateMode, WinitMonitors, WinitPlugin, WinitSettings, WinitUserEvent,
        WINIT_WINDOWS,
    },
};
use std::{
    env, fs,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Server(Child);
const CHILD: &str = "ARCANA_WINDOW_TEST_DISPLAY";

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// Winit permits only one event loop per process. Re-run exactly the requested
// test in a child with a fresh X server, also isolating Bevy's global plugins.
fn native(name: &str, window: Window, configure: impl FnOnce(&mut App)) {
    if let Ok(display) = env::var(CHILD) {
        assert_eq!(env::var("DISPLAY").unwrap(), display);
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(window),
                    ..default()
                })
                .set(WinitPlugin {
                    run_on_any_thread: true,
                    ..default()
                })
                .set(RenderPlugin {
                    synchronous_pipeline_compilation: true,
                    ..default()
                })
                .disable::<bevy::audio::AudioPlugin>()
                .disable::<bevy::gilrs::GilrsPlugin>(),
        );
        configure(&mut app);
        assert_eq!(app.run(), AppExit::Success);
        return;
    }

    let mut server = Server(
        Command::new("Xvfb")
            .args([
                "-displayfd", "1", "-screen", "0", "1024x768x24", "-nolisten", "tcp",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start private Xvfb"),
    );
    let mut number = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut number)
        .unwrap();
    let display = format!(":{}", number.trim().parse::<u16>().unwrap());
    let mut child = Command::new("timeout");
    // A headless GPU may support offscreen rendering but not presentation
    // to Xvfb. Override the ICD only in the private window process.
    if let Some(icd) = env::var_os("ARCANA_XVFB_ICD") {
        child.env("VK_DRIVER_FILES", icd).env_remove("VK_ICD_FILENAMES");
    }
    let status = child
        .arg("60s")
        .arg(env::current_exe().unwrap())
        .args(["--ignored", "--exact", name, "--nocapture"])
        .env(CHILD, &display)
        .env("DISPLAY", &display)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("XAUTHORITY")
        .env("WINIT_X11_SCALE_FACTOR", "1")
        .env("WGPU_BACKEND", "vulkan")
        .status()
        .unwrap();
    assert!(status.success(), "{name} on {display}: {status}");
}

fn window() -> Window {
    Window {
        title: "Arcana window probe".into(),
        resolution: (320, 180).into(),
        ..default()
    }
}

fn xdotool(args: &[&str]) -> String {
    let output = Command::new("xdotool")
        .args(["search", "--name", "^Arcana window probe$"])
        .args(args)
        .output()
        .expect("run xdotool on the private X server");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn inspect(entity: Entity, check: impl FnOnce(&winit::window::Window)) {
    WINIT_WINDOWS.with_borrow(|windows| check(windows.get_window(entity).unwrap()));
}

fn pixel(image: &Image, x: u32, y: u32, expected: [u8; 4]) {
    let actual = image.get_color_at(x, y).unwrap().to_srgba().to_u8_array();
    assert!(
        actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 3),
        "pixel ({x}, {y}) was {actual:?}, expected {expected:?}"
    );
}

#[test]
#[ignore = "needs Xvfb and Vulkan"]
fn clear_color() {
    native("clear_color", window(), |app| {
        app.insert_resource(ClearColor(Color::srgb(0.5, 0.5, 0.9)))
            .add_systems(Startup, |mut commands: Commands| {
                commands.spawn(Camera2d);
            })
            .add_systems(
                Update,
                |frame: Res<FrameCount>, mut primary: Single<&mut Window>, mut commands: Commands| {
                    if frame.0 == 3 {
                        primary.resolution.set(401.0, 229.0);
                    } else if frame.0 == 10 {
                        commands.spawn(Screenshot::primary_window()).observe(
                            |shot: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                                assert_eq!(shot.image.size(), UVec2::new(401, 229));
                                for (x, y) in [(0, 0), (400, 0), (0, 228), (400, 228), (200, 114)] {
                                    pixel(&shot.image, x, y, [128, 128, 230, 255]);
                                }
                                exit.write(AppExit::Success);
                            },
                        );
                    }
                },
            );
    });
}

#[test]
#[ignore = "needs Xvfb and Vulkan"]
fn screenshot() {
    let path = env::temp_dir().join(format!("arcana-screenshot-{}.png", std::process::id()));
    let output = path.clone();
    native("screenshot", window(), move |app| {
        assert!(!output.exists());
        app.insert_resource(ClearColor(Color::BLACK))
            .add_systems(Startup, |mut commands: Commands| {
                commands.spawn(Camera2d);
                commands.spawn(Sprite::from_color(Color::WHITE, Vec2::splat(80.0)));
            })
            .add_systems(Update, move |frame: Res<FrameCount>, mut commands: Commands| {
                if frame.0 == 20 {
                    commands
                        .spawn(Screenshot::primary_window())
                        .observe(save_to_disk(output.clone()))
                        .observe(|_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                            exit.write(AppExit::Success);
                        });
                }
            });
    });
    if env::var_os(CHILD).is_some() {
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        let image = Image::from_buffer(
            &bytes,
            ImageType::Extension("png"),
            CompressedImageFormats::NONE,
            true,
            ImageSampler::default(),
            default(),
        )
        .unwrap();
        assert_eq!(image.size(), UVec2::new(320, 180));
        pixel(&image, 0, 0, [0, 0, 0, 255]);
        pixel(&image, 160, 90, [255; 4]);
    }
}

#[test]
#[ignore = "needs Xvfb and Vulkan"]
fn transparent_window() {
    let widget = Window {
        transparent: true,
        decorations: false,
        ..window()
    };
    native("transparent_window", widget, |app| {
        app.insert_resource(ClearColor(Color::NONE))
            .add_systems(Startup, |mut commands: Commands| {
                commands.spawn(Camera2d);
                commands.spawn(Sprite::from_color(Color::WHITE, Vec2::splat(80.0)));
            })
            .add_systems(Update, |frame: Res<FrameCount>, mut commands: Commands| {
                if frame.0 == 20 {
                    commands.spawn(Screenshot::primary_window()).observe(
                        |shot: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                            // Check the rendered alpha, not desktop compositing (no WM).
                            pixel(&shot.image, 0, 0, [0; 4]);
                            pixel(&shot.image, 160, 90, [255; 4]);
                            exit.write(AppExit::Success);
                        },
                    );
                }
            });
    });
}

#[test]
#[ignore = "needs Xvfb and Vulkan"]
fn multiple_windows() {
    native("multiple_windows", window(), |app| {
        app.insert_resource(ClearColor(Color::BLACK))
            .add_systems(Startup, |mut commands: Commands| {
                let second = commands.spawn(Window {
                    title: "Second window".into(),
                    ..window()
                }).id();
                commands.spawn(Camera2d);
                commands.spawn((
                    Camera2d,
                    Transform::from_xyz(400.0, 0.0, 0.0),
                    RenderTarget::Window(WindowRef::Entity(second)),
                ));
                for (x, color) in [(0.0, Color::srgb(1., 0., 0.)), (400.0, Color::srgb(0., 1., 0.))] {
                    commands.spawn((
                        Sprite::from_color(color, Vec2::splat(80.0)),
                        Transform::from_xyz(x, 0.0, 0.0),
                    ));
                }
            })
            .add_systems(Update, |frame: Res<FrameCount>, mut second: Single<(Entity, &mut Window), Without<PrimaryWindow>>, mut commands: Commands, _: NonSendMarker| {
                if frame.0 == 8 {
                    second.1.position.set(IVec2::new(450, 240));
                } else if frame.0 == 20 {
                    let target = second.0;
                    inspect(target, |w| {
                        let pos = w.outer_position().unwrap();
                        assert_eq!((pos.x, pos.y), (450, 240));
                    });
                    commands.spawn(Screenshot::primary_window()).observe(
                        move |shot: On<ScreenshotCaptured>, mut commands: Commands| {
                            pixel(&shot.image, 160, 90, [255, 0, 0, 255]);
                            commands.spawn(Screenshot::window(target)).observe(
                                |shot: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                                    pixel(&shot.image, 160, 90, [0, 255, 0, 255]);
                                    exit.write(AppExit::Success);
                                },
                            );
                        },
                    );
                }
            });
    });
}

#[test]
#[ignore = "needs Xvfb and Vulkan"]
fn monitor_info() {
    native("monitor_info", window(), |app| {
        app.add_systems(Startup, |mut commands: Commands| {
            commands.spawn(Camera2d);
            commands.spawn(Text::new(""));
        });
        app.add_systems(Update, |primary: Single<(Entity, &Monitor), With<PrimaryMonitor>>,
                                 monitors: Res<WinitMonitors>,
                                 mut label: Single<(&mut Text, &ComputedNode)>,
                                 mut exit: MessageWriter<AppExit>| {
            let (id, info) = *primary;
            let native = monitors.find_entity(id).unwrap();
            assert_eq!((info.physical_width, info.physical_height), (1024, 768));
            assert_eq!(info.name, native.name());
            assert_eq!(info.scale_factor, native.scale_factor());
            assert_eq!(info.refresh_rate_millihertz, native.refresh_rate_millihertz());
            assert_eq!(info.video_modes.len(), native.video_modes().count());
            assert!(info.video_modes.iter().any(|mode| mode.physical_size == UVec2::new(1024, 768)));
            if label.0.0.is_empty() {
                label.0.0 = format!("{}x{} @ {}x", info.physical_width, info.physical_height, info.scale_factor);
            } else if label.1.size().min_element() > 0.0 {
                assert_eq!(label.0.0, "1024x768 @ 1x");
                exit.write(AppExit::Success);
            }
        });
    });
}

#[test]
#[ignore = "needs Xvfb, Vulkan and xdotool"]
fn window_resizing() {
    native("window_resizing", window(), |app| {
        app.add_systems(Startup, |mut commands: Commands| {
            commands.spawn(Camera2d);
            commands.spawn(Text::new(""));
        });
        app.add_systems(PreUpdate, |mut events: MessageReader<WindowResized>, mut label: Single<&mut Text>| {
            for event in events.read() {
                label.0 = format!("{} x {}", event.width, event.height);
            }
        });
        app.add_systems(Update, |mut primary: Single<(Entity, &mut Window)>,
                                 _: NonSendMarker,
                                 label: Single<&Text>,
                                 mut resized: MessageReader<WindowResized>,
                                 mut stage: Local<usize>, mut exit: MessageWriter<AppExit>| {
            let (id, ref mut window) = *primary;
            let sizes = [Vec2::new(800.0, 600.0), Vec2::new(640.0, 360.0)];
            if *stage > 0 {
                let expected = sizes[*stage - 1];
                if !resized.read().any(|e| e.window == id && Vec2::new(e.width, e.height) == expected) {
                    return;
                }
                assert_eq!(window.size(), expected);
                assert_eq!(label.0, format!("{} x {}", expected.x, expected.y));
                inspect(id, |w| assert_eq!(<[u32; 2]>::from(w.inner_size()), expected.as_uvec2().to_array()));
            }
            if *stage == 0 {
                xdotool(&["windowsize", "%1", "800", "600"]);
                *stage = 1;
            } else if *stage == 1 {
                window.resolution.set(sizes[1].x, sizes[1].y);
                *stage = 2;
            } else {
                exit.write(AppExit::Success);
            }
        });
    });
}

#[test]
#[ignore = "needs Xvfb and Vulkan"]
fn window_settings() {
    native("window_settings", Window {visible: false, ..window()}, |app| {
        app.add_systems(Update, |frame: Res<FrameCount>, mut primary: Single<(Entity, &mut Window)>,
                                 _: NonSendMarker,
                                 mut exit: MessageWriter<AppExit>| {
            let (id, ref mut window) = *primary;
            if frame.0 == 3 {
                inspect(id, |w| assert_eq!(w.is_visible(), Some(false)));
                window.visible = true;
                window.decorations = false;
                window.resizable = false;
            } else if frame.0 == 6 {
                inspect(id, |w| {
                    assert_eq!(w.is_visible(), Some(true));
                    assert!(!w.is_decorated());
                    assert!(!w.is_resizable());
                });
                exit.write(AppExit::Success);
            }
        });
    });
}

#[test]
#[ignore = "needs Xvfb and Vulkan"]
fn scale_factor_override() {
    native("scale_factor_override", window(), |app| {
        app.add_systems(Update, |frame: Res<FrameCount>, mut primary: Single<(Entity, &mut Window)>,
                                 _: NonSendMarker,
                                 mut exit: MessageWriter<AppExit>| {
            let (id, ref mut window) = *primary;
            match frame.0 {
                2 => window.resolution.set_scale_factor_override(Some(2.0)),
                5 => {
                    assert_eq!(window.size(), Vec2::new(160.0, 90.0));
                    inspect(id, |w| assert_eq!(<[u32; 2]>::from(w.inner_size()), [320, 180]));
                    window.resolution.set_scale_factor_override(None);
                }
                8 => {
                    assert_eq!(window.size(), Vec2::new(320.0, 180.0));
                    assert_eq!(window.scale_factor(), window.resolution.base_scale_factor());
                    exit.write(AppExit::Success);
                }
                _ => {}
            }
        });
    });
}

#[test]
#[ignore = "needs Xvfb and Vulkan"]
fn low_power() {
    native("low_power", window(), |app| {
        app.insert_resource(WinitSettings::continuous()).add_systems(
            Update,
            |frame: Res<FrameCount>,
             mut settings: ResMut<WinitSettings>,
             proxy: Res<EventLoopProxyWrapper>,
             mut start: Local<Option<Instant>>,
             mut exit: MessageWriter<AppExit>| {
                if frame.0 == 8 {
                    let mode = UpdateMode::reactive_low_power(Duration::from_secs(15));
                    *settings = WinitSettings { focused_mode: mode, unfocused_mode: mode };
                    *start = Some(Instant::now());
                    let proxy = (**proxy).clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(750));
                        proxy.send_event(WinitUserEvent::WakeUp).unwrap();
                    });
                } else if let Some(start) = *start {
                    // Allow a trailing redraw when switching modes, but no busy loop.
                    assert!(frame.0 <= 12, "unexpected redraws: {}", frame.0);
                    if start.elapsed() >= Duration::from_millis(750) {
                        assert!(start.elapsed() < Duration::from_secs(5), "missed wakeup");
                        exit.write(AppExit::Success);
                    }
                }
            },
        );
    });
}

#[test]
#[ignore = "needs Xvfb, Vulkan, Python 3 and libXfixes"]
fn custom_cursor_image() {
    native("custom_cursor_image", window(), |app| {
        app.add_systems(Startup, |mut commands: Commands, mut primary: Single<(Entity, &mut Window)>, mut images: ResMut<Assets<Image>>| {
            let mut image = Image::new_target_texture(16, 16, TextureFormat::Rgba8UnormSrgb, None);
            image.set_color_at(0, 0, Color::WHITE).unwrap();
            let cursor = CustomCursorImage {
                handle: images.add(image),
                flip_x: true,
                hotspot: (3, 5),
                ..default()
            };
            commands.entity(primary.0).insert(CursorIcon::Custom(CustomCursor::Image(cursor)));
            primary.1.set_cursor_position(Some(Vec2::new(50.0, 50.0)));
        }).add_systems(Update, |frame: Res<FrameCount>, mut exit: MessageWriter<AppExit>| {
            if frame.0 == 10 {
                // XFixes observes the cursor actually installed by winit, not
                // merely the CustomCursorImage we put in the ECS.
                let output = Command::new("python3").args(["-c", r#"
import ctypes as c
class Cursor(c.Structure):
    _fields_ = [('x', c.c_short), ('y', c.c_short), ('w', c.c_ushort), ('h', c.c_ushort),
                ('hot_x', c.c_ushort), ('hot_y', c.c_ushort), ('serial', c.c_ulong),
                ('pixels', c.POINTER(c.c_ulong))]
x11 = c.CDLL('libX11.so.6')
x11.XOpenDisplay.restype = c.c_void_p
fixes = c.CDLL('libXfixes.so.3')
fixes.XFixesGetCursorImage.restype = c.POINTER(Cursor)
cursor = fixes.XFixesGetCursorImage(c.c_void_p(x11.XOpenDisplay(None))).contents
# Horizontal reflection transforms the hotspot as well as the pixels.
# sRGB round-tripping can turn white into 254 before X11 premultiplication.
assert (cursor.w, cursor.h, cursor.hot_x, cursor.hot_y) == (16, 16, 15 - 3, 5)
assert cursor.pixels[0] == 0
white = cursor.pixels[15]
assert (white >> 24) & 255 == 255
assert all((white >> shift) & 255 >= 254 for shift in (0, 8, 16))
"#]).output().unwrap();
                assert!(output.status.success(), "{output:?}");
                exit.write(AppExit::Success);
            }
        });
    });
}
