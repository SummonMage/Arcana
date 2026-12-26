use super::*;

#[derive(Component, Default)]
struct Panel {
    selected: usize,
    label: Option<Entity>,
    paused: Option<ScreenSpaceReflections>,
}

pub(super) fn controls(
    commands: &mut Commands,
    camera: Entity,
    keys: &ButtonInput<KeyCode>,
    dt: f32,
    id: &str,
    root: Entity,
) {
    let grading = id == "color_grading";
    if !grading && id != "ssr" {
        return;
    }
    let step = keys.just_pressed(KeyCode::ArrowRight) as i32
        - keys.just_pressed(KeyCode::ArrowLeft) as i32;
    let delta = dt * (keys.pressed(KeyCode::ArrowUp) as i32
        - keys.pressed(KeyCode::ArrowDown) as i32) as f32;
    let reset = keys.just_pressed(KeyCode::KeyR);
    let toggle = keys.just_pressed(KeyCode::Space);
    let orbit = dt * (keys.pressed(KeyCode::KeyA) as i32 - keys.pressed(KeyCode::KeyD) as i32) as f32;
    let zoom = dt * (keys.pressed(KeyCode::KeyS) as i32 - keys.pressed(KeyCode::KeyW) as i32) as f32;
    if step == 0 && delta == 0. && !reset && !toggle && (grading || (orbit == 0. && zoom == 0.)) {
        return;
    }
    commands.queue(move |world: &mut World| {
        if world.get::<UiTargetCamera>(root).map(UiTargetCamera::entity) != Some(camera)
            || world.get::<Camera3d>(camera).is_none()
        {
            return;
        }
        let mut panel = world.entity_mut(root).take::<Panel>().unwrap_or_default();
        let message = if grading {
            let Some(mut settings) = world.get_mut::<ColorGrading>(camera) else {
                world.entity_mut(root).insert(panel);
                return;
            };
            if reset {
                *settings = ColorGrading::default();
            }
            panel.selected = (panel.selected as i32 + step).rem_euclid(20) as usize;
            adjust(&mut settings, panel.selected, delta)
        } else {
            if let Some(mut view) = world.get_mut::<Transform>(camera) {
                let distance = view.translation.length();
                if distance > 0.01 && (orbit != 0. || zoom != 0.) {
                    let direction = Quat::from_rotation_y(orbit) * view.translation / distance;
                    view.translation = direction * (distance + zoom * 0.8).clamp(2., 12.);
                    view.look_at(Vec3::ZERO, Vec3::Y);
                }
            }
            if toggle {
                if let Some(settings) = panel.paused.take() {
                    world.entity_mut(camera).insert(settings);
                } else {
                    panel.paused = world.entity_mut(camera).take::<ScreenSpaceReflections>();
                }
            }
            if let Some(mut settings) = world.get_mut::<ScreenSpaceReflections>(camera) {
                let cutoff = (settings.max_perceptual_roughness.end + delta).clamp(0.2, 1.);
                settings.max_perceptual_roughness = (cutoff - 0.05)..cutoff;
                format!("Reflections on · roughness cutoff {cutoff:.2}")
            } else {
                "Reflections off".to_owned()
            }
        };
        if let Some(mut text) = panel.label.and_then(|entity| world.get_mut::<Text>(entity)) {
            text.0 = message;
        } else {
            panel.label = Some(world.spawn((
                ChildOf(root),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(14),
                    bottom: px(20),
                    ..default()
                },
                Text::new(message),
                TextFont::from_font_size(16.),
                BackgroundColor(Color::srgba(0., 0., 0., 0.8)),
            )).id());
        }
        world.entity_mut(root).insert(panel);
    });
}

fn adjust(settings: &mut ColorGrading, index: usize, delta: f32) -> String {
    let (group, field, value, low, high) = match index {
        0 => ("Global", "exposure", &mut settings.global.exposure, -5., 5.),
        1 => ("Global", "temperature", &mut settings.global.temperature, -1., 1.),
        2 => ("Global", "tint", &mut settings.global.tint, -1., 1.),
        3 => ("Global", "hue", &mut settings.global.hue, -std::f32::consts::PI, std::f32::consts::PI),
        4 => ("Global", "saturation", &mut settings.global.post_saturation, 0., 3.),
        _ => {
            let (group, section) = match index / 5 {
                1 => ("Shadows", &mut settings.shadows),
                2 => ("Midtones", &mut settings.midtones),
                _ => ("Highlights", &mut settings.highlights),
            };
            match index % 5 {
                0 => (group, "saturation", &mut section.saturation, 0., 3.),
                1 => (group, "contrast", &mut section.contrast, 0., 3.),
                2 => (group, "gamma", &mut section.gamma, 0.01, 3.),
                3 => (group, "gain", &mut section.gain, 0., 3.),
                _ => (group, "lift", &mut section.lift, -1., 1.),
            }
        }
    };
    *value = (*value + delta).clamp(low, high);
    format!("{group} · {field} {value:.2}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_selection_reset_and_reflections_are_camera_local() {
        let mut world = World::new();
        let camera = world.spawn((
            Camera3d::default(),
            ColorGrading::default(),
            ScreenSpaceReflections::default(),
        )).id();
        let root = world.spawn(UiTargetCamera(camera)).id();
        let press = |world: &mut World, id, key| {
            let mut keys = ButtonInput::default();
            keys.press(key);
            controls(&mut world.commands(), camera, &keys, 0.2, id, root);
            world.flush();
        };
        press(&mut world, "color_grading", KeyCode::ArrowUp);
        press(&mut world, "color_grading", KeyCode::ArrowLeft);
        press(&mut world, "color_grading", KeyCode::ArrowDown);
        let selected = world.get::<ColorGrading>(camera).unwrap();
        assert_eq!(selected.global.exposure, 0.2);
        assert_eq!(selected.highlights.lift, -0.2);
        press(&mut world, "color_grading", KeyCode::KeyR);
        assert_eq!(world.get::<ColorGrading>(camera).unwrap().highlights.lift, 0.);
        world.get_mut::<Transform>(camera).unwrap().translation = Vec3::Z * 4.;
        press(&mut world, "ssr", KeyCode::KeyW);
        press(&mut world, "ssr", KeyCode::KeyA);
        let view = world.get::<Transform>(camera).unwrap();
        assert!(view.translation.length() < 4. && view.translation.x > 0.);
        press(&mut world, "ssr", KeyCode::ArrowUp);
        press(&mut world, "ssr", KeyCode::Space);
        assert!(world.get::<ScreenSpaceReflections>(camera).is_none());
        press(&mut world, "ssr", KeyCode::Space);
        let settings = world.get::<ScreenSpaceReflections>(camera).unwrap();
        assert_eq!(settings.max_perceptual_roughness.end, 0.8);
        let label = world.get::<Panel>(root).unwrap().label.unwrap();
        world.despawn(root);
        assert!(world.get_entity(label).is_err());
    }
}
