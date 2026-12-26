//! Headless acceptance tests for the reflection and asset pipeline examples.
use arcana_runtime::HeadlessPlugin;
use bevy::{
    asset::{
        io::{
            memory::{Dir, MemoryAssetReader, MemoryAssetWriter},
            AssetSourceBuilder, AssetSourceId, Reader, VecReader, Writer,
        },
        meta::{AssetAction, AssetMeta, AssetMetaDyn},
        processor::{AssetProcessor, FileTransactionLogFactory, LoadTransformAndSave},
        saver::{save_using_saver, AssetSaver, SavedAsset, SavedAssetBuilder},
        transformer::{AssetTransformer, TransformedAsset},
        AssetLoader, AssetMode, AssetPath, AsyncWriteExt, ErasedLoadedAsset, LoadContext,
    },
    image::{CompressedImageFormats, ImageLoader},
    prelude::*,
    reflect::{GetPath, ReflectMut, TypePath},
    tasks::block_on,
};
use serde::{Deserialize, Serialize};
use std::{
    any::TypeId,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn headless(dir: Dir, processed: Option<Dir>) -> App {
    let root = dir.clone();
    let mut source =
        AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: root.clone() }))
            .with_writer(move |_| Some(Box::new(MemoryAssetWriter { root: dir.clone() })));
    let mut plugin = AssetPlugin::default();
    if let Some(output) = processed {
        let root = output.clone();
        source = source
            .with_processed_reader(move || Box::new(MemoryAssetReader { root: root.clone() }))
            .with_processed_writer(move |_| {
                Some(Box::new(MemoryAssetWriter {
                    root: output.clone(),
                }))
            });
        plugin.mode = AssetMode::Processed;
        plugin.use_asset_processor_override = Some(true);
    }
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_asset_source(AssetSourceId::Default, source)
        .add_plugins(plugin);
    app
}

fn wait_for<A: Asset>(app: &mut App, handle: &Handle<A>) {
    let start = Instant::now();
    loop {
        app.update();
        let server = app.world().resource::<AssetServer>();
        if server.is_loaded_with_dependencies(handle.id()) {
            return;
        }
        let state = server.load_state(handle.id());
        assert!(
            !state.is_failed() && start.elapsed() < Duration::from_secs(10),
            "{handle:?}: {state:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn mutation_by_reflection() {
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_type::<Transform>()
        .register_type::<Sprite>()
        .register_type_data::<f32, ReflectAddAssign>();
    let world = app.world_mut();
    let registry = world.resource::<AppTypeRegistry>().clone();
    let entity = world
        .spawn((Sprite::default(), Transform::from_xyz(3., 10., 7.)))
        .id();
    let mut sprite = world
        .get_reflect_mut(entity, TypeId::of::<Sprite>())
        .unwrap();
    sprite
        .reflect_path_mut("color")
        .unwrap()
        .apply(&Color::BLACK);

    let mut transform = world
        .get_reflect_mut(entity, TypeId::of::<Transform>())
        .unwrap();
    let ReflectMut::Struct(fields) = transform.reflect_mut() else {
        panic!("Transform must expose named fields")
    };
    let ReflectMut::Struct(translation) = fields.field_mut("translation").unwrap().reflect_mut()
    else {
        panic!("translation must expose named fields")
    };
    let y = translation.field_mut("y").unwrap();
    let field_type = y.get_represented_type_info().unwrap().type_id();
    registry
        .read()
        .get_type_data::<ReflectAddAssign>(field_type)
        .unwrap()
        .add_assign(y.try_as_reflect_mut().unwrap(), Box::new(-2.5_f32))
        .unwrap();
    assert_eq!(world.get::<Sprite>(entity).unwrap().color, Color::BLACK);
    assert_eq!(
        world.get::<Transform>(entity).unwrap().translation,
        Vec3::new(3., 7.5, 7.)
    );
}

#[derive(Asset, TypePath, Serialize, Deserialize, PartialEq, Debug)]
struct OneBox {
    position: Vec2,
    color: Color,
}

#[derive(Asset, TypePath)]
struct ManyBoxes(#[dependency] Vec<Handle<OneBox>>);

#[derive(TypePath)]
struct BoxesLoader;

impl AssetLoader for BoxesLoader {
    type Asset = ManyBoxes;
    type Settings = ();
    type Error = BevyError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> Result<ManyBoxes, BevyError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let boxes: Vec<OneBox> = serde_json::from_slice(&bytes)?;
        Ok(ManyBoxes(
            boxes
                .into_iter()
                .enumerate()
                .map(|(i, item)| context.add_labeled_asset(i.to_string(), item))
                .collect(),
        ))
    }

    fn extensions(&self) -> &[&str] {
        &["boxes"]
    }
}

#[derive(TypePath)]
struct BoxesSaver;

impl AssetSaver for BoxesSaver {
    type Asset = ManyBoxes;
    type Settings = ();
    type OutputLoader = BoxesLoader;
    type Error = BevyError;

    async fn save(
        &self,
        writer: &mut Writer,
        asset: SavedAsset<'_, '_, ManyBoxes>,
        _: &(),
        _: AssetPath<'_>,
    ) -> Result<(), BevyError> {
        let mut boxes = Vec::new();
        for handle in &asset.0 {
            let item = asset
                .get_labeled_by_id::<OneBox>(handle.id())
                .ok_or("missing box subasset")?;
            boxes.push(item.get());
        }
        writer.write_all(&serde_json::to_vec(&boxes)?).await?;
        Ok(())
    }
}

#[test]
fn asset_saving_with_subassets() {
    let source = Dir::default();
    let mut app = headless(source.clone(), None);
    app.init_asset::<OneBox>()
        .init_asset::<ManyBoxes>()
        .register_asset_loader(BoxesLoader);
    let items = [
        OneBox {
            position: Vec2::new(20., -3.),
            color: Color::srgb(1., 0., 0.),
        },
        OneBox {
            position: Vec2::new(-15., 12.),
            color: Color::srgb(0., 0., 1.),
        },
    ];
    let server = app.world().resource::<AssetServer>().clone();
    let mut builder = SavedAssetBuilder::new(server.clone(), "scene.boxes".into());
    let first = builder.add_labeled_asset_with_new_handle("first", SavedAsset::from_asset(&items[0]));
    let second = builder.add_labeled_asset_with_new_handle("second", SavedAsset::from_asset(&items[1]));
    // The root's handle order, not insertion order, must determine the output.
    let root = ManyBoxes(vec![second, first]);
    block_on(save_using_saver(
        server.clone(),
        &BoxesSaver,
        &"scene.boxes".into(),
        builder.build(&root),
        &(),
    ))
    .unwrap();
    let bytes = source.get_asset(Path::new("scene.boxes")).unwrap();
    assert_eq!(
        bytes.value(),
        serde_json::to_vec(&[&items[1], &items[0]]).unwrap()
    );
    let loaded = server.load::<ManyBoxes>("scene.boxes");
    let labeled = server.load::<OneBox>("scene.boxes#1");
    wait_for(&mut app, &loaded);
    wait_for(&mut app, &labeled);
    let root = app.world().resource::<Assets<ManyBoxes>>().get(&loaded).unwrap();
    let boxes = app.world().resource::<Assets<OneBox>>();
    assert_eq!(root.0.len(), 2);
    assert_eq!(boxes.get(&root.0[0]), Some(&items[1]));
    assert_eq!(boxes.get(&root.0[1]), Some(&items[0]));
    assert_eq!(root.0[1], labeled);
    assert_eq!(boxes.get(&labeled), Some(&items[0]));
}

#[derive(Asset, TypePath)]
struct PlainText(String);

#[derive(TypePath)]
struct TextLoader;

impl AssetLoader for TextLoader {
    type Asset = PlainText;
    type Settings = ();
    type Error = BevyError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<PlainText, BevyError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(PlainText(String::from_utf8(bytes)?))
    }

    fn extensions(&self) -> &[&str] {
        &["txt"]
    }
}

#[derive(Asset, TypePath, Deserialize)]
struct CoolText {
    text: String,
    embedded_dependencies: Vec<String>,
}

#[derive(TypePath)]
struct CoolTextLoader;

impl AssetLoader for CoolTextLoader {
    type Asset = CoolText;
    type Settings = ();
    type Error = BevyError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> Result<CoolText, BevyError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let mut asset: CoolText = serde_json::from_slice(&bytes)?;
        for dependency in &asset.embedded_dependencies {
            let loaded = context
                .load_builder()
                .load_value::<PlainText>(dependency.clone())
                .await?;
            asset.text.push_str(&loaded.get().0);
        }
        Ok(asset)
    }

    fn extensions(&self) -> &[&str] {
        &["cool"]
    }
}

#[derive(TypePath)]
struct AppendText;

impl AssetTransformer for AppendText {
    type AssetInput = CoolText;
    type AssetOutput = CoolText;
    type Settings = String;
    type Error = std::convert::Infallible;

    async fn transform<'a>(
        &'a self,
        mut asset: TransformedAsset<CoolText>,
        suffix: &'a String,
    ) -> Result<TransformedAsset<CoolText>, Self::Error> {
        asset.text.push_str(suffix);
        Ok(asset)
    }
}

#[derive(TypePath)]
struct CoolTextSaver;

impl AssetSaver for CoolTextSaver {
    type Asset = CoolText;
    type Settings = ();
    type OutputLoader = TextLoader;
    type Error = std::io::Error;

    async fn save(
        &self,
        writer: &mut Writer,
        asset: SavedAsset<'_, '_, CoolText>,
        _: &(),
        _: AssetPath<'_>,
    ) -> std::io::Result<()> {
        writer.write_all(asset.text.as_bytes()).await
    }
}

#[test]
fn asset_processing() {
    type Pipeline = LoadTransformAndSave<CoolTextLoader, AppendText, CoolTextSaver>;
    let source = Dir::default();
    let output = Dir::default();
    let path = Path::new("greeting.cool");
    source.insert_asset_text(Path::new("name.txt"), "Bevy");
    source.insert_asset_text(
        path,
        r#"{"text":"Hello, ","embedded_dependencies":["name.txt"]}"#,
    );
    let meta = AssetMeta::<(), Pipeline>::new(AssetAction::Process {
        processor: Pipeline::type_path().to_string(),
        settings: bevy::asset::processor::LoadTransformAndSaveSettings {
            loader_settings: (),
            transformer_settings: "!".to_string(),
            saver_settings: (),
        },
    });
    source.insert_meta(path, AssetMetaDyn::serialize(&meta));
    let mut app = headless(source, Some(output.clone()));
    app.init_asset::<PlainText>()
        .init_asset::<CoolText>()
        .register_asset_loader(TextLoader)
        .register_asset_loader(CoolTextLoader)
        .register_asset_processor(Pipeline::new(AppendText, CoolTextSaver));
    let log = std::env::temp_dir().join(format!("arcana-{}.log", bevy::asset::uuid::Uuid::new_v4()));
    app.world()
        .resource::<AssetProcessor>()
        .data()
        .set_log_factory(Box::new(FileTransactionLogFactory {
            file_path: log.clone(),
        }))
        .unwrap();
    let text = app
        .world()
        .resource::<AssetServer>()
        .load::<PlainText>("greeting.cool");
    wait_for(&mut app, &text);
    std::fs::remove_file(log).unwrap();
    assert_eq!(output.get_asset(path).unwrap().value(), b"Hello, Bevy!");
    let metadata = output.get_metadata(path).unwrap();
    let meta = AssetMeta::<TextLoader, ()>::deserialize(metadata.value()).unwrap();
    assert_eq!(
        app.world().resource::<Assets<PlainText>>().get(&text).unwrap().0,
        "Hello, Bevy!"
    );
    assert!(
        matches!(meta.asset, AssetAction::Load { loader, .. } if loader == TextLoader::type_path())
    );
    let dependencies = meta.processed_info.unwrap().process_dependencies;
    assert_eq!(dependencies.len(), 1);
    assert_eq!(dependencies[0].path.path(), Path::new("name.txt"));
}

#[derive(Asset, TypePath)]
struct GzAsset(ErasedLoadedAsset);

#[derive(TypePath)]
struct GzLoader;

impl AssetLoader for GzLoader {
    type Asset = GzAsset;
    type Settings = ();
    type Error = BevyError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> Result<GzAsset, BevyError> {
        let path = context.path();
        let name = path
            .path()
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("missing contained filename")?;
        let contained = path.resolve_embed_str(name)?;
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let mut child = Command::new("gzip")
            .arg("-dc")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(&bytes)?;
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return Err("gzip decompression failed".into());
        }
        let mut reader = VecReader::new(output.stdout);
        let asset = context
            .load_builder()
            .load_erased_value_from_reader(TypeId::of::<Image>(), contained, &mut reader)
            .await?;
        Ok(GzAsset(asset))
    }

    fn extensions(&self) -> &[&str] {
        &["gz"]
    }
}

#[test]
#[ignore = "requires the gzip executable"]
fn asset_decompression() {
    // Gzipped 2x1 RGBA PNG, one red pixel followed by one blue pixel.
    const PNG_GZ: &[u8] = &[
        31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 235, 12, 240, 115, 231, 229, 146, 226, 98, 96, 96,
        224, 245, 244, 112, 9, 2, 210, 76, 64, 204, 200, 193, 6, 36, 191, 40, 213, 119, 1, 41, 62,
        79, 23, 199, 144, 138, 57, 201, 63, 206, 31, 96, 112, 250, 207, 200, 255, 147, 249, 111,
        171, 224, 204, 50, 160, 12, 131, 167, 171, 159, 203, 58, 167, 132, 38, 0, 213, 171, 160,
        47, 71, 0, 0, 0,
    ];
    let source = Dir::default();
    source.insert_asset(Path::new("icons/test.png.gz"), PNG_GZ);
    let mut app = headless(source, None);
    app.init_asset::<Image>()
        .init_asset::<GzAsset>()
        .register_asset_loader(ImageLoader::new(CompressedImageFormats::empty()))
        .register_asset_loader(GzLoader);
    let server = app.world().resource::<AssetServer>();
    let packed = server.load::<GzAsset>("icons/test.png.gz");
    wait_for(&mut app, &packed);
    let gz = app.world().resource::<Assets<GzAsset>>().get(&packed).unwrap();
    let image = gz.0.get::<Image>().unwrap();
    assert_eq!(image.size(), UVec2::new(2, 1));
    assert_eq!(image.data.as_ref().unwrap(), &[255, 0, 0, 255, 0, 0, 255, 255]);
}
