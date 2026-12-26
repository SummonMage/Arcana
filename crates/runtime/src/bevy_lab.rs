//! In-process Bevy demonstrations, scoped to the same camera and lifetime as scene HUDs.
use crate::bevy_hud::HudRoot;
use arcana_project::{bevy_lab, Scene};
use bevy::{prelude::*, ui::FocusPolicy};

mod advanced;
mod animation;
mod app_extra;
mod assets;
mod async_work;
mod cameras;
mod clusters;
mod compress;
mod compute;
mod devtools;
mod ecs_a;
mod ecs_b;
mod ecs_events;
mod ecs_motion;
mod ecs_tree;
mod extra3d;
mod feathers;
mod flat_extra;
mod foxes;
mod gameplay;
mod gltf;
pub use gltf::gltf_plugin;
mod headless;
mod large;
mod layout;
mod lifecycle;
mod lighting;
mod live_reflection;
mod live_swap;
mod math;
mod materials;
mod mesh_shader;
mod mobile;
pub use mobile::mobile_main;
mod pacing;
mod picking;
mod play_states;
mod postfx;
mod raytrace;
mod recovery;
mod scene_stress;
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
mod visualtools;
mod webasset;
mod widgets;
mod window;

#[derive(Component)]
pub struct LabRoot;

pub fn plugin(app: &mut App) {
    advanced::plugin(app);
    animation::plugin(app);
    app_extra::plugin(app);
    cameras::plugin(app);
    clusters::plugin(app);
    compress::plugin(app);
    compute::plugin(app);
    devtools::plugin(app);
    extra3d::plugin(app);
    feathers::plugin(app);
    flat_extra::plugin(app);
    foxes::plugin(app);
    gameplay::plugin(app);
    gltf::plugin(app);
    headless::plugin(app);
    large::plugin(app);
    layout::plugin(app);
    lighting::plugin(app);
    live_swap::plugin(app);
    math::plugin(app);
    materials::plugin(app);
    mesh_shader::plugin(app);
    mobile::plugin(app);
    pacing::plugin(app);
    picking::plugin(app);
    postfx::plugin(app);
    raytrace::plugin(app);
    recovery::plugin(app);
    ecs_a::plugin(app);
    ecs_b::plugin(app);
    ecs_events::plugin(app);
    ecs_motion::plugin(app);
    ecs_tree::plugin(app);
    play_states::plugin(app);
    live_reflection::plugin(app);
    async_work::plugin(app);
    tasks::plugin(app);
    assets::alter::plugin(app);
    assets::compound::plugin(app);
    assets::geometry::plugin(app);
    assets::loading::plugin(app);
    assets::sources::plugin(app);
    assets::sampling::plugin(app);
    assets::reload::plugin(app);
    assets::saving::plugin(app);
    remote::button::plugin(app);
    remote::live::plugin(app);
    scene_stress::plugin(app);
    shaders::plugin(app);
    sound::plugin(app);
    stepping::plugin(app);
    stress::plugin(app);
    textedit::plugin(app);
    typography::plugin(app);
    ui_fx::plugin(app);
    usage::plugin(app);
    visualtools::plugin(app);
    webasset::plugin(app);
    widgets::plugin(app);
    window::plugin(app);
}

fn visual(id: &str, root: Entity, commands: &mut Commands) -> bool {
    layout::spawn(id, root, commands)
        || advanced::spawn(id, root, commands)
        || animation::spawn(id, root, commands)
        || app_extra::spawn(id, root, commands)
        || cameras::spawn(id, root, commands)
        || clusters::spawn(id, root, commands)
        || compress::spawn(id, root, commands)
        || compute::spawn(id, root, commands)
        || devtools::spawn(id, root, commands)
        || extra3d::spawn(id, root, commands)
        || feathers::spawn(id, root, commands)
        || flat_extra::spawn(id, root, commands)
        || foxes::spawn(id, root, commands)
        || gameplay::spawn(id, root, commands)
        || gltf::spawn(id, root, commands)
        || headless::spawn(id, root, commands)
        || large::spawn(id, root, commands)
        || lighting::spawn(id, root, commands)
        || live_swap::spawn(id, root, commands)
        || math::spawn(id, root, commands)
        || materials::spawn(id, root, commands)
        || mesh_shader::spawn(id, root, commands)
        || mobile::spawn(id, root, commands)
        || pacing::spawn(id, root, commands)
        || picking::spawn(id, root, commands)
        || postfx::spawn(id, root, commands)
        || raytrace::spawn(id, root, commands)
        || recovery::spawn(id, root, commands)
        || ecs_a::spawn(id, root, commands)
        || ecs_b::spawn(id, root, commands)
        || ecs_events::spawn(id, root, commands)
        || ecs_motion::spawn(id, root, commands)
        || ecs_tree::spawn(id, root, commands)
        || play_states::spawn(id, root, commands)
        || live_reflection::spawn(id, root, commands)
        || async_work::spawn(id, root, commands)
        || tasks::spawn(id, root, commands)
        || assets::alter::spawn(id, root, commands)
        || assets::spawn(id, root, commands)
        || assets::compound::spawn(id, root, commands)
        || assets::geometry::spawn(id, root, commands)
        || assets::loading::spawn(id, root, commands)
        || assets::sources::spawn(id, root, commands)
        || assets::sampling::spawn(id, root, commands)
        || assets::reload::spawn(id, root, commands)
        || assets::saving::spawn(id, root, commands)
        || remote::button::spawn(id, root, commands)
        || remote::live::spawn(id, root, commands)
        || shaders::spawn(id, root, commands)
        || sound::spawn(id, root, commands)
        || stepping::spawn(id, root, commands)
        || stress::spawn(id, root, commands)
        || textedit::spawn(id, root, commands)
        || typography::spawn(id, root, commands)
        || ui_fx::spawn(id, root, commands)
        || usage::spawn(id, root, commands)
        || visualtools::spawn(id, root, commands)
        || webasset::spawn(id, root, commands)
        || widgets::spawn(id, root, commands)
        || window::spawn(id, root, commands)
}

fn trace(id: &str) -> Option<String> {
    if id == "no_std_library" {
        use arcana_bevy_delay::{advance, Delay, Ready};
        use core::time::Duration;
        let mut world = World::new();
        let entity = world.spawn(Delay(Duration::from_millis(100))).id();
        let ready = [25, 50, 25].map(|ms| {
            advance(&mut world, Duration::from_millis(ms));
            world.get::<Ready>(entity).is_some()
        });
        return Some(format!("Ready at 25 ms, 75 ms, 100 ms: {ready:?}"));
    }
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
    let text = if scene_stress::spawn(&lab, root, commands) || visual(lab.id, root, commands) {
        lab.caption.to_owned()
    } else if let Some(output) = trace(lab.id) {
        #[cfg(test)]
        commands.entity(root).insert(TraceOnly);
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
#[derive(Component)]
struct TraceOnly;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_lab_materializes_and_cleans_up() {
        let modes: std::collections::HashMap<_, _> = include_str!(
            "../../../checks/bevy-examples/queue.jsonl"
        ).lines().map(|line| {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            (row["id"].as_str().unwrap().to_owned(), row["mode"].as_str().unwrap().to_owned())
        }).collect();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), bevy::scene::ScenePlugin))
            .init_asset::<Font>()
            .init_resource::<bevy::picking::pointer::PointerMap>()
            .init_resource::<Assets<GizmoAsset>>()
            .init_asset::<Image>()
            .init_resource::<bevy::feathers::theme::UiTheme>()
            .init_resource::<bevy::feathers::controls::UnitsRegistry>()
            .init_resource::<bevy::input_focus::InputFocus>()
            .init_resource::<Assets<TextureAtlasLayout>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<ColorMaterial>>()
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
            if modes[id] == "visual" {
                assert!(world.get::<TraceOnly>(root).is_none(),
                    "{id} returned a text trace instead of a visual lab");
            }
            world.despawn(root);
            world.flush();
            assert!(world.get_entity(camera).is_ok());
            assert_eq!(world.query::<&LabRoot>().iter(world).count(), 0, "{id}");
        }
    }
}
