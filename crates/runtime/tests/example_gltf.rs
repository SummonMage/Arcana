//! Headless glTF example checks using Bevy's loader, labeled assets and world spawner.

use arcana_runtime::HeadlessPlugin;
use bevy::{
    animation::AnimationPlugin,
    asset::{
        io::{
            memory::{Dir, MemoryAssetReader},
            AssetSourceBuilder, AssetSourceId,
        },
        LoadContext, LoadState,
    },
    gltf::{
        extensions::{ErasedGltfExtensionHandler, GltfExtensionHandler, GltfExtensionHandlers},
        gltf, GltfExtras, GltfMaterial, GltfMaterialExtras, GltfMaterialName, GltfMeshExtras,
        GltfPlugin, GltfSceneExtras,
    },
    mesh::{
        skinning::SkinnedMesh, MeshPlugin, MeshVertexAttribute, MeshVertexBufferLayouts,
        VertexAttributeValues, VertexFormat,
    },
    platform::collections::{HashMap, HashSet},
    prelude::*,
    world_serialization::WorldSerializationPlugin,
};
use std::time::{Duration, Instant};

const BARYCENTRIC: MeshVertexAttribute =
    MeshVertexAttribute::new("Barycentric", 2137464976, VertexFormat::Float32x3);

// A triangle on a two-joint arm. Its RGB vertex colors are also barycentric
// coordinates. Two clips move the same node along different axes.
fn triangle() -> Dir {
    let dir = Dir::default();
    let mut bytes = Vec::new();
    for values in [
        &[0., 0., 0., 1., 0., 0., 0., 1., 0.][..], // positions
        &[1., 0., 0., 0., 1., 0., 0., 0., 1.],     // colors
        &[1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.], // weights
        &[0., 1.],                                 // times
        &[0., 0., 0., 2., 0., 0.],                 // right
        &[0., 0., 0., 0., 4., 0.],                 // up
    ] {
        bytes.extend(values.iter().copied().flat_map(f32::to_le_bytes));
    }
    bytes.extend([0u8, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]); // joint indices
    dir.insert_asset("arm.bin".as_ref(), bytes);
    dir.insert_asset_text("arm.gltf".as_ref(), r#"{
        "asset":{"version":"2.0"},
        "buffers":[{"uri":"arm.bin","byteLength":188}],
        "bufferViews":[
            {"buffer":0,"byteOffset":0,"byteLength":36},
            {"buffer":0,"byteOffset":36,"byteLength":36},
            {"buffer":0,"byteOffset":72,"byteLength":48},
            {"buffer":0,"byteOffset":120,"byteLength":8},
            {"buffer":0,"byteOffset":128,"byteLength":24},
            {"buffer":0,"byteOffset":152,"byteLength":24},
            {"buffer":0,"byteOffset":176,"byteLength":12}
        ],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"},
            {"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"},
            {"bufferView":3,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]},
            {"bufferView":4,"componentType":5126,"count":2,"type":"VEC3"},
            {"bufferView":5,"componentType":5126,"count":2,"type":"VEC3"},
            {"bufferView":6,"componentType":5121,"count":3,"type":"VEC4"}
        ],
        "materials":[{"name":"Leather","extras":{"finish":"matte"},
            "pbrMetallicRoughness":{"baseColorFactor":[1,0,0,1],"metallicFactor":0.25}}],
        "meshes":[{"name":"Flag","extras":{"cloth":true},"primitives":[{
            "attributes":{"POSITION":0,"COLOR_0":1,"__BARYCENTRIC":1,"WEIGHTS_0":2,"JOINTS_0":6},
            "material":0,"extras":{"panel":7}
        }]}],
        "skins":[{"joints":[1,2]}],
        "nodes":[
            {"name":"Arm","mesh":0,"skin":0,"children":[1],"extras":{"side":"left"}},
            {"name":"Shoulder","children":[2]},
            {"name":"Elbow","children":[3]},
            {"name":"Tip","translation":[0,1,0]}
        ],
        "animations":[
            {"name":"Right","samplers":[{"input":3,"output":4}],
             "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]},
            {"name":"Up","samplers":[{"input":3,"output":5}],
             "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]}
        ],
        "scenes":[{"name":"Stage","nodes":[0],"extras":{"level":2}}],
        "scene":0
    }"#);
    dir
}

// Use Bevy's material conversion without installing the renderer-dependent PbrPlugin.
#[derive(Clone)]
struct HeadlessMaterials;

impl GltfExtensionHandler for HeadlessMaterials {
    fn dyn_clone(&self) -> Box<dyn ErasedGltfExtensionHandler> {
        Box::new(self.clone())
    }

    fn on_material(
        &mut self,
        context: &mut LoadContext<'_>,
        _: &gltf::Material,
        _: Handle<GltfMaterial>,
        material: &GltfMaterial,
        label: &str,
    ) {
        context.add_labeled_asset(
            format!("{label}/std"),
            bevy::pbr::gltf::standard_material_from_gltf_material(material),
        );
    }

    fn on_spawn_mesh_and_material(
        &mut self,
        context: &mut LoadContext<'_>,
        _: &gltf::Primitive,
        _: &gltf::Mesh,
        _: &gltf::Material,
        entity: &mut EntityWorldMut,
        label: &str,
    ) {
        let handle = context.get_label_handle::<StandardMaterial>(format!("{label}/std"));
        entity.insert(MeshMaterial3d(handle));
    }
}

fn load(extension: Option<Box<dyn ErasedGltfExtensionHandler>>) -> (App, Handle<Gltf>) {
    let dir = triangle();
    let mut app = App::new();
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: dir.clone() })),
    )
    .add_plugins((
        HeadlessPlugin::default(),
        TransformPlugin,
        AssetPlugin::default(),
        WorldSerializationPlugin,
        MeshPlugin,
        ImagePlugin::default(),
        AnimationPlugin,
        GltfPlugin::default().add_custom_vertex_attribute("_BARYCENTRIC", BARYCENTRIC),
    ))
    .init_asset::<StandardMaterial>()
    .register_type::<MeshMaterial3d<StandardMaterial>>();
    {
        let mut handlers = app
            .world()
            .resource::<GltfExtensionHandlers>()
            .0
            .write_blocking();
        handlers.push(Box::new(HeadlessMaterials));
        handlers.extend(extension);
    }
    app.finish();
    app.cleanup();
    let server = app.world().resource::<AssetServer>().clone();
    let gltf = server.load::<Gltf>("arm.gltf");
    let scene = server.load(GltfAssetLabel::Scene(0).from_asset("arm.gltf"));
    let root = app.world_mut().spawn(WorldAssetRoot(scene)).id();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.update();
        if let LoadState::Failed(error) = server.load_state(&gltf) {
            panic!("arm.gltf failed to load: {error}");
        }
        if server.is_loaded_with_dependencies(&gltf) && app.world().get::<Children>(root).is_some()
        {
            return (app, gltf);
        }
        assert!(
            Instant::now() < deadline,
            "arm.gltf did not spawn: {:?}",
            server.get_load_states(&gltf)
        );
        std::thread::yield_now();
    }
}

fn named(world: &mut World, name: &str) -> Entity {
    world
        .query::<(Entity, &Name)>()
        .iter(world)
        .find(|(_, n)| n.as_str() == name)
        .unwrap_or_else(|| panic!("missing node {name}"))
        .0
}

fn asset<'w, A: Asset>(world: &'w World, handle: &Handle<A>) -> &'w A {
    world.resource::<Assets<A>>().get(handle).unwrap()
}

#[test]
fn load_gltf() {
    let (mut app, handle) = load(None);
    let world = app.world_mut();
    let root = world.query::<&WorldAssetRoot>().single(world).unwrap();
    let file = asset(world, &handle);
    assert_eq!(file.default_scene.as_ref(), Some(&root.0));
    assert_eq!(file.named_scenes["Stage"], root.0);
    let tip = named(world, "Tip");
    assert_eq!(
        world.get::<GlobalTransform>(tip).unwrap().translation(),
        Vec3::Y
    );
}

#[test]
fn query_gltf_primitives() {
    let (mut app, handle) = load(None);
    let world = app.world_mut();
    let mesh = world.query::<&Mesh3d>().single(world).unwrap();
    let file = asset(world, &handle);
    let flag = asset(world, &file.named_meshes["Flag"]);
    let [primitive] = flag.primitives.as_slice() else {
        panic!("expected one primitive")
    };
    assert_eq!(primitive.mesh, mesh.0);
    assert_eq!(
        primitive.material.as_ref(),
        Some(&file.named_materials["Leather"])
    );
    assert_eq!(asset(world, &primitive.mesh).count_vertices(), 3);
}

#[test]
fn load_gltf_extras() {
    let (mut app, _handle) = load(None);
    let world = app.world_mut();
    let scene = world.query::<&GltfSceneExtras>().single(world).unwrap();
    assert_eq!(scene.value, r#"{"level":2}"#);
    let arm = named(world, "Arm");
    assert_eq!(
        world.get::<GltfExtras>(arm).unwrap().value,
        r#"{"side":"left"}"#
    );
    let (primitive, mesh, material) = world
        .query_filtered::<(&GltfExtras, &GltfMeshExtras, &GltfMaterialExtras), With<Mesh3d>>()
        .single(world)
        .unwrap();
    assert_eq!(primitive.value, r#"{"panel":7}"#);
    assert_eq!(mesh.value, r#"{"cloth":true}"#);
    assert_eq!(material.value, r#"{"finish":"matte"}"#);
}

#[test]
fn custom_gltf_vertex_attribute() {
    let (mut app, _handle) = load(None);
    let world = app.world_mut();
    let mesh = world.query::<&Mesh3d>().single(world).unwrap();
    let mesh = asset(world, &mesh.0);
    let Some(VertexAttributeValues::Float32x3(values)) = mesh.attribute(BARYCENTRIC) else {
        panic!("missing barycentric coordinates");
    };
    assert_eq!(values, &[[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
    let layout = mesh.get_mesh_vertex_buffer_layout(&mut MeshVertexBufferLayouts::default());
    let shader = layout
        .0
        .get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(1),
            BARYCENTRIC.at_shader_location(2),
        ])
        .unwrap();
    assert_eq!(shader.attributes[2].format, VertexFormat::Float32x3);
    assert_eq!(shader.attributes[2].shader_location, 2);
}

#[test]
fn update_gltf_scene() {
    let (mut app, _handle) = load(None);
    let world = app.world_mut();
    let root = world
        .query_filtered::<Entity, With<WorldAssetRoot>>()
        .single(world)
        .unwrap();
    let arm = named(world, "Arm");
    let tip = named(world, "Tip");
    assert!(world
        .query::<&Children>()
        .query(world)
        .iter_descendants::<Children>(root)
        .any(|id| id == arm));
    world.get_mut::<Transform>(arm).unwrap().translation.y += 2.;
    app.update();
    let world = app.world();
    assert_eq!(
        world.get::<GlobalTransform>(tip).unwrap().translation(),
        Vec3::Y * 3.
    );
    assert_eq!(world.get::<Transform>(tip).unwrap().translation, Vec3::Y);
}

#[test]
fn gltf_skinned_mesh() {
    let (mut app, _handle) = load(None);
    let world = app.world_mut();
    let shoulder = named(world, "Shoulder");
    let elbow = named(world, "Elbow");
    let tip = named(world, "Tip");
    let skin = world.query::<&SkinnedMesh>().single(world).unwrap();
    assert_eq!(skin.joints, [shoulder, elbow]);
    assert_eq!(world.get::<ChildOf>(elbow).unwrap().parent(), shoulder);
    world.get_mut::<Transform>(elbow).unwrap().rotation =
        Quat::from_rotation_z(std::f32::consts::PI);
    app.update();
    let moved = app
        .world()
        .get::<GlobalTransform>(tip)
        .unwrap()
        .translation();
    assert!(moved.abs_diff_eq(Vec3::NEG_Y, 1e-5), "{moved:?}");
}

#[test]
fn edit_material_on_gltf() {
    let (mut app, _handle) = load(None);
    let world = app.world_mut();
    let (entity, _, material) = world
        .query::<(Entity, &GltfMaterialName, &MeshMaterial3d<StandardMaterial>)>()
        .iter(world)
        .find(|(_, name, _)| name.0 == "Leather")
        .unwrap();
    let source = material.0.clone();
    let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
    let mut tinted = materials.get(&source).unwrap().clone();
    tinted.base_color = Color::linear_rgb(0., 0., 1.);
    let replacement = materials.add(tinted);
    world.entity_mut(entity).insert(MeshMaterial3d(replacement));
    let current = world
        .get::<MeshMaterial3d<StandardMaterial>>(entity)
        .unwrap();
    let tinted = asset(world, &current.0);
    assert_eq!(tinted.base_color.to_linear(), LinearRgba::BLUE);
    assert_eq!(tinted.metallic, 0.25);
    assert_eq!(
        asset(world, &source).base_color.to_linear(),
        LinearRgba::RED
    );
}

#[derive(Clone)]
struct As2d;

impl GltfExtensionHandler for As2d {
    fn dyn_clone(&self) -> Box<dyn ErasedGltfExtensionHandler> {
        Box::new(self.clone())
    }

    fn on_spawn_mesh_and_material(
        &mut self,
        _: &mut LoadContext<'_>,
        _: &gltf::Primitive,
        _: &gltf::Mesh,
        _: &gltf::Material,
        entity: &mut EntityWorldMut,
        _: &str,
    ) {
        let mesh = entity.take::<Mesh3d>().unwrap();
        entity
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert(Mesh2d(mesh.0));
    }
}

#[test]
fn gltf_extension_mesh_2d() {
    let (mut app, _handle) = load(Some(Box::new(As2d)));
    let world = app.world_mut();
    let (entity, mesh) = world.query::<(Entity, &Mesh2d)>().single(world).unwrap();
    assert!(world.get::<Mesh3d>(entity).is_none());
    assert!(world
        .get::<MeshMaterial3d<StandardMaterial>>(entity)
        .is_none());
    let mesh = asset(world, &mesh.0);
    assert!(mesh.contains_attribute(BARYCENTRIC));
    assert_eq!(mesh.count_vertices(), 3);
}

#[derive(Default, Clone)]
struct Blend {
    graph: Option<Handle<AnimationGraph>>,
    roots: HashSet<usize>,
}

impl GltfExtensionHandler for Blend {
    fn dyn_clone(&self) -> Box<dyn ErasedGltfExtensionHandler> {
        Box::new(self.clone())
    }

    fn on_animations_collected(
        &mut self,
        context: &mut LoadContext<'_>,
        _: &[Handle<AnimationClip>],
        clips: &HashMap<Box<str>, Handle<AnimationClip>>,
        roots: &HashSet<usize>,
    ) {
        let (graph, _) = AnimationGraph::from_clips([clips["Right"].clone(), clips["Up"].clone()]);
        self.graph = Some(context.add_labeled_asset("Blend", graph));
        self.roots = roots.clone();
    }

    fn on_gltf_node(
        &mut self,
        _: &mut LoadContext<'_>,
        node: &gltf::Node,
        entity: &mut EntityWorldMut,
    ) {
        if self.roots.contains(&node.index()) {
            entity.insert(AnimationGraphHandle(self.graph.clone().unwrap()));
        }
    }
}

#[test]
fn gltf_extension_blend_graph() {
    let (mut app, _handle) = load(Some(Box::<Blend>::default()));
    let world = app.world_mut();
    let joint = named(world, "Shoulder");
    let (player, graph) = world
        .query_filtered::<(Entity, &AnimationGraphHandle), With<AnimationPlayer>>()
        .single(world)
        .unwrap();
    let graph = asset(world, &graph.0);
    let clips: Vec<_> = graph.graph.neighbors(graph.root).collect();
    assert_eq!(clips.len(), 2);
    let mut player = world.get_mut::<AnimationPlayer>(player).unwrap();
    for clip in clips {
        player.play(clip).set_weight(0.5).set_seek_time(0.5).pause();
    }
    app.update();
    let position = app.world().get::<Transform>(joint).unwrap().translation;
    assert!(
        position.abs_diff_eq(Vec3::new(0.5, 1., 0.), 1e-5),
        "{position:?}"
    );
}
