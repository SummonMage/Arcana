//! Insert [`BevyControls::from_data`] on the same mesh as its authored
//! `Transform`. Add [`update`] once to `Update` in both player and Studio.
//! Studio should set [`ControlsBlocked`] before `update` every frame while
//! editing text, handling shortcuts, or outside play mode. Keep the system
//! running even then so keys held across the transition stay suppressed.

use arcana_project::bevy_controls::{self, Controls, Key, SCALE_LIMITS};
use bevy::prelude::*;
use serde_json::Value;
use std::collections::HashSet;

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

fn key_code(key: Key) -> KeyCode {
    macro_rules! physical {
        ($($name:ident),* $(,)?) => {
            match key { $(Key::$name => KeyCode::$name,)* }
        };
    }
    physical!(
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ, Digit0, Digit1, Digit2,
        Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, ArrowUp, ArrowDown, ArrowLeft,
        ArrowRight, Space, Enter, ShiftLeft, ShiftRight, Minus, Equal,
    )
}

/// Reads Bevy's physical button states without consuming input used by other
/// meshes or the host. Headless apps without an input plugin are inert.
pub fn update(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    time: Res<Time>,
    blocked: Option<Res<ControlsBlocked>>,
    mut suppressed: Local<HashSet<KeyCode>>,
    mut meshes: Query<(&mut BevyControls, &mut Transform, &mut Visibility)>,
) {
    let Some(keys) = keys else { return };
    // Releasing and pressing again in the same frame is a fresh press.
    suppressed.retain(|&key| keys.pressed(key) && !keys.just_released(key));
    if blocked.is_some_and(|blocked| blocked.0) {
        suppressed.extend(keys.get_pressed().copied());
        return;
    }

    let dt = time.delta_secs();
    for (mut component, mut transform, mut visibility) in &mut meshes {
        let mut translate = Vec3::ZERO;
        let mut rotate = Vec3::ZERO;
        let mut scale = 0.0;
        let mut toggle = false;
        for binding in &component.controls.bindings {
            let key = key_code(binding.key);
            if suppressed.contains(&key) {
                continue;
            }
            if keys.just_pressed(key) && binding.toggle_visibility {
                toggle = !toggle;
            }
            if keys.pressed(key) {
                translate += Vec3::from(binding.translate);
                rotate += Vec3::from(binding.rotate);
                scale += binding.scale;
            }
        }
        if toggle {
            if *visibility == Visibility::Hidden {
                *visibility = component.restore_visibility;
            } else {
                component.restore_visibility = *visibility;
                *visibility = Visibility::Hidden;
            }
        }
        if dt == 0.0 {
            continue;
        }
        // Sum velocities before integrating so opposite inputs cancel even
        // at a bound, and multi-axis rotation is independent of binding order.
        if translate != Vec3::ZERO {
            let bounds = component.controls.translation_bounds.unwrap_or_default();
            transform.translation = (transform.translation + translate * dt)
                .clamp(bounds.min.into(), bounds.max.into());
        }
        if rotate != Vec3::ZERO {
            let delta = Quat::from_scaled_axis((rotate * dt).map(f32::to_radians));
            transform.rotation = (transform.rotation * delta).normalize();
        }
        if scale != 0.0 {
            let [min, max] = component.controls.scale_bounds.unwrap_or(SCALE_LIMITS);
            let factor = (scale * dt).clamp(-64.0, 64.0).exp2();
            // Preserve mirrored axes, while keeping magnitudes away from zero.
            transform.scale = transform.scale.signum()
                * (transform.scale.abs() * factor).clamp(Vec3::splat(min), Vec3::splat(max));
        }
    }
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

    fn frame(app: &mut App) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(500));
        app.update();
        keys(app).clear();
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
