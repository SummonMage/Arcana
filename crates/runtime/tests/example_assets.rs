//! Headless Asset cases from checks/bevy-examples/queue.jsonl.
use arcana_project::bevy_mesh::{MeshSpec, Shape};
use arcana_runtime::{bevy_extra_mesh, HeadlessPlugin};
use bevy::{
    asset::{
        io::{
            embedded::EmbeddedAssetRegistry,
            memory::{Dir, MemoryAssetReader, MemoryAssetWriter},
            AssetReader, AssetReaderError, AssetSourceBuilder, AssetSourceEvent, AssetSourceId,
            AssetWatcher, PathStream, Reader,
        },
        saver::{save_using_saver, SavedAsset},
        AssetLoader, LoadContext,
    },
    image::{
        CompressedImageFormats, ImageAddressMode, ImageFilterMode, ImageLoader,
        ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor, ImageSaver, ImageSaverSettings,
    },
    math::Affine2,
    mesh::VertexAttributeValues,
    prelude::*,
    tasks::block_on,
};
use std::{
    path::Path,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

const ICON: &[u8] = include_bytes!("../../../assets/icon.png");

fn source(dir: Dir) -> AssetSourceBuilder {
    let root = dir.clone();
    AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: root.clone() }))
        .with_writer(move |_| Some(Box::new(MemoryAssetWriter { root: dir.clone() })))
}

fn headless(default_source: AssetSourceBuilder) -> App {
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_asset_source(AssetSourceId::Default, default_source);
    app
}

fn images(app: &mut App) {
    app.add_plugins(AssetPlugin::default())
        .init_asset::<Image>()
        .register_asset_loader(ImageLoader::new(CompressedImageFormats::empty()));
}

fn icons(paths: &[&str]) -> App {
    let dir = Dir::default();
    for path in paths {
        dir.insert_asset(path.as_ref(), ICON);
    }
    let mut app = headless(source(dir));
    images(&mut app);
    app
}

fn until(app: &mut App, mut ready: impl FnMut(&World) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready(app.world()) {
        assert!(Instant::now() < deadline, "asset task did not complete");
        app.update();
        std::thread::yield_now();
    }
}

fn get_asset<'w, A: Asset>(world: &'w World, handle: &Handle<A>) -> &'w A {
    world.resource::<Assets<A>>().get(handle).unwrap()
}

fn loaded<A: Asset>(app: &mut App, handle: &Handle<A>) {
    until(app, |world| {
        let server = world.resource::<AssetServer>();
        if let bevy::asset::LoadState::Failed(error) = server.load_state(handle) {
            panic!("{handle:?}: {error}");
        }
        server.is_loaded_with_dependencies(handle)
    });
}

#[test]
fn asset_loading() {
    let mut app = icons(&["icons/a.png", "icons/b.png", "outside.png"]);
    let server = app.world().resource::<AssetServer>();
    let a = server.load::<Image>("icons/a.png");
    let b = server.load::<Image>("icons/b.png");
    let folder = server.load_folder("icons");
    loaded(&mut app, &folder);
    let files = &get_asset(app.world(), &folder).handles;
    assert_eq!(files.len(), 2);
    for icon in [&a, &b] {
        assert!(files.iter().any(|file| file.id() == icon.id().untyped()));
        assert!(app.world().resource::<Assets<Image>>().contains(icon));
    }
    assert_ne!(a.id(), b.id());
}

#[test]
fn alter_mesh() {
    let mut app = icons(&[]);
    app.init_asset::<Mesh>();
    let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
    let original = bevy_extra_mesh::primitive(Shape::Cuboid);
    let shared = meshes.add(original.clone());
    let separate = meshes.add(original);
    let first = app.world_mut().spawn(Mesh3d(shared.clone())).id();
    let second = app.world_mut().spawn(Mesh3d(shared)).id();
    let handle = app.world().get::<Mesh3d>(first).unwrap().0.clone();
    {
        let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
        let mut mesh = meshes.get_mut(&handle).unwrap();
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("cuboid missing positions")
        };
        positions[0][1] += 1.0;
    }
    app.update();
    let meshes = app.world().resource::<Assets<Mesh>>();
    let shared = &app.world().get::<Mesh3d>(second).unwrap().0;
    let vertices = |id: &Handle<Mesh>| {
        meshes
            .get(id)
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()
    };
    assert_eq!(vertices(shared)[0][1], vertices(&separate)[0][1] + 1.0);
    assert_eq!(&vertices(shared)[1..], &vertices(&separate)[1..]);
}

#[test]
fn generated_assets() {
    let mut app = icons(&[]);
    app.init_asset::<Mesh>();
    let reserved = app.world().resource::<Assets<Mesh>>().reserve_handle();
    let entity = app.world_mut().spawn(Mesh3d(reserved.clone())).id();
    let generated = app
        .world()
        .resource::<AssetServer>()
        .add_async(async { Ok::<_, std::io::Error>(bevy_extra_mesh::primitive(Shape::Cone)) });
    let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
    assert!(!meshes.contains(&reserved));
    meshes
        .insert(reserved.id(), bevy_extra_mesh::primitive(Shape::Cuboid))
        .unwrap();
    loaded(&mut app, &generated);
    let meshes = app.world().resource::<Assets<Mesh>>();
    let retained = &app.world().get::<Mesh3d>(entity).unwrap().0;
    assert_eq!(meshes.get(retained).unwrap().count_vertices(), 24);
    assert!(meshes.get(&generated).unwrap().count_vertices() > 24);
}

#[test]
fn alter_sprite() {
    let mut app = icons(&["sprite.png"]);
    let image = app.world().resource::<AssetServer>().load("sprite.png");
    let entity = app
        .world_mut()
        .spawn(Sprite::from_image(image.clone()))
        .id();
    loaded(&mut app, &image);
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let source = images.get(&image).unwrap();
    let before = source.get_color_at(0, 0).unwrap().to_srgba();
    let neighbor = source.get_color_at(1, 0).unwrap();
    let after = if before == Srgba::WHITE {
        Srgba::BLACK
    } else {
        Srgba::WHITE
    };
    images
        .get_mut(&image)
        .unwrap()
        .set_color_at(0, 0, after.into())
        .unwrap();
    app.update();
    let sprite = app.world().get::<Sprite>(entity).unwrap();
    let altered = get_asset(app.world(), &sprite.image);
    assert_eq!(altered.get_color_at(0, 0).unwrap().to_srgba(), after);
    assert_eq!(altered.get_color_at(1, 0).unwrap(), neighbor);
}

#[test]
fn asset_settings() {
    let mut app = icons(&["original.png", "pixel.png"]);
    let server = app.world().resource::<AssetServer>();
    let original = server.load::<Image>("original.png");
    let pixel = server
        .load_builder()
        .with_settings(|s: &mut ImageLoaderSettings| s.sampler = ImageSampler::nearest())
        .load::<Image>("pixel.png");
    loaded(&mut app, &original);
    loaded(&mut app, &pixel);
    let original = get_asset(app.world(), &original);
    let pixel = get_asset(app.world(), &pixel);
    assert!(matches!(original.sampler, ImageSampler::Default));
    let ImageSampler::Descriptor(sampler) = &pixel.sampler else {
        panic!("no explicit sampler")
    };
    assert_eq!(sampler.mag_filter, ImageFilterMode::Nearest);
    assert_eq!(sampler.min_filter, ImageFilterMode::Nearest);
    assert_eq!(original.data, pixel.data);
}

#[test]
fn repeated_texture() {
    let mut app = icons(&["tile.png"]);
    let tile = app
        .world()
        .resource::<AssetServer>()
        .load_builder()
        .with_settings(|s: &mut ImageLoaderSettings| {
            s.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                ..default()
            });
        })
        .load("tile.png");
    let material = StandardMaterial {
        base_color_texture: Some(tile.clone()),
        uv_transform: Affine2::from_scale(Vec2::new(2.0, 3.0)),
        ..default()
    };
    loaded(&mut app, &tile);
    let image = get_asset(app.world(), material.base_color_texture.as_ref().unwrap());
    let ImageSampler::Descriptor(sampler) = &image.sampler else {
        panic!("no repeat sampler")
    };
    assert_eq!(sampler.address_mode_u, ImageAddressMode::Repeat);
    assert_eq!(sampler.address_mode_v, ImageAddressMode::Repeat);
    assert_eq!(
        material.uv_transform.transform_point2(Vec2::ONE),
        Vec2::new(2.0, 3.0)
    );
}

#[test]
fn extra_asset_source() {
    let dir = Dir::default();
    dir.insert_asset("icon.png".as_ref(), ICON);
    let mut app = headless(source(Dir::default()));
    app.register_asset_source("pack", source(dir));
    images(&mut app);
    let server = app.world().resource::<AssetServer>();
    let packed = server.load::<Image>("pack://icon.png");
    let missing = server.load::<Image>("icon.png");
    loaded(&mut app, &packed);
    until(&mut app, |world| {
        world
            .resource::<AssetServer>()
            .load_state(&missing)
            .is_failed()
    });
    assert!(app.world().resource::<Assets<Image>>().contains(&packed));
}

#[test]
fn embedded_asset() {
    let mut app = icons(&[]);
    app.world()
        .resource::<EmbeddedAssetRegistry>()
        .insert_asset(
            "../../../assets/icon.png".into(),
            "runtime/icon.png".as_ref(),
            ICON,
        );
    let icon = app
        .world()
        .resource::<AssetServer>()
        .load::<Image>("embedded://runtime/icon.png");
    loaded(&mut app, &icon);
    assert_eq!(get_asset(app.world(), &icon).size(), UVec2::splat(1254));
}

struct RecordingReader {
    reader: MemoryAssetReader,
    reads: mpsc::Sender<std::path::PathBuf>,
}

impl AssetReader for RecordingReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        self.reads.send(path.to_path_buf()).unwrap();
        self.reader.read(path).await
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        self.reader.read_meta(path).await
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        self.reader.read_directory(path).await
    }

    async fn is_directory<'a>(&'a self, path: &'a Path) -> Result<bool, AssetReaderError> {
        self.reader.is_directory(path).await
    }
}

#[test]
fn custom_asset_reader() {
    let root = Dir::default();
    root.insert_asset("tracked.png".as_ref(), ICON);
    let (reads, log) = mpsc::channel();
    let mut app = headless(AssetSourceBuilder::new(move || {
        Box::new(RecordingReader {
            reader: MemoryAssetReader { root: root.clone() },
            reads: reads.clone(),
        })
    }));
    images(&mut app);
    let server = app.world().resource::<AssetServer>();
    let first = server.load::<Image>("tracked.png");
    let second = server.load::<Image>("tracked.png");
    loaded(&mut app, &first);
    assert_eq!(first, second);
    assert_eq!(
        log.try_iter().collect::<Vec<_>>(),
        [Path::new("tracked.png")]
    );
}

#[test]
fn multi_asset_sync() {
    let mut app = icons(&["one.png", "two.png"]);
    let server = app.world().resource::<AssetServer>();
    let barrier = Arc::new(());
    let pending = Arc::downgrade(&barrier);
    let handles = ["one.png", "two.png"].map(|path| {
        server
            .load_builder()
            .with_guard(barrier.clone())
            .load::<Image>(path)
    });
    drop(barrier);
    until(&mut app, |_| pending.upgrade().is_none());
    // The workers have queued both results; the next update inserts them into Assets.
    app.update();
    for handle in handles {
        assert!(app.world().resource::<Assets<Image>>().contains(&handle));
    }
}

#[derive(Asset, TypePath)]
struct Primitive(MeshSpec);

#[derive(TypePath)]
struct PrimitiveLoader;

impl AssetLoader for PrimitiveLoader {
    type Asset = Primitive;
    type Settings = ();
    type Error = std::io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<Primitive, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(Primitive(serde_json::from_slice(&bytes)?))
    }

    fn extensions(&self) -> &[&str] {
        &["primitive"]
    }
}

#[test]
fn custom_asset() {
    let dir = Dir::default();
    dir.insert_asset(
        "gold.primitive".as_ref(),
        br#"{"shape":"cuboid","metallic":0.8}"#.as_slice(),
    );
    let mut app = headless(source(dir));
    app.add_plugins(AssetPlugin::default())
        .init_asset::<Primitive>()
        .register_asset_loader(PrimitiveLoader);
    let asset = app
        .world()
        .resource::<AssetServer>()
        .load::<Primitive>("gold.primitive");
    loaded(&mut app, &asset);
    let spec = &get_asset(app.world(), &asset).0;
    assert_eq!(bevy_extra_mesh::primitive(spec.shape).count_vertices(), 24);
    assert_eq!(bevy_extra_mesh::material(spec.clone()).metallic, 0.8);
}

#[test]
fn hot_asset_reloading() {
    // Drive the watcher event directly, without relying on OS file notifications.
    struct Watcher;
    impl AssetWatcher for Watcher {}
    let dir = Dir::default();
    let path = Path::new("live.primitive");
    dir.insert_asset(path, br#"{"shape":"cuboid"}"#.as_slice());
    let (tx, rx) = mpsc::channel();
    let mut app = headless(source(dir.clone()).with_watcher(move |events| {
        tx.send(events).unwrap();
        Some(Box::new(Watcher))
    }));
    app.add_plugins(AssetPlugin {
        watch_for_changes_override: Some(true),
        ..default()
    })
    .init_asset::<Primitive>()
    .register_asset_loader(PrimitiveLoader);
    let handle = app
        .world()
        .resource::<AssetServer>()
        .load::<Primitive>(path);
    loaded(&mut app, &handle);
    assert!(matches!(
        get_asset(app.world(), &handle).0.shape,
        Shape::Cuboid
    ));
    dir.insert_asset(path, br#"{"shape":"sphere"}"#.as_slice());
    rx.try_recv()
        .unwrap()
        .try_send(AssetSourceEvent::ModifiedAsset(path.into()))
        .unwrap();
    until(&mut app, |world| {
        matches!(get_asset(world, &handle).0.shape, Shape::Sphere)
    });
}

#[test]
fn asset_saving() {
    let mut app = icons(&["source.png"]);
    let server = app.world().resource::<AssetServer>().clone();
    let input = server.load::<Image>("source.png");
    loaded(&mut app, &input);
    let mut image = get_asset(app.world(), &input).clone();
    image
        .set_color_at(0, 0, Color::srgb(1.0, 0.0, 0.0))
        .unwrap();
    block_on(save_using_saver(
        server.clone(),
        &ImageSaver,
        &"saved.png".into(),
        SavedAsset::from_asset(&image),
        &ImageSaverSettings::default(),
    ))
    .unwrap();
    let saved = server.load::<Image>("saved.png");
    loaded(&mut app, &saved);
    let result = get_asset(app.world(), &saved);
    assert_eq!(result.size(), image.size());
    assert_eq!(result.data, image.data);
}
