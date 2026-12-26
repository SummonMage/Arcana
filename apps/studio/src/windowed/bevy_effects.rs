//! Mirror revision-scoped drawings and screen sprites, keeping mesh-local
//! effects attached when the editor reuses an existing mesh entity.
use super::{chat, project_lifecycle::FileMenu, settings::SettingsView, Editor, LiveSubject};
use arcana_runtime::{
    bevy_controls::{BevyControls, ControlsBlocked},
    bevy_gizmo::BevyGizmo,
    bevy_sprite,
    scene::parse_transform,
};
use arcana_studio::{input::camera::SceneCameraEntity, session::StudioSession};
use bevy::prelude::*;

#[derive(Component)]
pub(super) struct Drawing;

pub(super) fn sync(
    mut commands: Commands,
    session: Res<StudioSession>,
    editor: Res<Editor>,
    settings: Res<SettingsView>,
    menu: Res<FileMenu>,
    keys: Res<ButtonInput<KeyCode>>,
    mut blocked: ResMut<ControlsBlocked>,
    cameras: Query<Entity, With<SceneCameraEntity>>,
    roots: Query<Entity, Or<(With<Drawing>, With<bevy_sprite::SpriteRoot>)>>,
    subjects: Query<(Entity, &LiveSubject), With<super::bevy_mesh::AuthoredMesh>>,
    mut shown: Local<Option<(Entity, u64)>>,
) {
    blocked.0 = editor.modeling.open
        || editor.chat().chat_focus
        || chat::history_open(&editor)
        || settings.is_open()
        || menu.active()
        || editor.pending.is_some()
        || keys.any_pressed([
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ]);
    let key = cameras
        .single()
        .ok()
        .filter(|_| !editor.modeling.open)
        .map(|camera| (camera, session.revision()));
    if *shown == key && !session.is_changed() {
        return;
    }
    *shown = key;
    for root in &roots {
        commands.entity(root).despawn();
    }
    let Some((camera, _)) = key else { return };
    let Some(scene) = session.scene() else { return };
    bevy_sprite::spawn(&mut commands, camera, scene);
    let meshes: std::collections::HashMap<_, _> = subjects
        .iter()
        .map(|(id, subject)| (&subject.0, id))
        .collect();
    for entity in &scene.entities {
        let data = |kind: &str| {
            entity
                .components
                .iter()
                .rev()
                .find(|c| c.kind == kind)
                .map(|c| &c.data)
        };
        let gizmo =
            data(arcana_project::bevy_gizmo::KIND).and_then(arcana_project::bevy_gizmo::parse);
        if let Some(id) = meshes.get(&entity.id) {
            let mut subject = commands.entity(*id);
            subject.remove::<(BevyControls, BevyGizmo)>();
            if let Some(controls) =
                data(arcana_project::bevy_controls::KIND).and_then(BevyControls::from_data)
            {
                subject.insert(controls);
            }
            if let Some(spec) = gizmo {
                subject.insert(BevyGizmo(spec));
            }
        } else if let Some(spec) = gizmo {
            let pose = data("Transform")
                .and_then(parse_transform)
                .unwrap_or_default();
            commands.spawn((
                Drawing,
                LiveSubject(entity.id.clone()),
                BevyGizmo(spec),
                pose,
            ));
        }
    }
}
