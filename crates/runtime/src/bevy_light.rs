//! Bevy lights shared by scene spawning and Studio's live mirrors.

use arcana_project::bevy_light::{Light, KIND};
use bevy::light::{gizmos::ShowLightGizmo, CascadeShadowConfigBuilder, RectLight};
use bevy::prelude::*;

pub fn read(def: &arcana_project::Entity) -> Option<Light> {
    let component = def.components.iter().find(|c| c.kind == KIND)?;
    Light::from_data(&component.data)
}

/// Keep the light on the scene entity so it follows its transform and motion.
pub fn attach(entity: &mut EntityWorldMut, def: &arcana_project::Entity) {
    if let Some(light) = read(def) {
        insert(entity, light);
    }
}

fn srgb([r, g, b]: [f64; 3]) -> Color {
    Color::srgb(r as f32, g as f32, b as f32)
}

/// Insert a new light or update one of the same kind.
pub fn insert(entity: &mut EntityWorldMut, light: Light) {
    let show_gizmo = match light {
        Light::Point {
            color,
            intensity,
            range,
            radius,
            shadow_maps_enabled,
            shadow_depth_bias,
            shadow_normal_bias,
            shadow_map_near_z,
            affects_lightmapped_mesh_diffuse,
            show_gizmo,
        } => {
            entity.insert(PointLight {
                color: srgb(color),
                intensity: intensity as f32,
                range: range as f32,
                radius: radius as f32,
                shadow_maps_enabled,
                shadow_depth_bias: shadow_depth_bias as f32,
                shadow_normal_bias: shadow_normal_bias as f32,
                shadow_map_near_z: shadow_map_near_z as f32,
                affects_lightmapped_mesh_diffuse,
                ..default()
            });
            show_gizmo
        }
        Light::Spot {
            color,
            intensity,
            range,
            inner_degrees,
            outer_degrees,
            radius,
            shadow_maps_enabled,
            shadow_depth_bias,
            shadow_normal_bias,
            shadow_map_near_z,
            affects_lightmapped_mesh_diffuse,
            show_gizmo,
        } => {
            entity.insert(SpotLight {
                color: srgb(color),
                intensity: intensity as f32,
                range: range as f32,
                inner_angle: (inner_degrees as f32).to_radians(),
                outer_angle: (outer_degrees as f32).to_radians(),
                radius: radius as f32,
                shadow_maps_enabled,
                shadow_depth_bias: shadow_depth_bias as f32,
                shadow_normal_bias: shadow_normal_bias as f32,
                shadow_map_near_z: shadow_map_near_z as f32,
                affects_lightmapped_mesh_diffuse,
                ..default()
            });
            show_gizmo
        }
        Light::Directional {
            color,
            illuminance,
            shadow_maps_enabled,
            shadow_depth_bias,
            shadow_normal_bias,
            affects_lightmapped_mesh_diffuse,
            cascades,
            show_gizmo,
        } => {
            // The builder asserts its input constraints even outside debug builds.
            if !cascades.valid() {
                return;
            }
            let config = CascadeShadowConfigBuilder {
                num_cascades: cascades.num_cascades,
                minimum_distance: cascades.minimum_distance as f32,
                maximum_distance: cascades.maximum_distance as f32,
                first_cascade_far_bound: cascades.first_cascade_far_bound as f32,
                overlap_proportion: cascades.overlap_proportion as f32,
            }
            .build();
            entity.insert((
                DirectionalLight {
                    color: srgb(color),
                    illuminance: illuminance as f32,
                    shadow_maps_enabled,
                    shadow_depth_bias: shadow_depth_bias as f32,
                    shadow_normal_bias: shadow_normal_bias as f32,
                    affects_lightmapped_mesh_diffuse,
                    ..default()
                },
                config,
            ));
            show_gizmo
        }
        Light::Rect {
            color,
            intensity,
            range,
            width,
            height,
            show_gizmo,
        } => {
            entity.insert(RectLight {
                color: srgb(color),
                intensity: intensity as f32,
                range: range as f32,
                width: width as f32,
                height: height as f32,
            });
            show_gizmo
        }
    };
    if show_gizmo {
        entity.insert(ShowLightGizmo::default());
    } else {
        entity.remove::<ShowLightGizmo>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::{Component, EntityId};
    use serde_json::{json, Value};

    fn lamp(data: Value) -> arcana_project::Entity {
        arcana_project::Entity {
            id: EntityId("lamp".into()),
            prefab: None,
            components: vec![Component {
                kind: KIND.into(),
                data,
            }],
        }
    }

    #[test]
    fn attaches_point_in_place_without_resetting_pose() {
        let mut world = World::new();
        let pose = Transform::from_xyz(1.0, 2.0, 3.0);
        let mut entity = world.spawn(pose);
        let point = lamp(json!({"kind":"point","color":[0.5,1,0],"intensity":350,"range":7}));
        attach(&mut entity, &point);
        assert_eq!(entity.get::<Transform>(), Some(&pose));
        let light = entity.get::<PointLight>().unwrap();
        assert_eq!(light.color, Color::srgb(0.5, 1.0, 0.0));
        assert_eq!((light.intensity, light.range), (350.0, 7.0));
        assert!(!light.shadow_maps_enabled);
    }

    #[test]
    fn converts_spot_angles_and_directional_illuminance() {
        let mut world = World::new();
        let mut entity = world.spawn_empty();
        let spot = lamp(json!({"kind":"spot","inner_degrees":15,"outer_degrees":35}));
        attach(&mut entity, &spot);
        let light = entity.get::<SpotLight>().unwrap();
        assert_eq!(light.inner_angle, 15_f32.to_radians());
        assert_eq!(light.outer_angle, 35_f32.to_radians());
        assert!(!light.shadow_maps_enabled);

        let mut entity = world.spawn_empty();
        let sun = lamp(json!({"kind":"directional","illuminance":12000}));
        attach(&mut entity, &sun);
        let light = entity.get::<DirectionalLight>().unwrap();
        assert_eq!(light.illuminance, 12000.0);
        assert!(!light.shadow_maps_enabled);
    }

    #[test]
    fn ignores_missing_and_invalid_lights() {
        let mut world = World::new();
        let mut entity = world.spawn_empty();
        let mut def = lamp(json!({"kind":"point","range":-1}));
        attach(&mut entity, &def);
        def.components.clear();
        attach(&mut entity, &def);
        assert!(!entity.contains::<PointLight>());
        assert!(!entity.contains::<Transform>());
    }
}
