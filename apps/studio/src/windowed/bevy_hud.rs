//! Scene-authored HUD, rendered by the viewport camera rather than the editor UI camera.

use super::Editor;
#[cfg(test)]
pub(super) use arcana_runtime::bevy_hud::HudRoot;
use arcana_runtime::bevy_hud::HudSync;
use arcana_studio::{input::camera::SceneCameraEntity, session::StudioSession};
use bevy::prelude::*;

pub(super) fn sync(
    session: Res<StudioSession>,
    editor: Res<Editor>,
    hud: HudSync<SceneCameraEntity>,
) {
    // replace_project advances the revision even if the two scenes had the same revision.
    let scene = session.scene().filter(|_| !editor.modeling.open);
    hud.sync(scene, session.revision());
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_project::{bevy_hud::KIND, EntityId};
    use arcana_studio::{edit_history::EditSource, proposals::component};
    use bevy::ui::FocusPolicy;
    use serde_json::json;

    fn project(label: &str) -> StudioSession {
        let scene = serde_json::from_value(json!({
            "name": "demo",
            "entities": [{"id":"hud","components":[{"kind":KIND,"data":{"items":[
                {"text":label,"anchor":"bottom_right","offset":[12,20],"progress":{"value":0.25}}
            ]}}]}]
        }))
        .unwrap();
        StudioSession::from_scene(&scene).unwrap()
    }

    #[test]
    fn bevy_hud_follows_project_and_modeling_without_intercepting_input() {
        let mut app = App::new();
        app.init_resource::<Editor>()
            .insert_resource(project("First"))
            .add_systems(Update, sync);
        let camera = app.world_mut().spawn(SceneCameraEntity).id();
        app.update();
        let world = app.world_mut();
        let mut roots = world.query_filtered::<(Entity, &UiTargetCamera, &Node), With<HudRoot>>();
        let (first, target, node) = roots.single(world).unwrap();
        assert_eq!(target.0, camera);
        assert_eq!(node.overflow, Overflow::clip());
        let mut nodes = world.query::<(&Node, Option<&Pickable>, Option<&FocusPolicy>)>();
        assert!(nodes
            .iter(world)
            .any(|(node, ..)| node.width == percent(25)));
        for (_, pickable, focus) in nodes.iter(world) {
            let pickable = pickable.unwrap();
            assert!(!pickable.should_block_lower && !pickable.is_hoverable);
            assert_eq!(focus, Some(&FocusPolicy::Pass));
        }
        app.update();
        assert_eq!(roots.single(app.world()).unwrap().0, first);
        app.world_mut()
            .resource_mut::<StudioSession>()
            .replace_project(project("Second"));
        app.update();
        let world = app.world_mut();
        assert!(!world.entities().contains(first));
        assert_eq!(world.query::<&Text>().single(world).unwrap().0, "Second");
        world.resource_mut::<Editor>().modeling.open = true;
        app.update();
        assert!(nodes.iter(app.world()).next().is_none());
        app.world_mut().resource_mut::<Editor>().modeling.open = false;
        app.update();
        assert!(roots.single(app.world()).is_ok());
        let mut session = app.world_mut().resource_mut::<StudioSession>();
        let change = ChangeProposal::new(
            "edit",
            session.revision(),
            vec![Change::SetComponent {
                entity: EntityId("hud".into()),
                component: component(KIND, json!({"items":[{"text":"Edited"}]})),
            }],
        );
        session.apply(change, EditSource::Generated).unwrap();
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<&Text>().single(world).unwrap().0, "Edited");
        world
            .resource_mut::<StudioSession>()
            .set_scene("empty")
            .unwrap();
        app.update();
        assert!(nodes.iter(app.world()).next().is_none());
    }
}
