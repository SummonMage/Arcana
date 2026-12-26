//! Headless asset processing and loopback-only URL loading with the sky feature set.
use arcana_runtime::HeadlessPlugin;
use bevy::{
    asset::{
        io::{
            memory::{Dir, MemoryAssetReader, MemoryAssetWriter},
            AssetReader, AssetReaderError, AssetSourceBuilder, AssetSourceId, PathStream, Reader,
            VecReader, Writer,
        },
        processor::{AssetProcessor, FileTransactionLogFactory, LoadTransformAndSave},
        saver::{AssetSaver, SavedAsset},
        transformer::IdentityAssetTransformer,
        AssetMode, AssetPath, AsyncWriteExt,
    },
    image::{
        CompressedImageFormats, ImageFormat, ImageFormatSetting, ImageLoader, ImageLoaderSettings,
        ImageSaver,
    },
    prelude::*,
    reflect::TypePath,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    tasks::block_on,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(10);

// Four solid 4x4 tiles: red, green, blue, white.
fn tile_png() -> Vec<u8> {
    let pixels = (0..64)
        .flat_map(|i| {
            let right = i % 8 >= 4;
            let bottom = i >= 32;
            [
                if right == bottom { 255 } else { 0 },
                if right { 255 } else { 0 },
                if bottom { 255 } else { 0 },
                255,
            ]
        })
        .collect();
    let image = Image::new(
        Extent3d {
            width: 8,
            height: 8,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8Unorm,
        default(),
    );
    let mut png = Vec::new();
    block_on(ImageSaver.save(
        &mut png,
        SavedAsset::from_asset(&image),
        &default(),
        "tile.png".into(),
    ))
    .unwrap();
    png
}

fn wait_for_image(app: &mut App, handle: &Handle<Image>) {
    let start = Instant::now();
    loop {
        app.update();
        let server = app.world().resource::<AssetServer>();
        if server.is_loaded_with_dependencies(handle.id()) {
            return;
        }
        let state = server.load_state(handle.id());
        assert!(!state.is_failed() && start.elapsed() < TIMEOUT, "{state:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

// The optional upstream compressor isn't enabled. Use BC1's solid-block encoding
// for this tile atlas, with Bevy's real processor, KTX2 loader and processed store.
#[derive(TypePath)]
struct TileSaver;

impl AssetSaver for TileSaver {
    type Asset = Image;
    type Settings = ();
    type OutputLoader = ImageLoader;
    type Error = std::io::Error;

    async fn save(
        &self,
        writer: &mut Writer,
        asset: SavedAsset<'_, '_, Image>,
        _: &(),
        _: AssetPath<'_>,
    ) -> Result<ImageLoaderSettings, Self::Error> {
        assert_eq!(asset.size(), UVec2::splat(8));
        let pixels = asset.data.as_ref().unwrap();
        // KTX2: VK_FORMAT_BC1_RGB_UNORM_BLOCK, 2D, one face, four levels.
        let mut bytes = b"\xabKTX 20\xbb\r\n\x1a\n".to_vec();
        const DFD_OFFSET: u32 = 80 + 4 * 24;
        const DATA_OFFSET: u64 = (DFD_OFFSET + 44).next_multiple_of(8) as u64;
        for field in [
            131, 1, 8, 8, 0, 0, 1, 4, 0, DFD_OFFSET, 44, 0, 0, 0, 0, 0, 0,
        ] {
            bytes.extend(field.to_le_bytes());
        }
        // Level index is largest first; KTX2 payloads are smallest first.
        for (offset, size) in [(24, 32_u64), (16, 8), (8, 8), (0, 8)] {
            bytes.extend((DATA_OFFSET + offset).to_le_bytes());
            bytes.extend(size.to_le_bytes());
            bytes.extend(size.to_le_bytes());
        }
        // Khronos basic data format descriptor: BC1A, linear RGB, 4x4,
        // one 64-bit color sample per block.
        bytes.extend([
            44, 0, 0, 0, 0, 0, 0, 0, 2, 0, 40, 0, 128, 1, 1, 0, 3, 3, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 63, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255,
        ]);
        bytes.resize(DATA_OFFSET as usize, 0);
        for side in [1_usize, 2, 4, 8] {
            // Box-filter the source footprint for each solid mip block.
            let span = (4 * 8 / side).min(8);
            for y in (0..8).step_by(span) {
                for x in (0..8).step_by(span) {
                    let mut sum = [0_usize; 3];
                    for row in y..y + span {
                        for col in x..x + span {
                            for (channel, total) in sum.iter_mut().enumerate() {
                                *total += pixels[4 * (row * 8 + col) + channel] as usize;
                            }
                        }
                    }
                    let [r, g, b] = sum.map(|v| (v / (span * span)) as u16);
                    let rgb565 = (r >> 3) << 11 | (g >> 2) << 5 | (b >> 3);
                    bytes.extend(rgb565.to_le_bytes());
                    bytes.extend([0; 6]); // All texels select endpoint zero.
                }
            }
        }
        writer.write_all(&bytes).await?;
        Ok(ImageLoaderSettings {
            format: ImageFormatSetting::Format(ImageFormat::Ktx2),
            is_srgb: false,
            ..default()
        })
    }
}

#[test]
fn compressed_image_saver() {
    type Pipeline = LoadTransformAndSave<ImageLoader, IdentityAssetTransformer<Image>, TileSaver>;
    let input = Dir::default();
    let output = Dir::default();
    let path = Path::new("tile.png");
    input.insert_asset(path, tile_png());
    let src = input.clone();
    let dst = output.clone();
    let sink = output.clone();
    let source = AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: src.clone() }))
        .with_writer(move |_| {
            Some(Box::new(MemoryAssetWriter {
                root: input.clone(),
            }))
        })
        .with_processed_reader(move || Box::new(MemoryAssetReader { root: dst.clone() }))
        .with_processed_writer(move |_| Some(Box::new(MemoryAssetWriter { root: sink.clone() })));
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_asset_source(AssetSourceId::Default, source)
        .add_plugins(AssetPlugin {
            mode: AssetMode::Processed,
            use_asset_processor_override: Some(true),
            ..default()
        })
        .init_asset::<Image>()
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .register_asset_loader(ImageLoader::new(CompressedImageFormats::BC))
        .register_asset_processor(Pipeline::new(IdentityAssetTransformer::new(), TileSaver))
        .set_default_asset_processor::<Pipeline>("png");
    let log =
        std::env::temp_dir().join(format!("arcana-{}.log", bevy::asset::uuid::Uuid::new_v4()));
    app.world()
        .resource::<AssetProcessor>()
        .data()
        .set_log_factory(Box::new(FileTransactionLogFactory {
            file_path: log.clone(),
        }))
        .unwrap();
    let texture = app.world().resource::<AssetServer>().load("tile.png");
    wait_for_image(&mut app, &texture);
    std::fs::remove_file(log).unwrap();

    let world = app.world_mut();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let material = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color_texture: Some(texture),
            ..default()
        });
    let cube = world.spawn((Mesh3d(mesh), MeshMaterial3d(material))).id();
    let material = world.get::<MeshMaterial3d<StandardMaterial>>(cube).unwrap();
    let map = &world
        .resource::<Assets<StandardMaterial>>()
        .get(&material.0)
        .unwrap()
        .base_color_texture;
    let image = world
        .resource::<Assets<Image>>()
        .get(map.as_ref().unwrap())
        .unwrap();
    assert_eq!(image.size(), UVec2::splat(8));
    assert_eq!(image.texture_descriptor.format, TextureFormat::Bc1RgbaUnorm);
    assert_eq!(image.texture_descriptor.mip_level_count, 4);
    let saved = output.get_asset(path).unwrap();
    assert!(saved.value().starts_with(b"\xabKTX 20\xbb"));
    let data = image.data.as_ref().unwrap();
    assert_eq!(data.len(), 32 + 8 + 8 + 8);
    let colors: Vec<_> = data
        .chunks_exact(8)
        .map(|block| u16::from_le_bytes([block[0], block[1]]))
        .collect();
    assert_eq!(
        colors,
        [0xf800, 0x07e0, 0x001f, 0xffff, 0x7bef, 0x7bef, 0x7bef]
    );
}

// No http/https feature: expose exactly one ephemeral loopback origin to
// AssetServer. The transport never resolves or connects to a URL-supplied host.
struct LoopbackReader(SocketAddr);

impl AssetReader for LoopbackReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        if path != Path::new(&format!("{}/tile.png", self.0)) {
            return Err(AssetReaderError::NotFound(path.to_owned()));
        }
        let mut stream = TcpStream::connect_timeout(&self.0, TIMEOUT)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        write!(
            stream,
            "GET /tile.png HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.0
        )?;
        let mut response = BufReader::new(stream);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            if response.read_line(&mut headers)? == 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
            }
        }
        assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
        let mut body = Vec::new();
        response.read_to_end(&mut body)?;
        Ok(VecReader::new(body))
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        Err::<VecReader, _>(AssetReaderError::NotFound(path.to_owned()))
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        Err(AssetReaderError::NotFound(path.to_owned()))
    }

    async fn is_directory<'a>(&'a self, _: &'a Path) -> Result<bool, AssetReaderError> {
        Ok(false)
    }
}

#[test]
#[ignore = "requires permission to bind an IPv4 loopback socket"]
fn web_asset() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_asset_source(
            "http",
            AssetSourceBuilder::new(move || Box::new(LoopbackReader(addr))),
        )
        .add_plugins(AssetPlugin::default())
        .init_asset::<Image>()
        .register_asset_loader(ImageLoader::new(CompressedImageFormats::NONE));
    let image = app
        .world()
        .resource::<AssetServer>()
        .load(format!("http://{addr}/tile.png"));
    let sprite = app
        .world_mut()
        .spawn(Sprite::from_image(image.clone()))
        .id();
    assert!(!app.world().resource::<Assets<Image>>().contains(&image));

    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    let (mut stream, peer) = loop {
        match listener.accept() {
            Ok(connection) => break connection,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(start.elapsed() < TIMEOUT, "missing HTTP request");
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => panic!("{e}"),
        }
    };
    assert!(peer.ip().is_loopback());
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    stream.set_write_timeout(Some(TIMEOUT)).unwrap();
    let request: Vec<_> = BufReader::new(&stream)
        .lines()
        .map(Result::unwrap)
        .take_while(|line| !line.is_empty())
        .collect();
    assert_eq!(request[0], "GET /tile.png HTTP/1.1");
    assert_eq!(request[1], format!("Host: {addr}"));
    let png = tile_png();
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", png.len()).unwrap();
    stream.write_all(&png).unwrap();
    drop(stream);
    wait_for_image(&mut app, &image);
    let handle = &app.world().get::<Sprite>(sprite).unwrap().image;
    let texture = app.world().resource::<Assets<Image>>().get(handle).unwrap();
    assert_eq!(texture.size(), UVec2::splat(8));
    assert_eq!(&texture.data.as_ref().unwrap()[..4], &[255, 0, 0, 255]);
}
