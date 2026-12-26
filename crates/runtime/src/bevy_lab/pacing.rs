//! Native sample windows. Deadlines gate only the sample's work, never the app runner.
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    prelude::*,
    window::{
        CursorOptions, MonitorSelection, PrimaryWindow, RawHandleWrapper, WindowEvent, WindowLevel,
        WindowPosition, WindowRef,
    },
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

#[derive(Component)]
struct Meter {
    hz: u32,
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
            Demo::LowPower => "Low power • Move or type here",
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
    mut meters: Query<(&ChildOf, &Readout, &mut Meter)>,
    mut labels: Query<&mut Text2d>,
) {
    let now = time.elapsed_secs_f64();
    for (parent, readout, mut meter) in &mut meters {
        let Ok(sample) = samples.get(parent.parent()) else {
            continue;
        };
        let mode = if sample.demo == Demo::LowPower {
            let idle = now >= meter.active_until;
            let hz = if idle { 1 } else { 30 };
            if meter.hz != hz {
                meter.hz = hz;
                // Wake immediately rather than waiting out an idle interval.
                meter.next = if idle { now + 1.0 } else { now };
            }
            if idle {
                "Idle"
            } else {
                "Active"
            }
        } else {
            "Paced"
        };
        if now < meter.next {
            continue;
        }
        let period = 1.0 / f64::from(meter.hz);
        // Preserve phase, but skip missed slots instead of issuing catch-up ticks.
        let slots = ((now - meter.next) / period).floor() + 1.0;
        meter.next += slots * period;
        meter.ticks += 1;
        let measured = match meter.previous.replace(now) {
            Some(last) => format!("{:.2} ms", (now - last) * 1000.0),
            None => "sampling…".to_owned(),
        };
        let report = format!(
            "{mode} • Demo tick {} at {} Hz target\nTarget {:.2} ms • Measured {measured}",
            meter.ticks,
            meter.hz,
            period * 1000.0
        );
        if sample.demo == Demo::Framepace {
            info!("framepace: {report}");
        }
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
