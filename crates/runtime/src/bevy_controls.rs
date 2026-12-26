//! Insert [`BevyControls::from_data`] on the same mesh as its authored
//! `Transform`. Add [`plugin`] and schedule [`update`] after scene sync.
//! Studio should set [`ControlsBlocked`] before `update` every frame while
//! editing text, handling shortcuts, or outside play mode. Keep the system
//! running even then so keys held across the transition stay suppressed.

use arcana_project::bevy_controls::{self, Controls, Key, Trigger, SCALE_LIMITS};
use bevy::prelude::*;
use serde_json::Value;
use std::collections::HashSet;

mod monitor;

pub fn plugin(app: &mut App) {
    app.init_resource::<ControlsBlocked>().add_systems(
        PostUpdate,
        monitor::observe
            .before(bevy::gilrs::RumbleSystems)
            .before(bevy::ui::UiSystems::Prepare),
    );
}

#[derive(Resource, Default)]
pub struct ControlsBlocked(pub bool);

#[derive(Component)]
#[require(Transform, Visibility)]
pub struct BevyControls {
    controls: Controls,
    restore_visibility: Visibility,
}

impl BevyControls {
    pub fn new(controls: Controls) -> Self {
        Self {
            controls,
            restore_visibility: Visibility::Inherited,
        }
    }

    pub fn from_data(data: &Value) -> Option<Self> {
        bevy_controls::parse(data).map(Self::new)
    }
}

#[derive(Default)]
struct State {
    held: bool,
    pressed: bool,
    released: bool,
}

fn button<T: Copy + Eq + std::hash::Hash + Send + Sync + 'static>(
    input: Option<&ButtonInput<T>>,
    suppressed: &HashSet<T>,
    key: T,
) -> State {
    let Some(input) = input else {
        return State::default();
    };
    // A release ending a blocked press must not leak, even if a fresh
    // press of the same button arrives later in this frame.
    let blocked = suppressed.contains(&key);
    let fresh = !blocked || (input.just_released(key) && input.pressed(key));
    State {
        held: fresh && input.pressed(key),
        pressed: fresh && input.just_pressed(key),
        released: !blocked && input.just_released(key),
    }
}

#[rustfmt::skip]
fn state(
    key: Key,
    keyboard: impl Fn(KeyCode) -> State,
    mouse: impl Fn(MouseButton) -> State,
) -> State {
    macro_rules! physical {
        ($($name:ident),* $(,)?) => {
            match key {
                $(Key::$name => keyboard(KeyCode::$name),)*
                Key::MouseLeft => mouse(MouseButton::Left),
                Key::MouseRight => mouse(MouseButton::Right),
                Key::MouseMiddle => mouse(MouseButton::Middle),
                Key::MouseBack => mouse(MouseButton::Back),
                Key::MouseForward => mouse(MouseButton::Forward),
            }
        };
    }
    physical!(
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP,
        KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Digit0, Digit1, Digit2, Digit3,
        Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, ArrowUp, ArrowDown, ArrowLeft, ArrowRight,
        Space, Enter, ShiftLeft, ShiftRight, ControlLeft, ControlRight, Minus, Equal,
    )
}

/// Reads Bevy's physical button states without consuming input used by other
/// meshes or the host. Headless apps without an input plugin are inert.
pub fn update(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    time: Res<Time>,
    blocked: Option<Res<ControlsBlocked>>,
    mut suppressed: Local<HashSet<KeyCode>>,
    mut suppressed_mouse: Local<HashSet<MouseButton>>,
    mut meshes: Query<(&mut BevyControls, &mut Transform, &mut Visibility)>,
) {
    let keys = keys.as_deref();
    let mouse = mouse.as_deref();
    if blocked.is_some_and(|blocked| blocked.0) {
        suppressed.clear();
        suppressed_mouse.clear();
        if let Some(keys) = keys {
            suppressed.extend(keys.get_pressed().copied());
        }
        if let Some(mouse) = mouse {
            suppressed_mouse.extend(mouse.get_pressed().copied());
        }
        return;
    }

    let read = |key| {
        state(
            key,
            |k| button(keys, &suppressed, k),
            |m| button(mouse, &suppressed_mouse, m),
        )
    };
    let dt = time.delta_secs();
    for (mut component, mut transform, mut visibility) in &mut meshes {
        let mut translate = Vec3::ZERO;
        let mut rotate = Vec3::ZERO;
        let mut scale = 0.0;
        let mut toggle = false;
        for binding in &component.controls.bindings {
            if !binding.chord.iter().all(|&key| read(key).held) {
                continue;
            }
            let key = read(binding.key);
            let edge = match binding.trigger {
                Trigger::Held | Trigger::Pressed => key.pressed,
                Trigger::Released => key.released,
            };
            if edge && binding.toggle_visibility {
                toggle = !toggle;
            }
            let weight = match binding.trigger {
                Trigger::Held if key.held => dt,
                Trigger::Pressed | Trigger::Released if edge => 1.0,
                _ => continue,
            };
            translate += Vec3::from(binding.translate) * weight;
            rotate += Vec3::from(binding.rotate) * weight;
            scale += binding.scale * weight;
        }
        if toggle {
            if *visibility == Visibility::Hidden {
                *visibility = component.restore_visibility;
            } else {
                component.restore_visibility = *visibility;
                *visibility = Visibility::Hidden;
            }
        }
        // Sum deltas before clamping so opposite inputs cancel even
        // at a bound, and multi-axis rotation is independent of binding order.
        if translate != Vec3::ZERO {
            let bounds = component.controls.translation_bounds.unwrap_or_default();
            transform.translation =
                (transform.translation + translate).clamp(bounds.min.into(), bounds.max.into());
        }
        if rotate != Vec3::ZERO {
            let delta = Quat::from_scaled_axis(rotate.map(f32::to_radians));
            transform.rotation = (transform.rotation * delta).normalize();
        }
        if scale != 0.0 {
            let [min, max] = component.controls.scale_bounds.unwrap_or(SCALE_LIMITS);
            let factor = scale.clamp(-64.0, 64.0).exp2();
            // Preserve mirrored axes, while keeping magnitudes away from zero.
            transform.scale = transform.scale.signum()
                * (transform.scale.abs() * factor).clamp(Vec3::splat(min), Vec3::splat(max));
        }
    }
    suppressed.retain(|&k| keys.is_some_and(|keys| keys.pressed(k) && !keys.just_released(k)));
    suppressed_mouse
        .retain(|&m| mouse.is_some_and(|mouse| mouse.pressed(m) && !mouse.just_released(m)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn scene(visibility: Visibility) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Time>()
            .add_systems(Update, update);
        let controls = BevyControls::from_data(&json!({
            "bindings":[
                {"key":"KeyW","translate":[0,0,-4],"rotate":[0,90,0],"scale":1},
                {"key":"KeyS","translate":[0,0,4],"rotate":[0,-90,0],"scale":-1},
                {"key":"Space","toggle_visibility":true}
            ],
            "translation_bounds":{"min":[-1,-1,-3],"max":[1,1,3]},
            "scale_bounds":[0.75,1.5]
        }))
        .unwrap();
        let id = app.world_mut().spawn((controls, visibility)).id();
        (app, id)
    }

    fn keys(app: &mut App) -> Mut<'_, ButtonInput<KeyCode>> {
        app.world_mut().resource_mut()
    }

    fn mouse(app: &mut App) -> Mut<'_, ButtonInput<MouseButton>> {
        app.world_mut().resource_mut()
    }

    fn frame(app: &mut App) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(500));
        app.update();
        keys(app).clear();
        if let Some(mut mouse) = app
            .world_mut()
            .get_resource_mut::<ButtonInput<MouseButton>>()
        {
            mouse.clear();
        }
    }

    #[test]
    fn bevy_controls_mouse_edges_and_chords_are_not_velocities() {
        let (mut app, id) = scene(Visibility::Inherited);
        app.init_resource::<ButtonInput<MouseButton>>();
        let controls = BevyControls::from_data(&json!({"bindings":[
            {"key":"MouseLeft","trigger":"pressed","chord":["ShiftLeft","KeyA"],"translate":[1,0,0]},
            {"key":"MouseLeft","trigger":"held","translate":[0,2,0]},
            {"key":"MouseLeft","trigger":"released","translate":[0,0,3]}
        ]}))
        .unwrap();
        app.world_mut().entity_mut(id).insert(controls);
        let position = |app: &App| app.world().get::<Transform>(id).unwrap().translation;
        keys(&mut app).press(KeyCode::ShiftLeft);
        mouse(&mut app).press(MouseButton::Left);
        frame(&mut app);
        keys(&mut app).press(KeyCode::KeyA);
        frame(&mut app);
        assert_eq!(position(&app), Vec3::new(0., 2., 0.));
        mouse(&mut app).release(MouseButton::Left);
        frame(&mut app);
        assert_eq!(position(&app), Vec3::new(0., 2., 3.));
        mouse(&mut app).press(MouseButton::Left);
        frame(&mut app);
        frame(&mut app);
        assert_eq!(position(&app), Vec3::new(1., 4., 3.));
    }

    #[test]
    fn bevy_controls_blocked_buttons_cannot_modify_chords_or_fire_on_release() {
        let (mut app, id) = scene(Visibility::Inherited);
        app.init_resource::<ButtonInput<MouseButton>>()
            .insert_resource(ControlsBlocked(true));
        let controls = BevyControls::from_data(&json!({"bindings":[
            {"key":"MouseRight","trigger":"released","scale":1},
            {"key":"KeyA","chord":["MouseRight"],"translate":[1,0,0]},
            {"key":"MouseLeft","chord":["ShiftLeft"],"toggle_visibility":true},
            {"key":"ShiftLeft","trigger":"released","translate":[0,1,0]}
        ]}))
        .unwrap();
        app.world_mut().entity_mut(id).insert(controls);
        keys(&mut app).press(KeyCode::ShiftLeft);
        mouse(&mut app).press(MouseButton::Right);
        frame(&mut app);
        app.insert_resource(ControlsBlocked(false));
        mouse(&mut app).press(MouseButton::Left);
        keys(&mut app).press(KeyCode::KeyA);
        frame(&mut app);
        mouse(&mut app).release_all();
        keys(&mut app).release_all();
        frame(&mut app);
        assert_eq!(app.world().get::<Transform>(id), Some(&Transform::IDENTITY));
        assert_eq!(
            app.world().get::<Visibility>(id),
            Some(&Visibility::Inherited)
        );
    }

    #[test]
    fn bevy_controls_integrates_held_keys_cancels_and_clamps() {
        let (mut app, id) = scene(Visibility::Inherited);
        keys(&mut app).press(KeyCode::KeyW);
        frame(&mut app);
        let first = *app.world().get::<Transform>(id).unwrap();
        assert_eq!(first.translation.z, -2.0);
        assert!((first.scale.x - 2.0_f32.sqrt()).abs() < 1e-5);
        frame(&mut app);
        let at_bound = *app.world().get::<Transform>(id).unwrap();
        assert_eq!(at_bound.translation.z, -3.0);
        assert_eq!(at_bound.scale, Vec3::splat(1.5));
        assert!((at_bound.rotation * Vec3::Z - Vec3::X).length() < 1e-5);
        keys(&mut app).press(KeyCode::KeyS);
        frame(&mut app);
        assert_eq!(*app.world().get::<Transform>(id).unwrap(), at_bound);
        keys(&mut app).release(KeyCode::KeyW);
        for _ in 0..4 {
            frame(&mut app);
        }
        let reverse = *app.world().get::<Transform>(id).unwrap();
        assert_eq!(reverse.translation.z, 3.0);
        assert_eq!(reverse.scale, Vec3::splat(0.75));
        keys(&mut app).release(KeyCode::KeyS);
        frame(&mut app);
        assert_eq!(*app.world().get::<Transform>(id).unwrap(), reverse);
    }

    #[test]
    fn bevy_controls_toggle_on_press_only_and_restore_visibility() {
        for original in [Visibility::Inherited, Visibility::Visible] {
            let (mut app, id) = scene(original);
            keys(&mut app).press(KeyCode::Space);
            frame(&mut app);
            frame(&mut app);
            assert_eq!(app.world().get::<Visibility>(id), Some(&Visibility::Hidden));
            keys(&mut app).release(KeyCode::Space);
            frame(&mut app);
            keys(&mut app).press(KeyCode::Space);
            frame(&mut app);
            assert_eq!(app.world().get::<Visibility>(id), Some(&original));
        }
    }

    #[test]
    fn bevy_controls_typing_never_leaks_across_focus_changes() {
        let (mut app, id) = scene(Visibility::Inherited);
        app.insert_resource(ControlsBlocked(true));
        keys(&mut app).press(KeyCode::KeyW);
        keys(&mut app).press(KeyCode::Space);
        frame(&mut app);
        app.insert_resource(ControlsBlocked(false));
        frame(&mut app);
        assert_eq!(app.world().get::<Transform>(id), Some(&Transform::IDENTITY));
        assert_eq!(
            app.world().get::<Visibility>(id),
            Some(&Visibility::Inherited)
        );
        keys(&mut app).release_all();
        keys(&mut app).press(KeyCode::KeyW);
        frame(&mut app);
        assert_eq!(
            app.world().get::<Transform>(id).unwrap().translation.z,
            -2.0
        );
    }
}
