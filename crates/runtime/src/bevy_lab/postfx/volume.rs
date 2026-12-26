use super::*;
use crate::bevy_controls::ControlsBlocked;

#[derive(Component)]
pub(super) struct FogLights;

pub(super) fn setup(world: &mut World, root: Entity) {
    world.entity_mut(root).insert(FogLights);
    world.spawn((
        ChildOf(root),
        Transform::from_xyz(-1.93, 1.6, 1.),
        PointLight {
            intensity: 10_000.,
            color: Color::srgb(1., 0., 0.),
            shadow_maps_enabled: true,
            ..default()
        },
        VolumetricLight,
    ));
    world.spawn((
        ChildOf(root),
        Transform::from_xyz(-1.8, 3.9, -2.7).looking_at(Vec3::ZERO, Vec3::Y),
        SpotLight {
            intensity: 50_000.,
            shadow_maps_enabled: true,
            inner_angle: 0.76,
            outer_angle: 0.94,
            ..default()
        },
        VolumetricLight,
    ));
}

pub(super) fn input(
    mut commands: Commands,
    time: Res<Time>,
    blocked: Option<Res<ControlsBlocked>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    roots: Query<(), With<FogLights>>,
    mut lights: Query<(
        Entity, &ChildOf, &mut Transform, Has<DirectionalLight>, Has<PointLight>,
        Has<SpotLight>, Has<VolumetricLight>,
    )>,
) {
    use KeyCode::*;
    if roots.is_empty() {
        return;
    }
    let keys = keys.filter(|_| !blocked.is_some_and(|b| b.0));
    for (entity, parent, mut t, sun, point, spot, scattering) in &mut lights {
        if !roots.contains(parent.parent()) {
            continue;
        }
        if point {
            // Triangle wave over the upstream light's horizontal travel interval.
            t.translation.x = -0.4 - ((time.elapsed_secs() * 0.2) % 3.06 - 1.53).abs();
        }
        let Some(keys) = &keys else { continue };
        if sun {
            let axis = |a, b| keys.any_pressed(a) as i32 - keys.any_pressed(b) as i32;
            let yaw = axis([KeyD, ArrowRight], [KeyA, ArrowLeft]);
            let pitch = axis([KeyS, ArrowDown], [KeyW, ArrowUp]);
            t.rotate_y(yaw as f32 * time.delta_secs());
            t.rotate_x(pitch as f32 * time.delta_secs());
        }
        if (point && keys.just_pressed(KeyP)) || (spot && keys.just_pressed(KeyL)) {
            if scattering {
                commands.entity(entity).remove::<VolumetricLight>();
            } else {
                commands.entity(entity).insert(VolumetricLight);
            }
        }
    }
}

#[test]
fn switches_only_the_demos_scattering_not_the_light_or_host() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(ControlsBlocked(true))
        .add_systems(Update, input);
    let world = app.world_mut();
    let root = world.spawn_empty().id();
    setup(world, root);
    let host = world.spawn((PointLight::default(), VolumetricLight)).id();
    let point = world.query_filtered::<Entity, (With<PointLight>, With<ChildOf>)>()
        .single(world).unwrap();
    let spot = world.query_filtered::<Entity, With<SpotLight>>().single(world).unwrap();
    world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyP);
    app.update();
    assert!(app.world().get::<VolumetricLight>(point).is_some());
    app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
    app.update();
    let world = app.world_mut();
    assert!(world.get::<VolumetricLight>(point).is_none());
    assert!(world.get::<PointLight>(point).is_some());
    assert!(world.get::<VolumetricLight>(spot).is_some());
    let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
    keys.clear();
    keys.press(KeyCode::KeyL);
    app.update();
    assert!(app.world().get::<VolumetricLight>(spot).is_none());
    assert!(app.world().get::<VolumetricLight>(host).is_some());
}
