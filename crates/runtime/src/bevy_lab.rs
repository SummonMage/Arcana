//! In-process Bevy demonstrations, scoped to the same camera and lifetime as scene HUDs.
use crate::bevy_hud::HudRoot;
use arcana_project::{bevy_lab, Scene};
use bevy::{prelude::*, ui::FocusPolicy};

mod ecs_a;
mod ecs_b;
mod lifecycle;
mod reflection;
mod tasks;

#[derive(Component)]
pub struct LabRoot;

fn trace(id: &str) -> Option<String> {
    lifecycle::run(id)
        .or_else(|| ecs_a::run(id))
        .or_else(|| ecs_b::run(id))
        .or_else(|| tasks::run(id))
        .or_else(|| reflection::run(id))
}

pub fn spawn(commands: &mut Commands, camera: Entity, scene: &Scene) -> Option<Entity> {
    let component = scene.entities.iter().flat_map(|e| &e.components)
        .find(|c| c.kind == bevy_lab::KIND)?;
    let lab = bevy_lab::parse(&component.data)?;
    let output = trace(lab.id)?;
    info!("Bevy {}: {output}", lab.id);
    let root = commands.spawn((
        HudRoot,
        LabRoot,
        UiTargetCamera(camera),
        Transform::default(),
        Node {
            width: percent(100),
            height: percent(100),
            overflow: Overflow::clip(),
            ..default()
        },
        Pickable::IGNORE,
        FocusPolicy::Pass,
    )).id();
    commands.spawn((
        ChildOf(root),
        Node {
            position_type: PositionType::Absolute,
            top: percent(8),
            left: percent(6),
            width: percent(88),
            padding: UiRect::all(px(18)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
        Text::new(format!("{}\n{}\n\n{}", lab.id, lab.caption, output)),
        TextFont::from_font_size(18.),
        Pickable::IGNORE,
        FocusPolicy::Pass,
    ));
    Some(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_lab_materializes_and_cleans_up() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        let world = app.world_mut();
        let camera = world.spawn(Camera3d::default()).id();
        let mut ids = std::collections::HashSet::new();
        for &id in bevy_lab::IDS {
            assert!(ids.insert(id), "{id} registered twice");
            let scene: Scene = serde_json::from_value(serde_json::json!({
                "name":"lab", "entities":[{"id":"lab","components":[
                    {"kind":"BevyLab","data":{"id":id,"caption":"Example"}}
                ]}]
            })).unwrap();
            let root = spawn(&mut world.commands(), camera, &scene)
                .unwrap_or_else(|| panic!("missing runtime lab: {id}"));
            world.flush();
            assert_eq!(world.get::<UiTargetCamera>(root).unwrap().0, camera, "{id}");
            world.despawn(root);
            world.flush();
            assert!(world.get_entity(camera).is_ok());
            assert_eq!(world.query::<&LabRoot>().iter(world).count(), 0, "{id}");
        }
    }
}
