//! Mirror only authored lights. The sky and model-preview rigs have their own lifetimes.

use super::{LiveSubject, StudioSession};
use arcana_project::bevy_light::{Light, KIND, MAX_LIGHTS};
use arcana_runtime::scene::parse_transform;
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::EntityCommands;
use bevy::prelude::*;
use std::collections::HashMap;

/// Keep the authored pose separate from the transform animated by BevyMotion.
#[derive(Component, PartialEq)]
pub(super) struct AuthoredLight {
    light: Light,
    pose: Transform,
}

impl AuthoredLight {
    fn read(entity: &arcana_project::Entity) -> Option<Self> {
        let component = entity.components.iter().find(|c| c.kind == KIND)?;
        let light = Light::from_data(&component.data)?;
        let pose = entity
            .components
            .iter()
            .rev()
            .filter(|c| c.kind == "Transform")
            .find_map(|c| parse_transform(&c.data))
            .unwrap_or_default();
        Some(Self { light, pose })
    }
}

fn srgb([r, g, b]: [f64; 3]) -> Color {
    Color::srgb(r as f32, g as f32, b as f32)
}

fn insert_light(target: &mut EntityCommands, light: Light) {
    match light {
        Light::Point {
            color,
            intensity,
            range,
        } => {
            target.insert(PointLight {
                color: srgb(color),
                intensity: intensity as f32,
                range: range as f32,
                shadow_maps_enabled: false,
                ..default()
            });
        }
        Light::Spot {
            color,
            intensity,
            range,
            inner_degrees,
            outer_degrees,
        } => {
            target.insert(SpotLight {
                color: srgb(color),
                intensity: intensity as f32,
                range: range as f32,
                inner_angle: (inner_degrees as f32).to_radians(),
                outer_angle: (outer_degrees as f32).to_radians(),
                shadow_maps_enabled: false,
                ..default()
            });
        }
        Light::Directional { color, illuminance } => {
            target.insert(DirectionalLight {
                color: srgb(color),
                illuminance: illuminance as f32,
                shadow_maps_enabled: false,
                ..default()
            });
        }
    }
}

pub(super) fn sync(
    mut commands: Commands,
    session: Res<StudioSession>,
    lights: Query<(Entity, &LiveSubject, &AuthoredLight)>,
) {
    // Replacing a project can yield the same revision with different contents.
    if !session.is_changed() {
        return;
    }
    let mut old: HashMap<_, _> = lights
        .iter()
        .map(|(entity, subject, state)| (&subject.0, (entity, state)))
        .collect();
    let desired = session
        .scene()
        .into_iter()
        .flat_map(|scene| &scene.entities)
        .filter_map(|entity| Some((&entity.id, AuthoredLight::read(entity)?)))
        .take(MAX_LIGHTS);

    for (id, state) in desired {
        if let Some((entity, previous)) = old.remove(id) {
            if previous == &state {
                continue;
            }
            let mut target = commands.entity(entity);
            if std::mem::discriminant(&previous.light) == std::mem::discriminant(&state.light) {
                if previous.pose != state.pose {
                    target.insert(state.pose);
                }
                if previous.light != state.light {
                    insert_light(&mut target, state.light);
                }
                target.insert(state);
                continue;
            }
            // Kind changes also retire the old light's required visibility/frustum components.
            target.despawn();
        }
        let mut target =
            commands.spawn((LiveSubject(id.clone()), RenderLayers::layer(0), state.pose));
        insert_light(&mut target, state.light);
        target.insert(state);
    }
    for (entity, _) in old.into_values() {
        commands.entity(entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::{Component, EntityId, Scene};
    use serde_json::{json, Value};

    fn set_scene(app: &mut App, light: Option<Value>, pose: Value) {
        let mut components = vec![Component {
            kind: "Transform".into(),
            data: pose,
        }];
        if let Some(data) = light {
            components.push(Component {
                kind: KIND.into(),
                data,
            });
        }
        let scene = Scene {
            name: "lighting".into(),
            entities: vec![arcana_project::Entity {
                id: EntityId("lamp".into()),
                prefab: None,
                components,
            }],
        };
        app.insert_resource(StudioSession::from_scene(&scene).unwrap());
        app.update();
    }

    fn lamp(app: &mut App) -> Entity {
        let world = app.world_mut();
        let (id, subject) = world
            .query_filtered::<(Entity, &LiveSubject), With<AuthoredLight>>()
            .single(world)
            .unwrap();
        assert_eq!(subject.0, EntityId("lamp".into()));
        id
    }

    #[test]
    fn reconciles_edits_replacements_and_removal_without_touching_other_rigs() {
        let mut app = App::new();
        app.add_systems(Update, sync);
        let rig = app.world_mut().spawn(DirectionalLight::default()).id();
        let pose = json!({"translation":[1,2,3],"rotation":[0,2,0,0]});
        let point = json!({"kind":"point","color":[1,0.5,0],"intensity":320,"range":7});
        set_scene(&mut app, Some(point.clone()), pose.clone());
        let id = lamp(&mut app);
        let entity = app.world().entity(id);
        let light = entity.get::<PointLight>().unwrap();
        assert_eq!(light.color, Color::srgb(1.0, 0.5, 0.0));
        assert_eq!((light.intensity, light.range), (320.0, 7.0));
        assert!(!light.shadow_maps_enabled);
        assert_eq!(entity.get::<Transform>(), parse_transform(&pose).as_ref());
        assert_eq!(entity.get::<RenderLayers>(), Some(&RenderLayers::layer(0)));

        // Motion is not an authored edit. A session refresh must not rewind it.
        app.world_mut().entity_mut(id).insert(Transform::IDENTITY);
        set_scene(&mut app, Some(point.clone()), pose.clone());
        assert_eq!(lamp(&mut app), id);
        assert_eq!(app.world().get::<Transform>(id), Some(&Transform::IDENTITY));
        set_scene(&mut app, Some(point), json!([4, 5, 6]));
        assert_eq!(lamp(&mut app), id);
        assert_eq!(
            app.world().get::<Transform>(id).unwrap().translation,
            Vec3::new(4.0, 5.0, 6.0)
        );
        set_scene(&mut app, Some(json!({"kind":"point"})), json!([4, 5, 6]));
        assert_eq!(lamp(&mut app), id);
        assert_eq!(app.world().get::<PointLight>(id).unwrap().range, 20.0);

        let spot = json!({"kind":"spot","inner_degrees":10,"outer_degrees":30});
        set_scene(&mut app, Some(spot), pose.clone());
        assert!(app.world().get_entity(id).is_err());
        let id = lamp(&mut app);
        let spot = app.world().get::<SpotLight>(id).unwrap();
        assert_eq!(spot.inner_angle, 10_f32.to_radians());
        assert_eq!(spot.outer_angle, 30_f32.to_radians());
        assert!(!spot.shadow_maps_enabled);

        let sun = json!({"kind":"directional","illuminance":12000});
        set_scene(&mut app, Some(sun), pose.clone());
        assert!(app.world().get_entity(id).is_err());
        let id = lamp(&mut app);
        let sun = app.world().get::<DirectionalLight>(id).unwrap();
        assert_eq!(sun.illuminance, 12000.0);
        assert!(!sun.shadow_maps_enabled);
        set_scene(&mut app, None, pose);
        assert!(app.world().get_entity(id).is_err());
        assert!(app.world().get::<DirectionalLight>(rig).is_some());
    }
}
