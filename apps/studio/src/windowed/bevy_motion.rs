//! Preview authored motion without feeding the displayed transform back into the scene.

use std::collections::HashMap;

use arcana_project::{
    bevy_motion::{Motion, KIND},
    EntityId,
};
use arcana_runtime::scene::parse_transform;
use bevy::prelude::*;

use super::{LiveSubject, StudioSession};

pub(super) fn sync(
    session: Res<StudioSession>,
    time: Res<Time>,
    mut tracks: Local<HashMap<EntityId, (Transform, Motion)>>,
    mut subjects: Query<(&LiveSubject, &mut Transform)>,
) {
    if session.is_changed() {
        let previous = std::mem::take(&mut *tracks);
        let mut restore = HashMap::new();
        for entity in session.scene().into_iter().flat_map(|s| &s.entities) {
            let motion = entity
                .components
                .iter()
                .rev()
                .find(|c| c.kind == KIND)
                .and_then(|c| Motion::from_data(&c.data));
            if motion.is_none() && !previous.contains_key(&entity.id) {
                continue;
            }
            let base = entity
                .components
                .iter()
                .rev()
                .filter(|c| c.kind == "Transform")
                .find_map(|c| parse_transform(&c.data))
                .unwrap_or_default();
            if let Some(motion) = motion {
                tracks.insert(entity.id.clone(), (base, motion));
            } else {
                // Undo/removal: restore the current authored pose, not a stale snapshot.
                restore.insert(&entity.id, base);
            }
        }
        if !restore.is_empty() {
            for (subject, mut pose) in &mut subjects {
                if let Some(base) = restore.get(&subject.0) {
                    *pose = *base;
                }
            }
        }
    }
    if tracks.is_empty() {
        return;
    }
    for (subject, mut pose) in &mut subjects {
        if let Some((base, motion)) = tracks.get(&subject.0) {
            *pose = sample(*base, motion, time.elapsed_secs_f64());
        }
    }
}

// Reduce in f64 before converting to Bevy's f32 to keep long previews smooth.
fn phase(seconds: f64, hz: f64) -> f32 {
    ((seconds * hz).fract() * std::f64::consts::TAU) as f32
}

fn rotation(seconds: f64, axis: [f32; 3], degrees_per_second: f32) -> Quat {
    Quat::from_axis_angle(
        Vec3::from_array(axis).normalize(),
        phase(seconds, f64::from(degrees_per_second) / 360.0),
    )
}

fn sample(mut pose: Transform, motion: &Motion, seconds: f64) -> Transform {
    if let Some(orbit) = &motion.orbit {
        let center = Vec3::from_array(orbit.center);
        let turn = rotation(seconds, orbit.axis, orbit.degrees_per_second);
        pose.translation = center + turn * (pose.translation - center);
    }
    if let Some(spin) = &motion.spin {
        pose.rotation *= rotation(seconds, spin.axis, spin.degrees_per_second);
    }
    if let Some(bob) = &motion.bob {
        let offset = bob.amplitude * phase(seconds, bob.hz.into()).sin();
        pose.translation += Vec3::from_array(bob.axis).normalize() * offset;
    }
    if let Some(breathe) = &motion.breathe {
        pose.scale *= 1.0 + breathe.amplitude * phase(seconds, breathe.hz.into()).sin();
    }
    pose
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_studio::{edit_history::EditSource, proposals::component};
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn composes_world_orbit_and_bob_with_local_spin_and_relative_scale() {
        let motion = Motion::from_data(&json!({
            "orbit":{"center":[1,0,0],"axis":[0,2,0],"degrees_per_second":90},
            "spin":{"axis":[0,0,3],"degrees_per_second":-90},
            "bob":{"axis":[4,0,0],"amplitude":2,"hz":0.25},
            "breathe":{"amplitude":0.25,"hz":0.75}
        }))
        .unwrap();
        let base = Transform::from_xyz(4.0, 1.0, 0.0)
            .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::new(2.0, 3.0, 4.0));
        let pose = sample(base, &motion, 1.0);
        assert!(pose
            .translation
            .abs_diff_eq(Vec3::new(3.0, 1.0, -3.0), 1e-5));
        assert!((pose.rotation * Vec3::X).abs_diff_eq(Vec3::NEG_Z, 1e-5));
        assert_eq!(pose.scale, base.scale * 0.75);
        assert_eq!(sample(base, &motion, 4.0), base);
    }

    #[test]
    fn repeated_updates_do_not_drift_or_edit_the_scene_and_undo_restores_pose() {
        let id = EntityId("light".into());
        let mut session = StudioSession::from_scene(&arcana_project::Scene {
            name: "main".into(),
            entities: vec![arcana_project::Entity {
                id: id.clone(),
                prefab: None,
                components: vec![component("Transform", json!({"translation":[1,2,3]}))],
            }],
        })
        .unwrap();
        session
            .apply(
                ChangeProposal::new(
                    "animate",
                    session.revision(),
                    vec![Change::SetComponent {
                        entity: id.clone(),
                        component: component(KIND, json!({"bob":{"amplitude":2,"hz":1}})),
                    }],
                ),
                EditSource::Generated,
            )
            .unwrap();
        let authored = session.scene().cloned();
        let mut time = Time::<()>::default();
        time.advance_by(Duration::from_millis(250));
        let mut app = App::new();
        app.insert_resource(session)
            .insert_resource(time)
            .add_systems(Update, sync);
        let subject = app
            .world_mut()
            .spawn((LiveSubject(id.clone()), Transform::default()))
            .id();
        let pose = |app: &App| *app.world().get::<Transform>(subject).unwrap();
        app.update();
        app.update();
        assert_eq!(pose(&app), Transform::from_xyz(1.0, 4.0, 3.0));
        assert_eq!(
            app.world().resource::<StudioSession>().scene(),
            authored.as_ref()
        );
        app.world_mut()
            .resource_mut::<StudioSession>()
            .undo()
            .unwrap();
        app.update();
        assert_eq!(pose(&app), Transform::from_xyz(1.0, 2.0, 3.0));
        app.world_mut()
            .resource_mut::<StudioSession>()
            .redo()
            .unwrap();
        app.update();
        assert_eq!(pose(&app), Transform::from_xyz(1.0, 4.0, 3.0));

        // Removing motion and resizing together restores the new authored scale.
        let mut session = app.world_mut().resource_mut::<StudioSession>();
        let remove = ChangeProposal::new(
            "stop",
            session.revision(),
            vec![
                Change::SetComponent {
                    entity: id.clone(),
                    component: component(
                        "Transform",
                        json!({"translation":[1,2,3],"scale":[4,5,6]}),
                    ),
                },
                Change::RemoveComponent {
                    entity: id,
                    kind: KIND.into(),
                },
            ],
        );
        session.apply(remove, EditSource::Generated).unwrap();
        app.update();
        assert_eq!(
            pose(&app),
            Transform::from_xyz(1.0, 2.0, 3.0).with_scale(Vec3::new(4.0, 5.0, 6.0))
        );
    }
}
