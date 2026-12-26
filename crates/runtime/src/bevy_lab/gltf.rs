//! A self-contained glTF lab. Use the application's loader and world spawner,
//! but keep material edits, animation and controls local to each instance.
mod glider;

use bevy::{
    asset::{io::embedded::EmbeddedAssetRegistry, LoadContext},
    camera::{RenderTarget, visibility::RenderLayers},
    gltf::{gltf, extensions::{ErasedGltfExtensionHandler, GltfExtensionHandler, GltfExtensionHandlers}},
    gltf::{GltfExtras, GltfMaterialExtras, GltfMaterialName, GltfMesh, GltfMeshExtras, GltfSceneExtras},
    mesh::skinning::SkinnedMesh,
    platform::collections::{HashMap, HashSet},
    prelude::*,
    render::render_resource::TextureFormat,
    world_serialization::WorldInstanceReady,
};
use std::path::Path;

const MODEL: &str = "arcana_lab/glider.glb";
const BLEND: &str = "arcana_lab/blend.glb";
const FLAT: &str = "arcana_lab/flat.glb";
const FOLD: &str = "arcana_lab/fold.glb";
const ATTRIBUTE_FOLD: bevy::mesh::MeshVertexAttribute = bevy::mesh::MeshVertexAttribute::new(
    "ArcanaFold", 0x41524346, bevy::render::render_resource::VertexFormat::Float32,
);

pub fn gltf_plugin() -> bevy::gltf::GltfPlugin {
    bevy::gltf::GltfPlugin::default().add_custom_vertex_attribute("_FOLD", ATTRIBUTE_FOLD)
}

#[derive(Clone, Copy, PartialEq)]
enum Demo {
    Load,
    Extras,
    Primitives,
    Edit,
    Update,
    Skin,
    Viewer,
    Blend,
    Flat,
    Fold,
}

#[derive(Component)]
struct Exhibit {
    demo: Demo,
    file: Handle<Gltf>,
    label: Entity,
    scene: usize,
}

#[derive(Component)]
struct Wing;

#[derive(Component)]
struct Toggle;

#[derive(Component)]
struct Preview;

pub(super) fn plugin(app: &mut App) {
    if let Some(handlers) = app.world().get_resource::<GltfExtensionHandlers>() {
        handlers.0.write_blocking().push(Box::new(GliderExtension::default()));
    }
    app.add_systems(Update, (controls, navigate, blend));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "load_gltf" => Demo::Load,
        "load_gltf_extras" => Demo::Extras,
        "query_gltf_primitives" => Demo::Primitives,
        "edit_material_on_gltf" => Demo::Edit,
        "update_gltf_scene" => Demo::Update,
        "gltf_skinned_mesh" => Demo::Skin,
        "scene_viewer" => Demo::Viewer,
        "gltf_extension_blend_graph" => Demo::Blend,
        "gltf_extension_mesh_2d" => Demo::Flat,
        "custom_gltf_vertex_attribute" => Demo::Fold,
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        let Some(&UiTargetCamera(camera)) = world.get::<UiTargetCamera>(root) else { return };
        let Some(&view) = world.get::<Transform>(camera) else { return };
        let Some(registry) = world.get_resource::<EmbeddedAssetRegistry>() else { return };
        let Some(server) = world.get_resource::<AssetServer>() else { return };
        if !world.contains_resource::<Assets<Gltf>>()
            || !world.contains_resource::<Assets<WorldAsset>>()
            || !world.contains_resource::<Assets<StandardMaterial>>()
            || !world.contains_resource::<Assets<Mesh>>()
            || !world.contains_resource::<Assets<Image>>()
            || !world.contains_resource::<Assets<AnimationGraph>>()
            || !world.contains_resource::<Assets<GltfMesh>>()
        {
            return;
        }
        let model = match demo {
            Demo::Flat => FLAT,
            Demo::Fold => FOLD,
            Demo::Blend => BLEND,
            _ => MODEL,
        };
        let flat = matches!(demo, Demo::Flat | Demo::Fold);
        if flat && !world.contains_resource::<Assets<ColorMaterial>>() { return }
        registry.insert_asset(model.into(), Path::new(model), glider::glb(flat));
        let path = format!("embedded://{model}");
        let file = server.load::<Gltf>(path.clone());
        let scene = server.load(GltfAssetLabel::Scene(0).from_asset(path));
        let label = world.spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                left: percent(6),
                bottom: percent(5),
                padding: UiRect::all(px(9)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
            Text::new("Loading glider.glb…"),
            TextFont::from_font_size(17.),
            Pickable::IGNORE,
        )).id();
        let pose = if flat {
            let target = Image::new_target_texture(800, 600, TextureFormat::Rgba8UnormSrgb, None);
            let image = world.resource_mut::<Assets<Image>>().add(target);
            world.spawn((
                ChildOf(root), Camera2d, Camera { order: -1, ..default() },
                RenderTarget::Image(image.clone().into()), RenderLayers::layer(56),
            ));
            world.spawn((
                ChildOf(root), ImageNode::new(image),
                Node { position_type: PositionType::Absolute, height: percent(70), aspect_ratio: Some(4./3.),
                    top: percent(10), left: percent(20), ..default() },
            ));
            Transform::from_scale(Vec3::splat(165.))
        } else {
            Transform::from_translation(view.translation + view.rotation * Vec3::NEG_Z * 6.)
                .with_rotation(view.rotation)
        };
        let stage = world.spawn((ChildOf(root), pose, Visibility::default())).id();
        world.spawn((
            ChildOf(stage),
            PointLight { intensity: 100_000., range: 14., ..default() },
            Transform::from_xyz(-2., 2.5, 3.5),
        ));
        world.spawn((
            ChildOf(stage),
            WorldAssetRoot(scene),
            Exhibit { demo, file, label, scene: 0 },
        )).observe(ready).observe(extensions_ready);
    });
    true
}

// Extension handlers are shared with the editor. Restrict all conversions to
// our embedded assets, including when the same source is loaded a second time.
#[derive(Default)]
struct GliderExtension {
    graph: Option<Handle<AnimationGraph>>,
    roots: HashSet<usize>,
}

impl GltfExtensionHandler for GliderExtension {
    fn dyn_clone(&self) -> Box<dyn ErasedGltfExtensionHandler> {
        Box::<Self>::default()
    }

    fn on_animations_collected(
        &mut self,
        context: &mut LoadContext<'_>,
        _animations: &[Handle<AnimationClip>],
        clips: &HashMap<Box<str>, Handle<AnimationClip>>,
        roots: &HashSet<usize>,
    ) {
        if context.path().to_string() != format!("embedded://{BLEND}") { return }
        let (Some(a), Some(b)) = (clips.get("Flap"), clips.get("Glide")) else { return };
        let (graph, _) = AnimationGraph::from_clips([a.clone(), b.clone()]);
        self.graph = Some(context.add_labeled_asset("Flight", graph));
        self.roots = roots.clone();
    }

    fn on_gltf_node(
        &mut self,
        _: &mut LoadContext<'_>,
        node: &gltf::Node,
        entity: &mut EntityWorldMut,
    ) {
        if let Some(graph) = self.graph.as_ref().filter(|_| self.roots.contains(&node.index())) {
            entity.insert(AnimationGraphHandle(graph.clone()));
        }
    }

    fn on_spawn_mesh_and_material(
        &mut self,
        context: &mut LoadContext<'_>,
        _primitive: &gltf::Primitive,
        _mesh: &gltf::Mesh,
        _material: &gltf::Material,
        entity: &mut EntityWorldMut,
        _material_label: &str,
    ) {
        let path = context.path().to_string();
        if path != format!("embedded://{FLAT}") && path != format!("embedded://{FOLD}") {
            return;
        }
        if let Some(mesh) = entity.take::<Mesh3d>() {
            entity.insert(Mesh2d(mesh.0));
        }
    }
}

#[derive(Component)]
struct Flight([AnimationNodeIndex; 2]);

fn extensions_ready(
    event: On<WorldInstanceReady>,
    mut commands: Commands,
    exhibits: Query<&Exhibit>,
    children: Query<&Children>,
    surfaces: Query<(&Mesh2d, &MeshMaterial3d<StandardMaterial>)>,
    mut players: Query<(&AnimationGraphHandle, &mut AnimationPlayer)>,
    graphs: Res<Assets<AnimationGraph>>,
    materials: Res<Assets<StandardMaterial>>,
    colors: Option<ResMut<Assets<ColorMaterial>>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Ok(exhibit) = exhibits.get(event.entity) else { return };
    if exhibit.demo == Demo::Blend {
        for entity in children.iter_descendants::<Children>(event.entity) {
            let Ok((handle, mut player)) = players.get_mut(entity) else { continue };
            let Some(graph) = graphs.get(&handle.0) else { continue };
            let mut nodes = graph.graph.node_indices().filter(|&n| n != graph.root);
            if let (Some(a), Some(b)) = (nodes.next(), nodes.next()) {
                player.play(a).repeat();
                player.play(b).repeat();
                commands.entity(entity).insert(Flight([a,b]));
            }
        }
        return;
    }
    if !matches!(exhibit.demo, Demo::Flat | Demo::Fold) { return }
    let Some(mut colors) = colors else { return };
    for entity in children.iter_descendants::<Children>(event.entity) {
        let Ok((mesh, source)) = surfaces.get(entity) else { continue };
        let Some(source) = materials.get(&source.0) else { continue };
        let mut material = ColorMaterial::from(source.base_color);
        material.texture = source.base_color_texture.clone();
        if exhibit.demo == Demo::Fold {
            let Some(mut mesh) = meshes.get_mut(&mesh.0) else { continue };
            let Some(bevy::mesh::VertexAttributeValues::Float32(folds)) =
                mesh.attribute(ATTRIBUTE_FOLD) else { continue };
            let colors: Vec<_> = folds.iter()
                .map(|&v| [0.12 + v * 0.8, 0.55, 1.0 - v * 0.8, 1.0])
                .collect();
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
            material = ColorMaterial::from(Color::WHITE);
        }
        commands.entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((MeshMaterial2d(colors.add(material)), RenderLayers::layer(56)));
    }
}

fn blend(time: Option<Res<Time>>, flights: Query<(&Flight, &mut AnimationPlayer)>) {
    let Some(time) = time else { return };
    let weight = 0.5 + 0.5 * (time.elapsed_secs() * 1.55).sin();
    for (Flight([a, b]), mut player) in flights {
        player.play(*a).set_weight(weight);
        player.play(*b).set_weight(1. - weight);
    }
}

fn ready(
    event: On<WorldInstanceReady>,
    mut commands: Commands,
    exhibits: Query<&Exhibit>,
    children: Query<&Children>,
    names: Query<&Name>,
    skins: Query<&SkinnedMesh>,
    extras: Query<(
        Option<&GltfSceneExtras>, Option<&GltfExtras>,
        Option<&GltfMeshExtras>, Option<&GltfMaterialExtras>,
    )>,
    surfaces: Query<(&GltfMaterialName, &MeshMaterial3d<StandardMaterial>)>,
    files: Res<Assets<Gltf>>,
    parts: Res<Assets<GltfMesh>>,
    meshes: Res<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut labels: Query<&mut Text>,
    mut players: Query<&mut AnimationPlayer>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
) {
    let Ok(exhibit) = exhibits.get(event.entity) else { return };
    let Some(file) = files.get(&exhibit.file) else { return };
    let mut details = Vec::new();
    if exhibit.demo == Demo::Primitives {
        for (name, handle) in &file.named_meshes {
            if let Some(part) = parts.get(handle) {
                for (index, primitive) in part.primitives.iter().enumerate() {
                    if let Some(mesh) = meshes.get(&primitive.mesh) {
                        let line = format!("Paper → {name} #{index}: {} vertices", mesh.count_vertices());
                        info!("{line}");
                        details.push(line);
                    }
                }
            }
        }
    }
    for entity in children.iter_descendants::<Children>(event.entity) {
        match exhibit.demo {
            Demo::Extras => {
                if let Ok((scene, node, mesh, material)) = extras.get(entity) {
                    for (kind, value) in [
                        ("Scene", scene.map(|v| &v.value)),
                        ("Node", node.map(|v| &v.value)),
                        ("Mesh", mesh.map(|v| &v.value)),
                        ("Material", material.map(|v| &v.value)),
                    ] {
                        if let Some(value) = value {
                            let owner = names.get(entity).map(Name::as_str).unwrap_or("Glider");
                            let line = format!("{owner} • {kind}: {value}");
                            if !details.contains(&line) {
                                details.push(line);
                            }
                        }
                    }
                }
            }
            Demo::Skin => {
                if let Ok(skin) = skins.get(entity) {
                    for &joint in &skin.joints {
                        if names.get(joint).is_ok_and(|n| n.as_str() == "Wing") {
                            commands.entity(joint).insert(Wing);
                        }
                    }
                }
            }
            Demo::Edit | Demo::Update => {
                let Ok((name, source)) = surfaces.get(entity) else { continue };
                if name.0 != "Wings" { continue }
                let Some(mut copy) = materials.get(&source.0).cloned() else { continue };
                if exhibit.demo == Demo::Edit {
                    copy.base_color = Color::srgb(1., 0.08, 0.46);
                } else {
                    commands.entity(entity).insert(Toggle);
                }
                commands.entity(entity).insert(MeshMaterial3d(materials.add(copy)));
            }
            Demo::Viewer => {
                if let (Ok(mut player), Some(clip)) = (players.get_mut(entity), file.animations.first())
                {
                    let (graph, node) = AnimationGraph::from_clip(clip.clone());
                    player.play(node).repeat();
                    commands.entity(entity).insert((Preview, AnimationGraphHandle(graphs.add(graph))));
                }
            }
            _ => {}
        }
    }
    if let Ok(mut text) = labels.get_mut(exhibit.label) {
        text.0 = if details.is_empty() {
            format!("glider.glb • Scene {} of {}", exhibit.scene + 1, file.scenes.len())
        } else {
            details.join("\n")
        };
    }
}

fn navigate(
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    files: Option<Res<Assets<Gltf>>>,
    exhibits: Query<(&mut Exhibit, &mut WorldAssetRoot, &mut Transform)>,
    previews: Query<&mut AnimationPlayer, With<Preview>>,
) {
    let (Some(time), Some(keys), Some(files)) = (time, keys, files) else { return };
    let step = time.delta_secs() * 1.7;
    let axis = |a, b| (i8::from(keys.pressed(a)) - i8::from(keys.pressed(b))) as f32;
    for (mut exhibit, mut root, mut transform) in exhibits {
        if exhibit.demo == Demo::Update {
            transform.translation.x = 0.65 * (time.elapsed_secs() * 1.4).sin();
            continue;
        }
        if exhibit.demo != Demo::Viewer { continue }
        if keys.just_pressed(KeyCode::Tab) {
            if let Some(file) = files.get(&exhibit.file).filter(|file| !file.scenes.is_empty()) {
                exhibit.scene = (exhibit.scene + 1) % file.scenes.len();
                root.0 = file.scenes[exhibit.scene].clone();
            }
        }
        transform.rotate_y(step * axis(KeyCode::ArrowRight, KeyCode::ArrowLeft));
        transform.rotate_x(step * axis(KeyCode::ArrowUp, KeyCode::ArrowDown));
        let zoom = transform.scale.x + step * axis(KeyCode::Equal, KeyCode::Minus);
        transform.scale = Vec3::splat(zoom.clamp(0.2, 1.8));
    }
    if keys.just_pressed(KeyCode::Space) {
        for mut player in previews {
            if player.all_paused() {
                player.resume_all();
            } else {
                player.pause_all();
            }
        }
    }
}

fn controls(
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    wings: Query<&mut Transform, With<Wing>>,
    toggles: Query<&MeshMaterial3d<StandardMaterial>, With<Toggle>>,
) {
    let Some(time) = time else { return };
    for mut wing in wings {
        wing.rotation = Quat::from_rotation_y((time.elapsed_secs() * 3.).sin() * 0.95);
    }
    let (Some(keys), Some(mut materials)) = (keys, materials) else { return };
    if keys.just_pressed(KeyCode::Space) {
        for handle in toggles {
            if let Some(mut material) = materials.get_mut(&handle.0) {
                let clear = material.alpha_mode == AlphaMode::Opaque;
                material.alpha_mode = if clear { AlphaMode::Blend } else { AlphaMode::Opaque };
                material.base_color.set_alpha(if clear { 0.28 } else { 1. });
            }
        }
    }
}
