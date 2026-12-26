//! Input monitors share one readout on the scene HUD and never consume host input.
use super::{BevyControls, ControlsBlocked};
use crate::bevy_hud::HudRoot;
use arcana_project::bevy_controls::Input;
use bevy::{
    ecs::system::SystemParam,
    input::{
        gamepad::{GamepadEvent, GamepadRumbleIntensity, GamepadRumbleRequest},
        gestures::{DoubleTapGesture, PanGesture, PinchGesture, RotationGesture},
        keyboard::{Key, KeyboardInput},
        mouse::{
            AccumulatedMouseMotion, AccumulatedMouseScroll, MouseButtonInput, MouseMotion,
            MouseWheel,
        },
        touch::TouchInput,
    },
    prelude::*,
    ui::FocusPolicy,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use std::{collections::HashSet, time::Duration};

#[cfg(test)]
mod tests;

#[derive(Component)]
pub(super) struct Readout;

#[derive(Default)]
pub(super) struct Monitor {
    modes: Vec<Input>,
    last: String,
    state: String,
    grabbed: Option<Entity>,
    rumbling: Vec<Entity>,
    suppressed: HashSet<KeyCode>,
    suppressed_mouse: HashSet<MouseButton>,
}

impl Monitor {
    fn record(&mut self, line: String) {
        info!("{line}");
        self.last = line.chars().take(160).collect();
    }

    fn grab(&mut self, window: Entity, cursor: &mut CursorOptions, keys: &ButtonInput<KeyCode>) {
        if !self.modes.contains(&Input::MouseGrab) || keys.just_pressed(KeyCode::Escape) {
            if self.grabbed == Some(window) {
                cursor.grab_mode = CursorGrabMode::None;
                cursor.visible = true;
                self.grabbed = None;
                self.record("Cursor released".into());
            }
        } else if keys.just_pressed(KeyCode::Space) {
            cursor.grab_mode = CursorGrabMode::Locked;
            cursor.visible = false;
            self.grabbed = Some(window);
            self.record("Cursor locked".into());
        }
    }
}

#[derive(SystemParam)]
pub(super) struct Events<'w, 's> {
    keyboard: MessageReader<'w, 's, KeyboardInput>,
    buttons: MessageReader<'w, 's, MouseButtonInput>,
    motion: MessageReader<'w, 's, MouseMotion>,
    wheel: MessageReader<'w, 's, MouseWheel>,
    pinch: MessageReader<'w, 's, PinchGesture>,
    rotate: MessageReader<'w, 's, RotationGesture>,
    pan: MessageReader<'w, 's, PanGesture>,
    double_tap: MessageReader<'w, 's, DoubleTapGesture>,
    touch: MessageReader<'w, 's, TouchInput>,
    gamepad: MessageReader<'w, 's, GamepadEvent>,
}

impl Events<'_, '_> {
    // Advance every reader even when disabled: never replay typing from the editor.
    fn log(&mut self, monitor: &mut Monitor) {
        for event in self.keyboard.read() {
            if monitor.suppressed.contains(&event.key_code) {
                if !event.state.is_pressed() {
                    monitor.suppressed.remove(&event.key_code);
                }
                continue;
            }
            if monitor.modes.contains(&Input::KeyboardEvents) {
                monitor.record(format!(
                    "{:?} {:?} ({:?}){}",
                    event.key_code,
                    event.state,
                    event.logical_key,
                    if event.repeat { " repeat" } else { "" }
                ));
            }
            if monitor.modes.contains(&Input::Characters) && event.state.is_pressed() {
                if let Key::Character(text) = &event.logical_key {
                    monitor.record(format!(
                        "Character: {text:?}{}",
                        if event.repeat { " repeat" } else { "" }
                    ));
                }
            }
        }
        fn log_events<T: Message + std::fmt::Debug>(
            reader: &mut MessageReader<T>,
            enabled: bool,
            monitor: &mut Monitor,
        ) {
            if enabled {
                for event in reader.read() {
                    monitor.record(format!("{event:?}"));
                }
            } else {
                reader.clear();
            }
        }
        let mouse = monitor.modes.contains(&Input::MouseEvents);
        for event in self.buttons.read() {
            if monitor.suppressed_mouse.contains(&event.button) {
                if !event.state.is_pressed() {
                    monitor.suppressed_mouse.remove(&event.button);
                }
            } else if mouse {
                monitor.record(format!("{event:?}"));
            }
        }
        log_events(&mut self.motion, mouse, monitor);
        log_events(&mut self.wheel, mouse, monitor);
        log_events(&mut self.pinch, mouse, monitor);
        log_events(&mut self.rotate, mouse, monitor);
        log_events(&mut self.pan, mouse, monitor);
        log_events(&mut self.double_tap, mouse, monitor);
        let touch = monitor.modes.contains(&Input::TouchEvents);
        log_events(&mut self.touch, touch, monitor);
        let gamepad = monitor.modes.contains(&Input::GamepadEvents);
        log_events(&mut self.gamepad, gamepad, monitor);
    }
}

fn rumble(gamepad: Entity, button: GamepadButton) -> Option<GamepadRumbleRequest> {
    use GamepadRumbleIntensity as Motor;
    let (intensity, millis) = match button {
        GamepadButton::North => (Motor::strong_motor(0.1), 5000),
        GamepadButton::East => (Motor::MAX, 5000),
        GamepadButton::South => (Motor::weak_motor(0.25), 500),
        GamepadButton::West => (
            Motor {
                strong_motor: 0.5,
                weak_motor: 0.25,
            },
            5000,
        ),
        _ => return None,
    };
    Some(GamepadRumbleRequest::Add {
        gamepad,
        intensity,
        duration: Duration::from_millis(millis),
    })
}

pub(super) fn observe(
    mut commands: Commands,
    controls: Query<&BevyControls>,
    blocked: Res<ControlsBlocked>,
    mut monitor: Local<Monitor>,
    mut events: Events,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    touches: Res<Touches>,
    gamepads: Query<(Entity, &Gamepad)>,
    mut requests: MessageWriter<GamepadRumbleRequest>,
    mut windows: Query<(Entity, &Window, &mut CursorOptions), With<PrimaryWindow>>,
    hud: Query<Entity, With<HudRoot>>,
    mut readouts: Query<(Entity, &mut Text), With<Readout>>,
) {
    let window = windows.single_mut().ok();
    let mut modes = Vec::new();
    if !blocked.0 && window.as_ref().is_none_or(|(_, w, _)| w.focused) {
        for input in controls.iter().filter_map(|c| c.controls.input) {
            if !modes.contains(&input) {
                modes.push(input);
            }
        }
    } else {
        monitor.suppressed.extend(keys.get_pressed().copied());
        monitor
            .suppressed_mouse
            .extend(mouse.get_pressed().copied());
    }
    if modes != monitor.modes {
        if !modes.contains(&Input::GamepadRumble) {
            for gamepad in monitor.rumbling.drain(..) {
                requests.write(GamepadRumbleRequest::Stop { gamepad });
            }
        }
        monitor.modes = modes;
        monitor.last.clear();
        monitor.state.clear();
    }
    if let Some((entity, _, mut cursor)) = window {
        monitor.grab(entity, &mut cursor, &keys);
    }
    events.log(&mut monitor);
    monitor.suppressed.retain(|&k| keys.pressed(k));
    monitor.suppressed_mouse.retain(|&b| mouse.pressed(b));
    if monitor.modes.is_empty() {
        for (entity, _) in &readouts {
            commands.entity(entity).despawn();
        }
        return;
    }

    let mut lines = Vec::new();
    if monitor.modes.contains(&Input::Keyboard) {
        let held: Vec<_> = keys
            .get_pressed()
            .filter(|k| !monitor.suppressed.contains(k))
            .collect();
        lines.push(format!("Keys: {held:?}"));
    }
    if monitor.modes.contains(&Input::Modifiers) {
        let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
        lines.push(format!("Shift: {shift}  Ctrl: {ctrl}"));
        if shift && keys.just_pressed(KeyCode::KeyA) {
            monitor.record(if ctrl { "Ctrl+Shift+A" } else { "Shift+A" }.into());
        }
    }
    if monitor.modes.contains(&Input::Mouse) {
        lines.push(format!(
            "Buttons: {:?}  Move {:.1}  Scroll {:.1} {:?}",
            mouse
                .get_pressed()
                .filter(|b| !monitor.suppressed_mouse.contains(b))
                .collect::<Vec<_>>(),
            motion.delta,
            scroll.delta,
            scroll.unit
        ));
    }
    if monitor.modes.contains(&Input::Touch) {
        lines.push(format!("Touches: {}", touches.iter().count()));
        for touch in touches.iter().take(5) {
            lines.push(format!("#{}: {:.1}", touch.id(), touch.position()));
        }
        for touch in touches.iter_just_released() {
            monitor.record(format!("Released #{}: {:.1}", touch.id(), touch.position()));
        }
    }
    if monitor.modes.contains(&Input::GamepadRumble) {
        for (entity, pad) in &gamepads {
            for &button in pad.get_just_pressed() {
                if let Some(request) = rumble(entity, button) {
                    if !monitor.rumbling.contains(&entity) {
                        monitor.rumbling.push(entity);
                    }
                    monitor.record(format!("Gamepad {entity}: {button:?} rumble"));
                    requests.write(request);
                }
            }
            if pad.just_pressed(GamepadButton::Start) {
                monitor.rumbling.retain(|id| *id != entity);
                monitor.record(format!("Gamepad {entity}: rumble stopped"));
                requests.write(GamepadRumbleRequest::Stop { gamepad: entity });
            }
        }
    }
    if monitor.modes.contains(&Input::Gamepad) {
        for (entity, pad) in &gamepads {
            lines.push(format!(
                "Gamepad {entity}: {:?}",
                pad.get_pressed().collect::<Vec<_>>(),
            ));
            if pad.just_pressed(GamepadButton::South) {
                lines.push(format!("{entity} just pressed South"));
            } else if pad.just_released(GamepadButton::South) {
                lines.push(format!("{entity} just released South"));
            }
            let trigger = pad.get(GamepadButton::RightTrigger2).unwrap_or_default();
            if trigger.abs() > 0.01 {
                lines.push(format!("Right trigger {trigger:.2}"));
            }
            let x = pad.get(GamepadAxis::LeftStickX).unwrap_or_default();
            if x.abs() > 0.01 {
                lines.push(format!("LeftStickX {x:.2}"));
            }
        }
    }
    let state = lines.join("\n");
    if state != monitor.state {
        info!("{state}");
        monitor.state = state;
    }
    if !monitor.last.is_empty() {
        lines.push(monitor.last.clone());
    }
    if lines.is_empty() {
        lines.push("Waiting for input…".into());
    }
    let value = lines.join("\n");
    if let Ok((_, mut text)) = readouts.single_mut() {
        if text.0 != value {
            text.0 = value;
        }
    } else if let Ok(root) = hud.single() {
        commands.spawn((
            Readout,
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                left: px(16),
                bottom: px(16),
                max_width: percent(92),
                padding: UiRect::all(px(8)),
                ..default()
            },
            Text::new(value),
            TextFont::from_font_size(16.),
            BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.9)),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
    }
}
