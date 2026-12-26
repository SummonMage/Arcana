//! Native sample windows. Deadlines gate only the sample's work, never the app runner.
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    prelude::*,
    window::{
        CursorOptions, MonitorSelection, PrimaryWindow, RawHandleWrapper, RequestRedraw,
        WindowEvent, WindowLevel, WindowPosition, WindowRef,
    },
    winit::{EventLoopProxyWrapper, UpdateMode, WinitSettings, WinitUserEvent},
};

#[derive(Clone, Copy, PartialEq)]
enum Demo {
    Framepace,
    LowPower,
    Fallthrough,
}

#[derive(Component)]
struct Pending(Demo);

#[derive(Component)]
struct Sample {
    demo: Demo,
    front: Entity,
    back: Option<Entity>,
}

#[derive(Component)]
struct Clicks(u32);

#[derive(Component)]
struct Readout(Entity);

#[derive(Clone, Copy, Debug, PartialEq)]
enum PowerMode {
    Adaptive,
    Desktop,
    RequestRedraw,
    WakeUp,
    Game,
}

impl PowerMode {
    fn next(self) -> Self {
        match self {
            Self::Adaptive => Self::Desktop,
            Self::Desktop => Self::RequestRedraw,
            Self::RequestRedraw => Self::WakeUp,
            Self::WakeUp => Self::Game,
            Self::Game => Self::Adaptive,
        }
    }
}

#[derive(Component)]
struct Meter {
    hz: u32,
    mode: PowerMode,
    active_until: f64,
    next: f64,
    previous: Option<f64>,
    ticks: u64,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (open, input, tick, clicks).chain());
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "framepace" => Demo::Framepace,
        "low_power" => Demo::LowPower,
        "window_fallthrough" => Demo::Fallthrough,
        _ => return false,
    };
    commands.spawn((
        Pending(demo),
        Transform::default(),
        Visibility::default(),
        ChildOf(root),
    ));
    true
}

fn open(
    mut commands: Commands,
    primary: Query<(), (With<PrimaryWindow>, With<RawHandleWrapper>)>,
    pending: Query<(Entity, &Pending)>,
    time: Res<Time<Real>>,
) {
    if primary.is_empty() {
        return;
    }
    for (group, &Pending(demo)) in &pending {
        let back = (demo == Demo::Fallthrough)
            .then(|| window(&mut commands, group, "Click target", false, 41, -135.0));
        let title = match demo {
            Demo::Framepace => "Frame pacing • 1 / 2 / 3",
            Demo::LowPower => "Low power • Space cycles modes",
            Demo::Fallthrough => "Click-through • P to toggle",
        };
        let front = window(&mut commands, group, title, back.is_some(), 40, 0.0);
        if let Some(back) = back {
            commands.entity(front).insert(Clicks(0));
            commands.entity(back).insert(Clicks(0));
        } else {
            let now = time.elapsed_secs_f64();
            commands.entity(front).insert(Meter {
                hz: 30,
                mode: PowerMode::Adaptive,
                active_until: now + 2.0,
                next: now,
                previous: None,
                ticks: 0,
            });
        }
        commands
            .entity(group)
            .remove::<Pending>()
            .insert(Sample { demo, front, back });
    }
}

fn window(
    commands: &mut Commands,
    group: Entity,
    title: &str,
    overlay: bool,
    layer: usize,
    y: f32,
) -> Entity {
    let window = Window {
        title: format!("Arcana • {title}"),
        position: WindowPosition::Centered(MonitorSelection::Primary),
        resolution: if overlay { (440, 180) } else { (580, 360) }.into(),
        transparent: overlay,
        #[cfg(target_os = "linux")]
        composite_alpha_mode: if overlay {
            bevy::window::CompositeAlphaMode::PreMultiplied
        } else {
            default()
        },
        #[cfg(target_os = "macos")]
        composite_alpha_mode: if overlay {
            bevy::window::CompositeAlphaMode::PostMultiplied
        } else {
            default()
        },
        ..default()
    };
    let entity = commands
        .spawn((
            window,
            Transform::default(),
            Visibility::default(),
            ChildOf(group),
        ))
        .id();
    let layers = RenderLayers::none().with(layer);
    let clear = if overlay {
        Color::srgba(0.04, 0.4, 0.45, 0.75)
    } else {
        Color::srgb(0.045, 0.10, 0.18)
    };
    commands.spawn((
        Camera2d,
        Camera {
            clear_color: ClearColorConfig::Custom(clear),
            ..default()
        },
        RenderTarget::Window(WindowRef::Entity(entity)),
        layers.clone(),
        ChildOf(entity),
    ));
    let readout = commands
        .spawn((
            Text2d::new(""),
            TextLayout::justify(Justify::Center),
            TextFont::from_font_size(18.0),
            Transform::from_xyz(0.0, y, 1.0),
            layers,
            ChildOf(entity),
        ))
        .id();
    commands.entity(entity).insert(Readout(readout));
    entity
}

fn input(
    mut commands: Commands,
    time: Res<Time<Real>>,
    events: Option<MessageReader<WindowEvent>>,
    primary: Query<(), With<PrimaryWindow>>,
    samples: Query<(Entity, &Sample)>,
    mut windows: Query<(&ChildOf, Option<&mut Clicks>, Option<&mut Meter>), With<Readout>>,
    mut overlays: Query<&mut CursorOptions, (With<Clicks>, Without<PrimaryWindow>)>,
) {
    if primary.is_empty() {
        for (group, _) in &samples {
            commands.entity(group).try_despawn();
        }
        return;
    }
    let Some(mut events) = events else { return };
    let now = time.elapsed_secs_f64();
    for event in events.read() {
        let source = match event {
            WindowEvent::WindowCloseRequested(e) => e.window,
            WindowEvent::KeyboardInput(e) if e.state.is_pressed() && !e.repeat => e.window,
            WindowEvent::MouseButtonInput(e) if e.state.is_pressed() => e.window,
            WindowEvent::CursorMoved(e) => e.window,
            WindowEvent::CursorEntered(e) => e.window,
            WindowEvent::CursorLeft(e) => e.window,
            WindowEvent::WindowFocused(e) => e.window,
            WindowEvent::WindowMoved(e) => e.window,
            WindowEvent::WindowResized(e) => e.window,
            WindowEvent::MouseWheel(e) => e.window,
            WindowEvent::TouchInput(e) => e.window,
            _ => continue,
        };
        let Ok((parent, count, meter)) = windows.get_mut(source) else {
            continue;
        };
        let Ok((group, sample)) = samples.get(parent.parent()) else {
            continue;
        };
        let key = match event {
            WindowEvent::KeyboardInput(e) => Some(e.key_code),
            _ => None,
        };
        if matches!(event, WindowEvent::WindowCloseRequested(_)) || key == Some(KeyCode::Escape) {
            commands.entity(group).try_despawn();
        } else if let Some(mut meter) = meter {
            if sample.demo == Demo::LowPower {
                if key == Some(KeyCode::Space) {
                    meter.mode = meter.mode.next();
                    meter.previous = None;
                }
                if meter.mode != PowerMode::Adaptive || now >= meter.active_until {
                    meter.next = now;
                }
                meter.active_until = now + 2.0;
            } else {
                meter.hz = match key {
                    Some(KeyCode::Digit1) => 10,
                    Some(KeyCode::Digit2) => 30,
                    Some(KeyCode::Digit3) => 60,
                    _ => continue,
                };
                meter.previous = None;
                meter.next = now;
            }
        } else if let Some(mut count) = count {
            if matches!(event, WindowEvent::MouseButtonInput(_)) {
                count.0 += 1;
            }
            // Either sample can regain control once clicks reach the lower window.
            if key == Some(KeyCode::KeyP) {
                if let Ok(mut cursor) = overlays.get_mut(sample.front) {
                    cursor.hit_test = !cursor.hit_test;
                }
            }
        }
    }
}

fn tick(
    time: Res<Time<Real>>,
    samples: Query<&Sample>,
    mut meters: Query<(&ChildOf, &Window, &Readout, &mut Meter)>,
    mut labels: Query<&mut Text2d>,
    mut redraw: Option<MessageWriter<RequestRedraw>>,
    proxy: Option<Res<EventLoopProxyWrapper>>,
) {
    let now = time.elapsed_secs_f64();
    for (parent, window, readout, mut meter) in &mut meters {
        let Ok(sample) = samples.get(parent.parent()) else {
            continue;
        };
        let (mode, period) = if sample.demo == Demo::Framepace {
            ("Paced", 1.0 / f64::from(meter.hz))
        } else if meter.mode == PowerMode::Adaptive {
            let idle = now >= meter.active_until;
            let hz = if idle { 1 } else { 30 };
            if meter.hz != hz {
                meter.hz = hz;
                meter.next = now;
            }
            (if idle { "Idle" } else { "Active" }, 1.0 / f64::from(hz))
        } else {
            // Use Bevy's actual timeouts without replacing Studio's global WinitSettings.
            // Only the explicitly selected, focused sample can signal the runner.
            let settings = if meter.mode == PowerMode::Game {
                WinitSettings::game()
            } else {
                WinitSettings::desktop_app()
            };
            let signal = match meter.mode {
                PowerMode::RequestRedraw if window.focused => redraw.as_mut().map(|writer| {
                    writer.write(RequestRedraw);
                }),
                PowerMode::WakeUp if window.focused => proxy
                    .as_ref()
                    .and_then(|proxy| proxy.send_event(WinitUserEvent::WakeUp).ok()),
                _ => None,
            };
            let period = match settings.update_mode(window.focused) {
                UpdateMode::Reactive { wait, .. } if signal.is_none() => wait.as_secs_f64(),
                _ => 0.0,
            };
            let state = match meter.mode {
                PowerMode::Desktop => "Reactive",
                PowerMode::Game => "Game",
                _ if !window.focused => "Signal paused",
                _ if signal.is_some() => "Signalling",
                _ => "Signal unavailable",
            };
            (state, period)
        };
        if now < meter.next {
            continue;
        }
        if period > 0.0 {
            // Preserve phase, but skip missed slots instead of issuing catch-up ticks.
            let slots = ((now - meter.next) / period).floor() + 1.0;
            meter.next += slots * period;
        } else {
            meter.next = now;
        }
        meter.ticks += 1;
        let measured = match meter.previous.replace(now) {
            Some(last) => format!("{:.2} ms", (now - last) * 1000.0),
            None => "sampling…".to_owned(),
        };
        let report = if sample.demo == Demo::Framepace {
            let report = format!(
                "{mode} • Demo tick {} at {} Hz target\nTarget {:.2} ms • Measured {measured}",
                meter.ticks,
                meter.hz,
                period * 1000.0
            );
            info!("framepace: {report}");
            report
        } else {
            let target = if period == 0.0 {
                "Every frame".into()
            } else {
                format!("{:.2} ms timeout", period * 1000.0)
            };
            format!(
                "Space • {:?} • {mode}\nDemo tick {} • {target}\nMeasured {measured} • Esc closes",
                meter.mode, meter.ticks
            )
        };
        if let Ok(mut label) = labels.get_mut(readout.0) {
            label.0 = report;
        }
    }
}

fn clicks(
    samples: Query<&Sample>,
    mut windows: Query<
        (
            Entity,
            &ChildOf,
            &Readout,
            Ref<Clicks>,
            Ref<CursorOptions>,
            &mut Window,
        ),
        Without<PrimaryWindow>,
    >,
    mut labels: Query<&mut Text2d>,
) {
    for (entity, parent, readout, count, cursor, mut window) in &mut windows {
        if !count.is_changed() && !cursor.is_changed() {
            continue;
        }
        let Ok(sample) = samples.get(parent.parent()) else {
            continue;
        };
        let Ok(mut label) = labels.get_mut(readout.0) else {
            continue;
        };
        label.0 = if sample.back == Some(entity) {
            format!(
                "Lower window • {} presses\nP toggles • Esc closes both",
                count.0
            )
        } else {
            if cursor.is_changed() {
                window.window_level = if cursor.hit_test {
                    WindowLevel::Normal
                } else {
                    WindowLevel::AlwaysOnTop
                };
            }
            let state = if cursor.hit_test { "off" } else { "on" };
            format!(
                "Click-through {state} • {} presses here\nP toggles • Esc closes both",
                count.0
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::{
        keyboard::{Key, KeyboardInput},
        ButtonState,
    };

    fn space(app: &mut App, window: Entity, repeat: bool) {
        app.world_mut()
            .write_message(WindowEvent::KeyboardInput(KeyboardInput {
                window,
                key_code: KeyCode::Space,
                logical_key: Key::Space,
                state: ButtonState::Pressed,
                text: None,
                repeat,
            }));
    }

    #[test]
    fn low_power_needs_a_focused_sample_and_an_explicit_mode_to_request_redraw() {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .add_message::<WindowEvent>()
            .add_message::<RequestRedraw>()
            .add_systems(Update, (input, tick).chain());
        let world = app.world_mut();
        let host = world.spawn((PrimaryWindow, Window::default())).id();
        let parent = world.spawn_empty().id();
        let label = world.spawn(Text2d::default()).id();
        let window = world
            .spawn((
                Window {
                    focused: true,
                    ..default()
                },
                ChildOf(parent),
                Readout(label),
                Meter {
                    mode: PowerMode::Adaptive,
                    hz: 1,
                    active_until: 0.,
                    next: 1.,
                    previous: None,
                    ticks: 0,
                },
            ))
            .id();
        world.entity_mut(parent).insert(Sample {
            demo: Demo::LowPower,
            front: window,
            back: None,
        });
        space(&mut app, host, false);
        space(&mut app, window, true);
        app.update();
        assert_eq!(
            app.world().get::<Meter>(window).unwrap().mode,
            PowerMode::Adaptive
        );
        space(&mut app, window, false);
        app.update();
        let meter = app.world().get::<Meter>(window).unwrap();
        assert_eq!(meter.mode, PowerMode::Desktop);
        assert!(meter.next > 0.);
        assert!(app.world().resource::<Messages<RequestRedraw>>().is_empty());
        space(&mut app, window, false);
        app.update();
        assert_eq!(app.world().resource::<Messages<RequestRedraw>>().len(), 1);
        app.world_mut()
            .resource_mut::<Messages<RequestRedraw>>()
            .clear();
        app.world_mut().get_mut::<Window>(window).unwrap().focused = false;
        app.update();
        assert!(app.world().resource::<Messages<RequestRedraw>>().is_empty());
        assert!(!app.world().contains_resource::<WinitSettings>());
    }
}
