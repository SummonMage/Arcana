use super::*;
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::Exposure,
    pbr::{AtmosphereMode, ScreenSpaceAmbientOcclusionQualityLevel as Quality},
    render::camera::TemporalJitter,
};
use KeyCode::*;

#[derive(Component)]
pub(super) struct Panel {
    pub camera: Entity,
    pub id: String,
}

#[derive(Component, Default)]
pub(super) struct Orbit {
    paused: bool,
}

pub(super) fn orbit(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut suns: Query<(&mut Transform, &mut Orbit)>,
) {
    for (mut transform, mut orbit) in &mut suns {
        if !blocked.as_ref().is_some_and(|b| b.0)
            && keys.as_ref().is_some_and(|k| k.just_pressed(Enter))
        {
            orbit.paused = !orbit.paused;
        }
        if !orbit.paused {
            transform.rotate_x(-time.delta_secs() * std::f32::consts::PI / 10.);
        }
    }
}

pub(super) fn input(
    mut commands: Commands,
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    panels: Query<(Entity, &Panel)>,
    cameras: Query<Entity, With<Camera3d>>,
    mut fogs: Query<&mut DistanceFog>,
    mut skies: Query<(&mut AtmosphereSettings, &mut Exposure)>,
    shadows: Query<Has<ContactShadows>>,
    ao: Query<(Option<&ScreenSpaceAmbientOcclusion>, Has<TemporalJitter>)>,
    mut blur: Query<&mut MotionBlur>,
    meshes: Query<(Entity, &ChildOf, Has<NotShadowCaster>, Has<NotShadowReceiver>), With<Mesh3d>>,
    mut suns: Query<(&ChildOf, &mut DirectionalLight)>,
    mut lights: Query<(&ChildOf, &mut PointLight)>,
) {
    let Some(keys) = keys else { return };
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let dt = time.delta_secs();
    for (root, panel) in &panels {
        let camera = panel.camera;
        if !cameras.contains(camera) {
            continue;
        }
        match panel.id.as_str() {
            "color_grading" | "ssr" => {
                grading::controls(&mut commands, camera, &keys, dt, &panel.id, root);
            }
            "atmospheric_fog" => {
                if let Ok(mut fog) = fogs.get_mut(camera) {
                    if keys.just_pressed(Space) {
                        fog.color = fog.color.with_alpha(1. - fog.color.alpha());
                    }
                    if keys.just_pressed(KeyS) {
                        let color = fog.directional_light_color;
                        fog.directional_light_color = color.with_alpha(0.5 - color.alpha());
                    }
                }
            }
            "fog" => {
                if let Ok(mut fog) = fogs.get_mut(camera) {
                    adjust_fog(&mut fog, &keys, dt);
                }
            }
            "atmosphere" => {
                if let Ok((mut sky, mut exposure)) = skies.get_mut(camera) {
                    if keys.just_pressed(Digit1) {
                        sky.rendering_method = AtmosphereMode::LookupTexture;
                    }
                    if keys.just_pressed(Digit2) {
                        sky.rendering_method = AtmosphereMode::Raymarched;
                    }
                    if keys.any_pressed([ArrowDown, ArrowUp]) {
                        exposure.ev100 += axis(&keys, ArrowUp, ArrowDown) * 2. * dt;
                    }
                }
            }
            "contact_shadows" if keys.just_pressed(Space) => {
                if shadows.get(camera).unwrap_or(false) {
                    commands.entity(camera).remove::<ContactShadows>();
                } else {
                    commands.entity(camera).insert(contact_shadows());
                }
            }
            "ssao" => {
                let Ok((current, jitter)) = ao.get(camera) else { continue };
                if keys.just_pressed(Space) {
                    if jitter {
                        commands.entity(camera).remove::<TemporalJitter>();
                    } else {
                        commands.entity(camera).insert(TemporalJitter::default());
                    }
                }
                if keys.just_pressed(Digit1) {
                    commands.entity(camera).remove::<ScreenSpaceAmbientOcclusion>();
                } else if keys.any_just_pressed([
                    Digit2, Digit3, Digit4, Digit5, ArrowUp, ArrowDown, ArrowLeft, ArrowRight,
                ]) {
                    let mut effect = current.cloned().unwrap_or_default();
                    for (key, quality) in [(Digit2, Quality::Low), (Digit3, Quality::Medium),
                        (Digit4, Quality::High), (Digit5, Quality::Ultra)] {
                        if keys.just_pressed(key) {
                            effect.quality_level = quality;
                        }
                    }
                    if keys.just_pressed(ArrowUp) {
                        effect.constant_object_thickness = (effect.constant_object_thickness * 2.).min(4.);
                    }
                    if keys.just_pressed(ArrowDown) {
                        effect.constant_object_thickness = (effect.constant_object_thickness * 0.5).max(0.0625);
                    }
                    if keys.just_pressed(ArrowRight) {
                        effect.radius = (effect.radius * 1.25).min(8.);
                    }
                    if keys.just_pressed(ArrowLeft) {
                        effect.radius = (effect.radius * 0.8).max(0.1);
                    }
                    commands.entity(camera).insert(effect);
                }
            }
            "motion_blur" => {
                if let Ok(mut effect) = blur.get_mut(camera) {
                    if keys.just_pressed(Digit1) {
                        effect.shutter_angle = (effect.shutter_angle - 0.25).max(0.);
                    }
                    if keys.just_pressed(Digit2) {
                        effect.shutter_angle = (effect.shutter_angle + 0.25).min(1.);
                    }
                    if keys.just_pressed(Digit3) {
                        effect.samples = effect.samples.saturating_sub(1).max(1);
                    }
                    if keys.just_pressed(Digit4) {
                        effect.samples = (effect.samples + 1).min(64);
                    }
                }
            }
            "shadow_caster_receiver" => {
                if keys.any_just_pressed([KeyC, KeyR]) {
                    for (entity, parent, no_cast, no_receive) in &meshes {
                        if parent.parent() != root {
                            continue;
                        }
                        if keys.just_pressed(KeyC) {
                            if no_cast {
                                commands.entity(entity).remove::<NotShadowCaster>();
                            } else {
                                commands.entity(entity).insert(NotShadowCaster);
                            }
                        }
                        if keys.just_pressed(KeyR) {
                            if no_receive {
                                commands.entity(entity).remove::<NotShadowReceiver>();
                            } else {
                                commands.entity(entity).insert(NotShadowReceiver);
                            }
                        }
                    }
                }
                if keys.just_pressed(KeyL) {
                    for (parent, mut light) in &mut suns {
                        if parent.parent() == root {
                            light.illuminance = if light.illuminance == 0. { 12_000. } else { 0. };
                        }
                    }
                    for (parent, mut light) in &mut lights {
                        if parent.parent() == root {
                            light.intensity = if light.intensity == 0. { 1_000_000. } else { 0. };
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn axis(keys: &ButtonInput<KeyCode>, minus: KeyCode, plus: KeyCode) -> f32 {
    (keys.pressed(plus) as i8 - keys.pressed(minus) as i8) as f32
}

fn adjust_fog(fog: &mut DistanceFog, keys: &ButtonInput<KeyCode>, dt: f32) {
    use FogFalloff::*;
    if keys.pressed(Digit1) && !matches!(fog.falloff, Linear { .. }) {
        fog.falloff = Linear { start: 5., end: 20. };
    }
    if keys.any_pressed([Digit2, Digit3]) {
        let density = match fog.falloff {
            Exponential { density } | ExponentialSquared { density } => density,
            _ => 0.07,
        };
        fog.falloff = if keys.pressed(Digit3) {
            ExponentialSquared { density }
        } else {
            Exponential { density }
        };
    }
    let delta = axis(keys, KeyA, KeyS) * dt;
    match &mut fog.falloff {
        Linear { start, end } => {
            *start = (*start + 3. * delta).clamp(0., *end - 0.01);
            *end = (*end + 3. * dt * axis(keys, KeyZ, KeyX)).max(*start + 0.01);
        }
        Exponential { density } | ExponentialSquared { density } => {
            *density = (*density * (1. + 0.5 * delta)).max(0.);
        }
        _ => {}
    }
    let mut color = Srgba::from(fog.color);
    for (channel, minus, plus) in [
        (&mut color.red, Minus, if keys.pressed(NumpadEqual) { NumpadEqual } else { Equal }),
        (&mut color.green, BracketLeft, BracketRight),
        (&mut color.blue, Semicolon, Quote),
        (&mut color.alpha, Period, Slash),
    ] {
        *channel = (*channel + 0.1 * dt * axis(keys, minus, plus)).clamp(0., 1.);
    }
    fog.color = color.into();
}
