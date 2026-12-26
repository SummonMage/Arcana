//! Scratch sources only: no AssetPlugin, filesystem reader, watcher or host asset handles.
use bevy::{
    asset::{
        handle_internal_asset_events,
        io::{
            embedded::EmbeddedAssetRegistry,
            memory::{Dir, MemoryAssetReader},
            AssetReader, AssetReaderError, AssetSourceBuilder, AssetSourceBuilders, AssetSourceId,
            PathStream, Reader, VecReader, Writer,
        },
        saver::{AssetSaver, SavedAsset, SavedAssetBuilder},
        transformer::{AssetTransformer, TransformedAsset},
        AssetLoader, AssetLoadFailedEvent, AssetMetaCheck, AssetPath, AssetServerMode, AsyncWriteExt, LoadContext,
        LoadedAsset, UnapprovedPathMode, UntypedAssetLoadFailedEvent,
    },
    image::{
        CompressedImageFormats, ImageAddressMode, ImageLoader, ImageLoaderSettings, ImageSampler,
        ImageSaver,
    },
    math::Affine2,
    mesh::VertexAttributeValues,
    prelude::*,
    tasks::{block_on, IoTaskPool},
};
use std::{
    io,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub(super) fn run(id: &str) -> Option<String> {
    let demo = match id {
        "alter_mesh" => edit_mesh,
        "alter_sprite" => edit_sprite,
        "asset_decompression" | "asset_loading" | "asset_processing" | "asset_saving"
        | "asset_saving_with_subassets" | "asset_settings" | "custom_asset"
        | "custom_asset_loader" | "custom_asset_reader" | "embedded_asset" | "extra_asset_source"
        | "generated_assets" | "hot_asset_reloading" | "multi_asset_sync" | "repeated_texture" => {
            pipeline
        }
        _ => return None,
    };
    Some(demo(id).unwrap_or_else(|error| format!("Asset lab: {error}")))
}

type Result<T> = std::result::Result<T, String>;

fn edit_mesh(_: &str) -> Result<String> {
    let mut meshes = Assets::<Mesh>::default();
    let handle = meshes.add(Cuboid::default());
    let instance = Mesh3d(handle.clone());
    let mut mesh = meshes.get_mut(&handle).ok_or("missing mesh")?;
    let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    else {
        return Err("missing positions".into());
    };
    let before = points[0][1];
    for point in points {
        point[1] *= 2.0;
    }
    drop(mesh);
    let points = meshes
        .get(&instance.0)
        .and_then(|mesh| mesh.attribute(Mesh::ATTRIBUTE_POSITION))
        .and_then(VertexAttributeValues::as_float3)
        .ok_or("missing shared positions")?;
    Ok(format!("{} vertices · first Y {before} → {}", points.len(), points[0][1]))
}

fn tile() -> Image {
    let mut image = Image::default();
    image.resize(bevy::render::render_resource::Extent3d {
        width: 2,
        height: 2,
        depth_or_array_layers: 1,
    });
    image.data = Some([20, 60, 180, 255, 255, 180, 35, 255].repeat(2));
    image
}

fn edit_sprite(_: &str) -> Result<String> {
    let mut images = Assets::default();
    let sprite = Sprite::from_image(images.add(tile()));
    let mut image = images.get_mut(&sprite.image).ok_or("missing sprite image")?;
    let pixel = image.pixel_bytes_mut(UVec3::ZERO).map_err(debug)?;
    let before = pixel.to_vec();
    pixel.copy_from_slice(&[225, 55, 80, 255]);
    Ok(format!("Pixel (0,0) · RGBA {before:?} → {pixel:?}"))
}

fn debug(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

#[derive(Asset, TypePath, serde::Serialize, serde::Deserialize)]
struct Note {
    value: u32,
}

#[derive(Asset, TypePath)]
struct Bytes(Vec<u8>);

#[derive(Asset, TypePath)]
struct Book(#[dependency] Handle<Note>);

#[derive(TypePath)]
struct NoteLoader;

async fn read_bytes(reader: &mut dyn Reader) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).await?;
    Ok(bytes)
}

async fn read_note(reader: &mut dyn Reader) -> io::Result<Note> {
    ron::de::from_bytes(&read_bytes(reader).await?).map_err(io::Error::other)
}

impl AssetLoader for NoteLoader {
    type Asset = Note;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> io::Result<Note> {
        if context.path().get_extension() != Some("rle") {
            return read_note(reader).await;
        }
        let encoded = read_bytes(reader).await?;
        let mut decoded = Vec::new();
        for pair in encoded.chunks_exact(2) {
            decoded.extend(std::iter::repeat_n(pair[1], pair[0] as usize));
        }
        let loaded = context
            .load_builder()
            .load_value_from_reader::<Note>("expanded.note", &mut VecReader::new(decoded))
            .await
            .map_err(io::Error::other)?;
        Ok(loaded.take())
    }

    fn extensions(&self) -> &[&str] {
        &["note", "rle"]
    }
}

#[derive(TypePath)]
struct ByteLoader;

impl AssetLoader for ByteLoader {
    type Asset = Bytes;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<Bytes> {
        Ok(Bytes(read_bytes(reader).await?))
    }
}

#[derive(TypePath)]
struct BookCodec;

impl AssetLoader for BookCodec {
    type Asset = Book;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> io::Result<Book> {
        Ok(Book(context.add_labeled_asset("page", read_note(reader).await?)))
    }

    fn extensions(&self) -> &[&str] {
        &["book"]
    }
}

impl AssetSaver for BookCodec {
    type Asset = Book;
    type Settings = ();
    type OutputLoader = BookCodec;
    type Error = io::Error;

    async fn save(
        &self,
        writer: &mut Writer,
        asset: SavedAsset<'_, '_, Book>,
        _: &(),
        _: AssetPath<'_>,
    ) -> io::Result<()> {
        let page = asset
            .get_labeled_by_id::<Note>(&asset.0)
            .ok_or_else(|| io::Error::other("missing page"))?;
        let text = ron::to_string(page.get()).map_err(io::Error::other)?;
        writer.write_all(text.as_bytes()).await
    }
}

struct CountReads {
    memory: MemoryAssetReader,
    count: Arc<AtomicUsize>,
}

impl AssetReader for CountReads {
    async fn read<'a>(
        &'a self,
        path: &'a Path,
    ) -> std::result::Result<impl Reader + 'a, AssetReaderError> {
        self.count.fetch_add(1, Ordering::Relaxed);
        self.memory.read(path).await
    }

    async fn read_meta<'a>(
        &'a self,
        path: &'a Path,
    ) -> std::result::Result<impl Reader + 'a, AssetReaderError> {
        self.memory.read_meta(path).await
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> std::result::Result<Box<PathStream>, AssetReaderError> {
        self.memory.read_directory(path).await
    }

    async fn is_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> std::result::Result<bool, AssetReaderError> {
        self.memory.is_directory(path).await
    }
}

struct Scratch {
    server: AssetServer,
    world: World,
    dir: Dir,
    reads: Arc<AtomicUsize>,
}

fn register<A: Asset>(world: &mut World, server: &AssetServer) {
    let assets = Assets::<A>::default();
    server.register_asset(&assets);
    world.insert_resource(assets);
    world.init_resource::<Messages<AssetEvent<A>>>();
    world.init_resource::<Messages<AssetLoadFailedEvent<A>>>();
}

impl Scratch {
    fn new() -> Result<Self> {
        IoTaskPool::try_get().ok_or("Bevy IO pool not initialized")?;
        let mut sources = AssetSourceBuilders::default();
        let dir = Dir::default();
        dir.insert_asset(Path::new("a.note"), b"(value:17)");
        let memory = dir.clone();
        let reads = Arc::new(AtomicUsize::new(0));
        let count = reads.clone();
        sources.insert(
            AssetSourceId::Default,
            AssetSourceBuilder::new(move || {
                Box::new(CountReads {
                    memory: MemoryAssetReader { root: memory.clone() },
                    count: count.clone(),
                })
            }),
        );
        let bonus = Dir::default();
        bonus.insert_asset(Path::new("a.note"), b"(value:29)");
        sources.insert(
            "bonus",
            AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: bonus.clone() })),
        );
        let embedded = EmbeddedAssetRegistry::default();
        embedded.insert_asset("a.note".into(), Path::new("a.note"), b"(value:43)");
        embedded.register_source(&mut sources);
        let server = AssetServer::new_with_meta_check(
            Arc::new(sources.build_sources(false, false)),
            AssetServerMode::Unprocessed,
            AssetMetaCheck::Never,
            false,
            UnapprovedPathMode::Forbid,
        );
        let mut world = World::new();
        world.insert_resource(server.clone());
        world.init_resource::<Messages<UntypedAssetLoadFailedEvent>>();
        register::<Image>(&mut world, &server);
        register::<Note>(&mut world, &server);
        register::<Bytes>(&mut world, &server);
        register::<Book>(&mut world, &server);
        server.register_loader(NoteLoader);
        server.register_loader(ByteLoader);
        server.register_loader(BookCodec);
        server.register_loader(ImageLoader::new(CompressedImageFormats::NONE));
        Ok(Self { server, world, dir, reads })
    }

    // Only drain this server's events, never tick the host schedules or wait indefinitely.
    fn wait(&mut self, ready: impl Fn(&Self) -> bool) -> Result<()> {
        let start = Instant::now();
        loop {
            handle_internal_asset_events(&mut self.world);
            if ready(self) {
                return Ok(());
            }
            if let Some(failed) = self.world.resource_mut::<Messages<UntypedAssetLoadFailedEvent>>().drain().next() {
                return Err(debug(failed.error));
            }
            if start.elapsed() > Duration::from_millis(20) {
                return Err("load still pending at time limit".into());
            }
            std::thread::yield_now();
        }
    }

    fn get<A: Asset>(&self, handle: &Handle<A>) -> Option<&A> {
        self.world.resource::<Assets<A>>().get(handle)
    }

    fn loaded<A: Asset>(&mut self, handle: &Handle<A>) -> Result<&A> {
        self.wait(|s| s.get(handle).is_some())?;
        self.get(handle).ok_or_else(|| "asset missing".into())
    }
}

fn pipeline(id: &str) -> Result<String> {
    let mut lab = Scratch::new()?;
    let server = lab.server.clone();
    if id == "asset_saving_with_subassets" {
        let mut builder = SavedAssetBuilder::new(server.clone(), "a.book".into());
        let page = Note { value: 71 };
        let book = Book(builder.add_labeled_asset_with_new_handle("page", SavedAsset::from_asset(&page)));
        let mut bytes = Vec::new();
        block_on(BookCodec.save(&mut bytes, builder.build(&book), &(), "a.book".into())).map_err(debug)?;
        lab.dir.insert_asset(Path::new("a.book"), bytes);
        let book = server.load::<Book>("a.book");
        let child = lab.loaded(&book)?.0.clone();
        let value = lab.loaded(&child)?.value;
        return Ok(format!("a.book#page · restored value {value}"));
    }
    if id == "generated_assets" {
        let handle = server.add_async(async { Ok::<_, io::Error>(tile()) });
        let image = lab.loaded(&handle)?;
        return Ok(format!("Generated {}×{} · {} texels", image.width(), image.height(), image.width() * image.height()));
    }
    let path = match id {
        "embedded_asset" => "embedded://a.note",
        "asset_decompression" => {
            let mut bytes: Vec<_> = b"(value:".iter().flat_map(|&b| [1, b]).collect();
            bytes.extend([9, b'7', 1, b')']);
            lab.dir.insert_asset(Path::new("a.rle"), bytes);
            "a.rle"
        }
        "custom_asset" | "custom_asset_loader" | "custom_asset_reader" | "extra_asset_source"
        | "hot_asset_reloading" => "a.note",
        _ => return png_demo(id, lab),
    };
    let handle = server.load::<Note>(path);
    let value = lab.loaded(&handle)?.value;
    Ok(match id {
        "custom_asset_loader" => {
            let raw = server.load::<Bytes>(path);
            format!("Note {value} · raw {} bytes", lab.loaded(&raw)?.0.len())
        }
        "custom_asset_reader" => format!("{} read(s) · Note {value}", lab.reads.load(Ordering::Relaxed)),
        "extra_asset_source" => {
            let other = server.load::<Note>("bonus://a.note");
            format!("Default {value} · bonus {}", lab.loaded(&other)?.value)
        }
        "hot_asset_reloading" => {
            lab.dir.insert_asset(Path::new(path), b"(value:89)");
            server.reload(path);
            lab.wait(|s| s.get(&handle).is_some_and(|note| note.value != value))?;
            format!("Same handle · {value} → {}", lab.loaded(&handle)?.value)
        }
        _ => format!("{path} · Note {value}"),
    })
}

#[derive(TypePath)]
struct SwapChannels;

impl AssetTransformer for SwapChannels {
    type AssetInput = Image;
    type AssetOutput = Image;
    type Settings = ();
    type Error = io::Error;

    async fn transform(
        &self,
        mut image: TransformedAsset<Image>,
        _: &(),
    ) -> io::Result<TransformedAsset<Image>> {
        let bytes = image.data.as_mut().ok_or_else(|| io::Error::other("missing pixels"))?;
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Ok(image)
    }
}

fn png_demo(id: &str, mut lab: Scratch) -> Result<String> {
    let server = lab.server.clone();
    let mut image = tile();
    if id == "asset_processing" {
        let loaded = LoadedAsset::new_with_dependencies(image);
        let input = TransformedAsset::from_loaded(loaded.into()).ok_or("wrong asset type")?;
        let output = block_on(SwapChannels.transform(input, &())).map_err(debug)?;
        image = output.get().clone();
    }
    let mut png = Vec::new();
    block_on(ImageSaver.save(
        &mut png,
        SavedAsset::from_asset(&image),
        &default(),
        "a.png".into(),
    )).map_err(debug)?;
    let size = png.len();
    lab.dir.insert_asset(Path::new("a.png"), png.clone());
    lab.dir.insert_asset(Path::new("b.png"), png);
    if id == "multi_asset_sync" {
        let guard = Arc::new(());
        let pending = Arc::downgrade(&guard);
        let a = server.load_builder().with_guard(guard.clone()).load::<Image>("a.png");
        let b = server.load_builder().with_guard(guard).load::<Image>("b.png");
        lab.wait(|s| pending.upgrade().is_none() && s.get(&a).is_some() && s.get(&b).is_some())?;
        return Ok(format!("{} images · {} guards left", lab.world.resource::<Assets<Image>>().len(), pending.strong_count()));
    }
    let first = server.load::<Image>("a.png");
    let loaded = lab.loaded(&first)?;
    match id {
        "asset_loading" => {
            let again = server.load::<Image>("a.png");
            Ok(format!("Shared ID: {} · {} source read(s)", first == again, lab.reads.load(Ordering::Relaxed)))
        }
        "asset_settings" | "repeated_texture" => {
            let before = debug(&loaded.sampler);
            let repeat = id == "repeated_texture";
            let second = server.load_builder().with_settings(move |settings: &mut ImageLoaderSettings| {
                settings.sampler = ImageSampler::nearest();
                if repeat {
                    let sampler = settings.sampler.get_or_init_descriptor();
                    sampler.address_mode_u = ImageAddressMode::Repeat;
                    sampler.address_mode_v = ImageAddressMode::Repeat;
                }
            }).load::<Image>("b.png");
            let ImageSampler::Descriptor(sampler) = &lab.loaded(&second)?.sampler else {
                return Err("sampler settings missing".into());
            };
            if repeat {
                let material = StandardMaterial {
                    base_color_texture: Some(second),
                    uv_transform: Affine2::from_scale(Vec2::new(4.0, 3.0)),
                    ..default()
                };
                let uv = material.uv_transform.transform_point2(Vec2::ONE);
                Ok(format!("U {:?} · V {:?} · UV corner ({}, {})", sampler.address_mode_u, sampler.address_mode_v, uv.x, uv.y))
            } else {
                Ok(format!("{before} → magnification {:?}", sampler.mag_filter))
            }
        }
        _ => {
            if loaded.data != image.data {
                return Err("pixel mismatch after PNG round trip".into());
            }
            let pixel = loaded.pixel_bytes(UVec3::ZERO).map_err(debug)?;
            Ok(format!("{size} PNG bytes · restored RGBA {pixel:?}"))
        }
    }
}
