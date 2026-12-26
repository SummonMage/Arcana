//! Search the embedded inventory; never execute reference code or open a
//! chat-supplied path. Example operations use Studio's normal edit protocol.
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;

mod advanced;
mod animation;
mod app_extra;
mod assets;
mod cameras;
mod clusters;
mod compress;
mod compute;
mod devtools;
mod ecs_a;
mod ecs_b;
mod extra3d;
mod feathers;
mod flat;
mod flat_extra;
mod foxes;
mod gameplay;
mod gltf;
mod headless;
mod inputs;
mod large;
mod layout;
mod lifecycle;
mod lighting;
mod live_swap;
mod math;
mod materials;
mod mesh_shader;
mod mobile;
mod movement;
mod pacing;
mod picking;
mod postfx;
mod raytrace;
mod recovery;
mod reflection;
mod remote;
mod scenes;
mod shaders;
mod sound;
mod sprites;
mod stepping;
mod stress;
mod tasks;
mod text_gizmos;
mod textedit;
mod typography;
mod ui_fx;
mod usage;
mod visualtools;
mod webasset;
mod widgets;
mod window;

fn lab(id: &str, caption: &str) -> Value {
    json!([{"op":"createEntity","id":"example-lab","components":[
        {"kind":"BevyLab","data":{"id":id,"caption":caption}}
    ]}])
}

#[test]
fn every_registered_lab_round_trips_through_the_catalogue() {
    for &id in arcana_project::bevy_lab::IDS {
        assert!(ids().any(|entry| entry == id), "{id} missing from queue");
        let ops = starter(id).unwrap_or_else(|| panic!("no starter for {id}"));
        let labs: Vec<_> = ops.as_array().unwrap().iter()
            .filter_map(|op| op["components"].as_array())
            .flatten()
            .filter(|c| c["kind"] == arcana_project::bevy_lab::KIND)
            .collect();
        assert_eq!(labs.len(), 1, "incorrect dispatch for {id}");
        let lab = arcana_project::bevy_lab::parse(&labs[0]["data"]).unwrap();
        assert_eq!(lab.id, id);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Search {
    query: String,
}

#[derive(Deserialize)]
struct Reference {
    id: String,
    prompt: String,
    category: String,
    expected: String,
    reference: String,
    requires: Vec<String>,
    required_features: Vec<String>,
}

fn catalogue() -> &'static [Reference] {
    static ROWS: OnceLock<Vec<Reference>> = OnceLock::new();
    ROWS.get_or_init(|| {
        include_str!("../../../../checks/bevy-examples/queue.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).expect("checked Bevy reference"))
            .collect()
    })
}

#[cfg(test)]
pub(super) fn ids() -> impl Iterator<Item = &'static str> {
    catalogue().iter().map(|row| row.id.as_str())
}

/// Explicit local command. Ordinary messages still go to the selected agent.
pub(super) fn local_request(request: &str) -> Result<&'static str, String> {
    let query = request.strip_prefix("/example ").unwrap_or("").trim();
    catalogue()
        .iter()
        .find(|row| query == row.id || query == row.prompt)
        .map(|row| row.id.as_str())
        .ok_or_else(|| "Use /example followed by an exact Bevy example ID or catalogue prompt.".into())
}

pub(super) fn lookup(search: Search) -> Result<Value, String> {
    let query = search.query.trim().to_ascii_lowercase();
    if query.is_empty() || query.len() > 128 {
        return Err("Use a Bevy example ID or 1–128 bytes of search text".into());
    }
    let mut matches = Vec::new();
    for row in catalogue() {
        if row.id.eq_ignore_ascii_case(&query) || row.reference.eq_ignore_ascii_case(&query) {
            matches = vec![(0, row)];
            break;
        }
        let text = format!("{} {} {}", row.id, row.category, row.expected).to_ascii_lowercase();
        if query.split_whitespace().all(|word| text.contains(word)) {
            matches.push((if row.id.contains(&query) { 1 } else { 2 }, row));
        }
    }
    matches.sort_by_key(|(score, _)| *score);
    let rows: Vec<_> = matches
        .iter()
        .take(5)
        .map(|(_, row)| {
            let mut value = json!({"id":row.id, "goal":row.expected, "reference":row.reference,
            "requires":row.requires, "features":row.required_features});
            if matches.len() == 1 {
                value["starterOperations"] = starter(&row.id).unwrap_or(Value::Null);
            }
            value
        })
        .collect();
    Ok(json!({"total":matches.len(), "examples":rows,
        "note":"Unverified references. Query one ID for a partial starter if available. A goal is not an editable schema or proof of parity."}))
}

pub(super) fn starter(id: &str) -> Option<Value> {
    if id == "no_std_library" {
        return Some(lab(id, "Host a no_std Bevy ECS library and advance a 100 ms delay."));
    }
    let mut operations = Vec::new();
    let mut add = |components: Value| {
        let index = operations.len();
        operations.push(
            json!({"op":"createEntity","id":format!("demo-{index}"),"components":components}),
        );
    };
    let mesh = json!({"kind":"BevyMesh","data":{"shape":"cuboid","color":[0.18,0.62,0.96]}});
    match id {
        "easing_functions" => {
            for (i, ease) in [
                "linear",
                "quad_in",
                "quad_out",
                "sine_in_out",
                "cubic_in_out",
                "smoothstep",
                "bounce_out",
            ]
            .iter()
            .enumerate()
            {
                let y = (3.0 - i as f32) * 0.55;
                add(json!([
                    {"kind":"Transform","data":{"translation":[0,y,0],"scale":[0.4,0.4,0.4]}},
                    {"kind":"BevyMesh","data":{"shape":"sphere","color":[0.2+i as f32*0.1,0.65,1],"unlit":true}},
                    {"kind":"BevyMotion","data":{"path":{"points":[[-2,0,0],[2,0,0]],"seconds":1.6,"ease":ease}}}
                ]));
            }
        }
        "3d_shapes" => {
            let shapes =
                [
                    "cuboid",
                    "sphere",
                    "cylinder",
                    "cone",
                    "torus",
                    "capsule",
                    "tetrahedron",
                    "frustum",
                    "ico_sphere",
                ];
            for (i, shape) in shapes.iter().enumerate() {
                let x = (i % 3) as f32 - 1.;
                let y = 1. - (i / 3) as f32;
                add(json!([
                    {"kind":"Transform","data":{"translation":[x*1.5,y*1.5,0],"scale":[1,1,1.0]}},
                    {"kind":"BevyMesh","data":{"shape":shape,"color":[0.6+x*0.3,0.6+y*0.3,0.9]}}
                ]));
            }
        }
        "rotation" => {
            return Some(lab(
                id,
                "Up arrow: move forward • Left / Right arrows: turn\nLeft and bottom snap to face you • Right turns 45°/s, top turns 90°/s",
            ));
        }
        "3d_rotation" | "animated_transform" | "scale" | "translation" | "transform" => {
            let data = match id {
                "scale" => json!({"breathe":{"amplitude":0.45,"hz":0.6}}),
                "translation" => json!({"bob":{"axis":[1,0,0],"amplitude":2,"hz":0.25}}),
                "animated_transform" | "transform" => {
                    json!({"spin":{"degrees_per_second":70},"bob":{"amplitude":1,"hz":0.4}})
                }
                _ => json!({"spin":{"degrees_per_second":90}}),
            };
            add(json!([mesh,{"kind":"BevyMotion","data":data}]));
        }
        "keyboard_input" => add(
            json!([mesh,{"kind":"BevyHud","data":{"items":[{"text":"Arrows: move   Space: toggle visibility"}]}},
            {"kind":"BevyControls","data":{"input":"keyboard","bindings":[
            {"key":"ArrowLeft","translate":[-2,0,0]},{"key":"ArrowRight","translate":[2,0,0]},
            {"key":"Space","toggle_visibility":true}],"translation_bounds":{"min":[-4,-4,-4],"max":[4,4,4]}}}]),
        ),
        "gradients" | "animated_ui" => {
            let mut data = json!({"size":[112,64],"color":[0.2,0.8,1,1]});
            match id {
                "gradients" => data["gradient"] = json!([1, 0.2, 0.5, 1]),
                "animated_ui" => data["spin"] = json!(45),
                _ => {}
            }
            add(json!([{"kind":"BevySprite","data":data}]));
        }
        "3d_gizmos" | "axes" | "transform_gizmo" | "lines" | "cubic_splines" | "wireframe" => {
            let data = match id {
                "axes" | "transform_gizmo" => json!({"kind":"axes","length":2}),
                "lines" => {
                    json!({"kind":"line","start":[-2,0,0],"end":[2,1,0],"end_color":[0,1,1]})
                }
                "cubic_splines" => {
                    json!({"kind":"bezier","points":[[-2,0,0],[-1,3,0],[1,-3,0],[2,0,0]]})
                }
                "wireframe" => json!({"kind":"cuboid","size":[2,2,2]}),
                _ => json!({"kind":"grid","cells":[12,12],"spacing":0.5}),
            };
            add(json!([{"kind":"BevyGizmo","data":data}]));
        }
        "pbr" | "specular_tint" | "clearcoat" | "blend_modes" | "transparency_3d" => {
            for i in 0..3 {
                let mut data =
                    json!({"shape":"sphere","color":[0.8,0.28,0.15],"roughness":0.1+0.35*i as f32});
                match id {
                    "clearcoat" => data["clearcoat"] = json!(i as f32 * 0.5),
                    "specular_tint" => data["specular_tint"] = json!([0.1, 0.4, 1]),
                    "blend_modes" | "transparency_3d" => {
                        data["alpha"] = json!(0.25 + 0.3 * i as f32);
                        if id == "blend_modes" {
                            data["alpha_mode"] = json!(["blend", "add", "multiply"][i]);
                        }
                    }
                    _ => data["metallic"] = json!(i as f32 * 0.5),
                }
                add(
                    json!([{"kind":"Transform","data":{"translation":[(i as f32-1.)*1.4,0,0]}},{"kind":"BevyMesh","data":data}]),
                );
            }
        }
        "tonemapping" | "bloom_3d" => {
            add(json!([{"kind":"BevyCamera","data":{"tonemapping":"agx","bloom_intensity":0.3}}]));
            add(
                json!([{"kind":"BevyMesh","data":{"shape":"torus","emissive":[0.1,0.8,1],"emissive_strength":10}}]),
            );
        }
        "spotlight" | "light_gizmos" => {
            let kind = if id == "spotlight" { "spot" } else { "point" };
            add(json!([mesh]));
            add(json!([{"kind":"Transform","data":{"translation":[0,0,3]}},
                {"kind":"BevyLight","data":{"kind":kind,"shadow_maps_enabled":true,
                    "radius":0.25,"show_gizmo":id=="light_gizmos"}}]));
        }
        "text" | "text_background_colors" | "transparency_ui" | "borders" => {
            add(
                json!([{"kind":"BevyHud","data":{"items":[{"anchor":"top_center","text":"Arcana","font_size":24,
                "background":[0.12,0.18,0.35,0.65],"radius":12,"padding":16}]}}]),
            );
        }
        _ => {
            return inputs::starter(id)
                .or_else(|| lifecycle::starter(id))
                .or_else(|| ecs_a::starter(id))
                .or_else(|| ecs_b::starter(id))
                .or_else(|| tasks::starter(id))
                .or_else(|| reflection::starter(id))
                .or_else(|| assets::starter(id))
                .or_else(|| layout::starter(id))
                .or_else(|| typography::starter(id))
                .or_else(|| ui_fx::starter(id))
                .or_else(|| widgets::starter(id))
                .or_else(|| animation::starter(id))
                .or_else(|| advanced::starter(id))
                .or_else(|| cameras::starter(id))
                .or_else(|| compress::starter(id))
                .or_else(|| compute::starter(id))
                .or_else(|| mobile::starter(id))
                .or_else(|| flat_extra::starter(id))
                .or_else(|| foxes::starter(id))
                .or_else(|| math::starter(id))
                .or_else(|| materials::starter(id))
                .or_else(|| mesh_shader::starter(id))
                .or_else(|| picking::starter(id))
                .or_else(|| postfx::starter(id))
                .or_else(|| clusters::starter(id))
                .or_else(|| live_swap::starter(id))
                .or_else(|| raytrace::starter(id))
                .or_else(|| recovery::starter(id))
                .or_else(|| visualtools::starter(id))
                .or_else(|| webasset::starter(id))
                .or_else(|| devtools::starter(id))
                .or_else(|| gameplay::starter(id))
                .or_else(|| gltf::starter(id))
                .or_else(|| pacing::starter(id))
                .or_else(|| lighting::starter(id))
                .or_else(|| shaders::starter(id))
                .or_else(|| sound::starter(id))
                .or_else(|| usage::starter(id))
                .or_else(|| textedit::starter(id))
                .or_else(|| app_extra::starter(id))
                .or_else(|| extra3d::starter(id))
                .or_else(|| feathers::starter(id))
                .or_else(|| headless::starter(id))
                .or_else(|| remote::starter(id))
                .or_else(|| large::starter(id))
                .or_else(|| stepping::starter(id))
                .or_else(|| stress::starter(id))
                .or_else(|| window::starter(id))
                .or_else(|| movement::starter(id))
                .or_else(|| sprites::starter(id))
                .or_else(|| text_gizmos::starter(id))
                .or_else(|| scenes::starter(id))
                .or_else(|| flat::starter(id))
        }
    }
    Some(Value::Array(operations))
}

/// Run the same loaders and materialization systems as the windowed player,
/// without relying on a display server or inferring parity from JSON alone.
#[cfg(test)]
pub(super) fn verify_player_scene(id: &str, scene: &arcana_project::Scene) {
    use arcana_runtime::{bevy_controls, bevy_gizmo, bevy_mesh, bevy_motion, bevy_sprite};
    use bevy::prelude::*;
    let mut app = App::new();
    if id.starts_with("feathers_") || matches!(id, "testbed_feathers" | "bsn" | "world_serialization") {
        app.add_plugins((bevy::app::TaskPoolPlugin::default(), AssetPlugin::default(), bevy::scene::ScenePlugin))
            .register_type::<Transform>()
            .init_asset::<Font>()
            .init_asset::<Image>()
            .init_resource::<bevy::feathers::theme::UiTheme>()
            .init_resource::<bevy::feathers::controls::UnitsRegistry>()
            .init_resource::<bevy::input_focus::InputFocus>();
    }
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .init_resource::<bevy::picking::pointer::PointerMap>()
        .init_resource::<Assets<TextureAtlasLayout>>()
        .add_plugins(arcana_runtime::bevy_flat::plugin)
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<GizmoAsset>>()
        .init_resource::<Time>()
        .init_resource::<Time<Real>>()
        .init_resource::<Time<Virtual>>()
        .init_resource::<Time<Fixed>>()
        .add_plugins(arcana_runtime::bevy_playback::plugin)
        .init_resource::<ButtonInput<KeyCode>>()
        .add_plugins(bevy_gizmo::BevyGizmoPlugin)
        .add_systems(PreUpdate, bevy_mesh::materialize)
        .add_systems(
            Update,
            (bevy_motion::animate, bevy_controls::update).chain(),
        );
    let stats = arcana_runtime::scene::spawn_scene(app.world_mut(), scene);
    assert_eq!(
        stats.skipped_components, 0,
        "{id}: {:?}",
        stats.skipped_kinds
    );
    assert_eq!(stats.entities_spawned, scene.entities.len());
    let camera = app.world_mut().spawn(Camera3d::default()).id();
    let count = |kind: &str| {
        scene
            .entities
            .iter()
            .flat_map(|e| &e.components)
            .filter(|c| c.kind == kind)
            .count()
    };
    let root = bevy_sprite::spawn(&mut app.world_mut().commands(), camera, scene);
    let drawing = arcana_runtime::bevy_flat::spawn(&mut app.world_mut().commands(), camera, scene);
    if count("BevyLab") > 0 {
        let root = arcana_runtime::bevy_lab::spawn(&mut app.world_mut().commands(), camera, scene);
        assert!(root.is_some(), "no lab for {id}");
        app.world_mut().flush();
        assert!(app.world().get::<arcana_runtime::bevy_lab::LabRoot>(root.unwrap()).is_some());
        app.world_mut().despawn(root.unwrap());
        app.world_mut().flush();
    }
    assert_eq!(drawing.is_some(), count("BevyMesh2d") > 0, "{id}");
    // Cursor grids are materialized on the player's window, not the UI canvas.
    let cursors = scene
        .entities
        .iter()
        .flat_map(|entity| &entity.components)
        .filter(|component| component.kind == arcana_project::bevy_sprite::KIND)
        .map(|component| arcana_project::bevy_sprite::parse(&component.data).unwrap())
        .filter(|sprite| sprite.cursor_grid.is_some())
        .count();
    assert_eq!(cursors, usize::from(id == "custom_cursor_image"), "{id}");
    assert_eq!(root.is_some(), count("BevySprite") > cursors, "{id}");
    for _ in 0..2 {
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world.query::<&arcana_runtime::bevy_playback::Playback>().iter(world).count(),
            count("BevyPlayback"),
            "{id}"
        );
        assert_eq!(
            world.query::<(&Mesh2d, &MeshMaterial2d<ColorMaterial>)>().iter(world).count(),
            count("BevyMesh2d"),
            "{id}"
        );
        assert_eq!(
            world
                .query::<(&Mesh3d, &MeshMaterial3d<StandardMaterial>)>()
                .iter(world)
                .count(),
            count("BevyMesh"),
            "{id}"
        );
        assert_eq!(
            world
                .query::<&bevy_controls::BevyControls>()
                .iter(world)
                .count(),
            count("BevyControls"),
            "{id}"
        );
        assert_eq!(
            world
                .query::<&bevy_motion::BevyMotion>()
                .iter(world)
                .count(),
            count("BevyMotion"),
            "{id}"
        );
        let lights = world
            .query_filtered::<Entity, Or<(
                With<PointLight>,
                With<SpotLight>,
                With<DirectionalLight>,
                With<RectLight>,
            )>>()
            .iter(world)
            .count();
        assert_eq!(lights, count("BevyLight"), "{id}");
        assert_eq!(
            world
                .query::<(&bevy_gizmo::BevyGizmo, &Gizmo)>()
                .iter(world)
                .count(),
            count("BevyGizmo"),
            "{id}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reference_resolves_unambiguously_without_filesystem_access() {
        assert_eq!(catalogue().len(), 460);
        for id in ids() {
            let result = lookup(Search { query: id.into() }).unwrap();
            assert_eq!(result["total"], 1);
            assert_eq!(result["examples"][0]["id"], id);
        }
        assert_eq!(
            lookup(Search {
                query: "../../Cargo.toml".into()
            })
            .unwrap()["total"],
            0
        );
        assert!(lookup(Search { query: "  ".into() }).is_err());
    }
}
