//! In-process Bevy demonstrations, scoped to the same camera and lifetime as scene HUDs.
use crate::bevy_hud::HudRoot;
use arcana_project::{bevy_lab, Scene};
use bevy::{prelude::*, ui::FocusPolicy};

mod animation;
mod app_extra;
mod assets;
mod cameras;
mod devtools;
mod ecs_a;
mod ecs_b;
mod extra3d;
mod flat_extra;
mod gameplay;
mod headless;
mod large;
mod layout;
mod lifecycle;
mod lighting;
mod math;
mod materials;
mod picking;
mod postfx;
mod reflection;
mod remote;
mod shaders;
mod sound;
mod stepping;
mod stress;
mod tasks;
mod textedit;
mod typography;
mod ui_fx;
mod usage;
mod widgets;
mod window;

#[derive(Component)]
pub struct LabRoot;

pub fn plugin(app: &mut App) {
    animation::plugin(app);
    app_extra::plugin(app);
    cameras::plugin(app);
    devtools::plugin(app);
    extra3d::plugin(app);
    flat_extra::plugin(app);
    gameplay::plugin(app);
    headless::plugin(app);
    large::plugin(app);
    layout::plugin(app);
    lighting::plugin(app);
    math::plugin(app);
    materials::plugin(app);
    picking::plugin(app);
    postfx::plugin(app);
    shaders::plugin(app);
    sound::plugin(app);
    stepping::plugin(app);
    stress::plugin(app);
    textedit::plugin(app);
    typography::plugin(app);
    ui_fx::plugin(app);
    usage::plugin(app);
    widgets::plugin(app);
    window::plugin(app);
}

fn visual(id: &str, root: Entity, commands: &mut Commands) -> bool {
    layout::spawn(id, root, commands)
        || animation::spawn(id, root, commands)
        || app_extra::spawn(id, root, commands)
        || cameras::spawn(id, root, commands)
        || devtools::spawn(id, root, commands)
        || extra3d::spawn(id, root, commands)
        || flat_extra::spawn(id, root, commands)
        || gameplay::spawn(id, root, commands)
        || headless::spawn(id, root, commands)
        || large::spawn(id, root, commands)
        || lighting::spawn(id, root, commands)
        || math::spawn(id, root, commands)
        || materials::spawn(id, root, commands)
        || picking::spawn(id, root, commands)
        || postfx::spawn(id, root, commands)
        || shaders::spawn(id, root, commands)
        || sound::spawn(id, root, commands)
        || stepping::spawn(id, root, commands)
        || stress::spawn(id, root, commands)
        || textedit::spawn(id, root, commands)
        || typography::spawn(id, root, commands)
        || ui_fx::spawn(id, root, commands)
        || usage::spawn(id, root, commands)
        || widgets::spawn(id, root, commands)
        || window::spawn(id, root, commands)
}

fn trace(id: &str) -> Option<String> {
    lifecycle::run(id)
        .or_else(|| ecs_a::run(id))
        .or_else(|| ecs_b::run(id))
        .or_else(|| tasks::run(id))
        .or_else(|| reflection::run(id))
        .or_else(|| remote::run(id))
        .or_else(|| assets::run(id))
}

pub fn spawn(commands: &mut Commands, camera: Entity, scene: &Scene) -> Option<Entity> {
    let component = scene.entities.iter().flat_map(|e| &e.components)
        .find(|c| c.kind == bevy_lab::KIND)?;
    let lab = bevy_lab::parse(&component.data)?;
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
    let text = if visual(lab.id, root, commands) {
        lab.caption.to_owned()
    } else if let Some(output) = trace(lab.id) {
        info!("Bevy {}: {output}", lab.id);
        format!("{}\n{}\n\n{}", lab.id, lab.caption, output)
    } else {
        commands.entity(root).despawn();
        return None;
    };
    commands.spawn((
        ChildOf(root),
        ZIndex(100),
        Node {
            position_type: PositionType::Absolute,
            top: percent(2),
            left: percent(6),
            width: percent(88),
            padding: UiRect::all(px(10)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
        Text::new(text),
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
        app.add_plugins(MinimalPlugins)
            .init_resource::<bevy::picking::pointer::PointerMap>()
            .init_resource::<Assets<GizmoAsset>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<TextureAtlasLayout>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>();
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
