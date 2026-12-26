//! Preview authored motion without feeding the displayed transform back into the scene.

use std::collections::HashMap;

use arcana_project::{bevy_motion::Motion, EntityId};
use arcana_runtime::{
    bevy_motion::{motion_for, sample_since},
    scene::parse_transform,
};
use bevy::prelude::*;

use super::{LiveSubject, StudioSession};

pub(super) fn sync(
    session: Res<StudioSession>,
    time: Res<Time>,
    mut tracks: Local<HashMap<EntityId, (Transform, Motion)>>,
    mut started: Local<HashMap<EntityId, f64>>,
    mut subjects: Query<(&LiveSubject, &mut Transform)>,
) {
    if session.is_changed() {
        let previous = std::mem::take(&mut *tracks);
        let mut restore = HashMap::new();
        for entity in session.scene().into_iter().flat_map(|s| &s.entities) {
            let motion = motion_for(entity);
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
                if previous.get(&entity.id).map(|(_, track)| &track.path) != Some(&motion.path) {
                    started.insert(entity.id.clone(), time.elapsed_secs_f64());
                }
                tracks.insert(entity.id.clone(), (base, motion));
            } else {
                // Undo/removal: restore the current authored pose, not a stale snapshot.
                restore.insert(&entity.id, base);
            }
        }
        started.retain(|id, _| tracks.contains_key(id));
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
            let seconds = time.elapsed_secs_f64();
            *pose = sample_since(*base, motion, seconds, seconds - started[&subject.0]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_project::bevy_motion::KIND;
    use arcana_studio::{edit_history::EditSource, proposals::component};
    use serde_json::json;
    use std::time::Duration;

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
