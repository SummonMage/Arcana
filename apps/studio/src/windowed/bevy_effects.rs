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

// Refresh before any lab reads input, including on the first frame of a shortcut.
pub(super) fn gate_controls(
    session: Res<StudioSession>,
    editor: Res<Editor>,
    settings: Res<SettingsView>,
    menu: Res<FileMenu>,
    keys: Res<ButtonInput<KeyCode>>,
    mut blocked: ResMut<ControlsBlocked>,
) {
    let active = |id: &str| session.scene().is_some_and(|scene| {
        scene.entities.iter().flat_map(|e| &e.components).any(|component| {
            component.kind == arcana_project::bevy_lab::KIND && component.data["id"] == id
        })
    });
    let clipboard_shortcut = keys.any_just_pressed([
        KeyCode::KeyA, KeyCode::KeyC, KeyCode::KeyV, KeyCode::KeyX,
    ]) && active("clipboard");
    blocked.0 = editor.modeling.open
        || editor.chat().chat_focus
        || chat::history_open(&editor)
        || settings.is_open()
        || menu.active()
        || editor.pending.is_some()
        || (!clipboard_shortcut && keys.any_pressed([KeyCode::SuperLeft, KeyCode::SuperRight]))
        || (keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
            && !clipboard_shortcut
            && !(keys.any_just_pressed([KeyCode::Numpad1, KeyCode::Numpad3, KeyCode::Numpad7])
                && active("free_camera_controller"))
            && !(keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
                && keys.just_pressed(KeyCode::KeyA)
                && session.scene().is_some_and(|scene| {
                    scene
                        .entities
                        .iter()
                        .flat_map(|e| &e.components)
                        .any(|component| {
                            component.kind == "BevyControls"
                                && component.data["input"] == "modifiers"
                        })
                })));
}

pub(super) fn sync(
    mut commands: Commands,
    session: Res<StudioSession>,
    editor: Res<Editor>,
    cameras: Query<Entity, With<SceneCameraEntity>>,
    roots: Query<Entity, Or<(With<Drawing>, With<bevy_sprite::SpriteRoot>,
        With<arcana_runtime::bevy_flat::FlatCamera>)>>,
    subjects: Query<(Entity, &LiveSubject), With<super::bevy_mesh::AuthoredMesh>>,
    mut shown: Local<Option<(Entity, u64)>>,
) {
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
    arcana_runtime::bevy_flat::spawn(&mut commands, camera, scene);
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
            if let Some(controls) =
                data(arcana_project::bevy_controls::KIND).and_then(BevyControls::from_data)
            {
                subject.insert(controls);
            } else {
                subject.remove::<BevyControls>();
            }
            if let Some(spec) = gizmo {
                subject.insert(BevyGizmo(spec));
            } else {
                subject.remove::<BevyGizmo>();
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn live_input_and_drawing_follow_mesh_lifecycle_and_respect_text_entry() {
        let scene = serde_json::from_value::<arcana_project::Scene>(json!({
            "name":"demo","entities":[{"id":"demo","components":[
                {"kind":"BevyMesh","data":{"shape":"sphere"}},
                {"kind":"BevyGizmo","data":{"kind":"axes","length":1}},
                {"kind":"BevyControls","data":{"bindings":[{"key":"Space","toggle_visibility":true}]}},
                {"kind":"BevySprite","data":{"size":[32,32],"shape":"square"}}
            ]}]
        })).unwrap();
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<GizmoAsset>>()
            .init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ControlsBlocked>()
            .init_resource::<Editor>()
            .init_resource::<SettingsView>()
            .init_resource::<FileMenu>()
            .insert_resource(StudioSession::from_scene(&scene).unwrap())
            .add_plugins(arcana_runtime::bevy_gizmo::BevyGizmoPlugin)
            .add_systems(
                Update,
                (
                    super::super::bevy_mesh::sync,
                    gate_controls,
                    sync,
                    arcana_runtime::bevy_controls::update,
                )
                    .chain(),
            );
        app.world_mut().spawn(SceneCameraEntity);
        app.update();
        app.update();
        let world = app.world_mut();
        let mesh = world
            .query_filtered::<Entity, (With<Mesh3d>, With<BevyControls>, With<Gizmo>)>()
            .single(world)
            .unwrap();
        assert_eq!(
            world
                .query::<&bevy_sprite::SpriteRoot>()
                .iter(world)
                .count(),
            1
        );
        world.resource_mut::<Editor>().chat_mut().chat_focus = true;
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Space);
        app.update();
        assert_ne!(
            app.world().get::<Visibility>(mesh),
            Some(&Visibility::Hidden)
        );
        app.world_mut()
            .resource_mut::<Editor>()
            .chat_mut()
            .chat_focus = false;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Space);
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(mesh),
            Some(&Visibility::Hidden)
        );
        let mut session = StudioSession::new();
        session.set_scene("empty").unwrap();
        app.insert_resource(session);
        app.update();
        assert!(app.world().get_entity(mesh).is_err());
        let world = app.world_mut();
        assert_eq!(
            world
                .query::<&bevy_sprite::SpriteRoot>()
                .iter(world)
                .count(),
            0
        );
    }
}
