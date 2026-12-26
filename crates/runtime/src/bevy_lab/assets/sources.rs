//! Image sources local to the example, independent of the studio's asset server.
use bevy::{
    asset::{
        handle_internal_asset_events,
        io::{
            embedded::EmbeddedAssetRegistry,
            memory::{Dir, MemoryAssetReader},
            AssetReader, AssetReaderError, AssetSourceBuilder, AssetSourceBuilders, AssetSourceId,
            PathStream, Reader, VecReader,
        },
        AssetLoader, AssetMetaCheck, AssetServerMode, LoadContext, LoadState, UnapprovedPathMode,
        UntypedAssetLoadFailedEvent,
    },
    camera::{visibility::RenderLayers, RenderTarget},
    image::{CompressedImageFormats, ImageLoader, ImageSampler},
    prelude::*,
    render::render_resource::TextureFormat,
    tasks::IoTaskPool,
    ui::FocusPolicy,
};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use std::{
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
};

const STAGE: RenderLayers = RenderLayers::layer(62);

// Original 64x36 indexed pixel art: a mountain lake at sunset. Keep the PNG
// itself in the binary so the embedded source needs no files or runtime encoder.
const LAKE: &[u8] = b"\
    \x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x40\x00\x00\
    \x00\x24\x08\x03\x00\x00\x00\x0e\xd2\xcc\xa0\x00\x00\x00\x24\x50\x4c\x54\x45\x14\x23\x48\
    \x27\x34\x67\x47\x53\x8e\x83\x5f\x9a\xcf\x74\x90\xff\x9a\x75\xff\xcc\x83\xff\xf3\xb8\x23\
    \x29\x51\x17\x19\x32\x6c\xd6\xc5\xcc\xcd\xf5\xb4\xa6\x57\x52\x00\x00\x01\x57\x49\x44\x41\
    \x54\x78\xda\xcd\x93\xdb\xb2\x83\x20\x0c\x45\x49\x80\x42\x86\xff\xff\xdf\xc3\x55\x13\x08\
    \xa8\x6f\x67\x3d\x74\x46\x9a\xbd\xdc\xd1\xd6\x98\x7f\x48\xda\x5e\xbc\x8b\x7c\x05\x24\x01\
    \x8e\xa4\xe5\x64\x12\x84\x10\x76\x93\x1b\x3e\x36\x58\xdb\x98\x0f\xb3\x7a\x03\xbc\x48\x78\
    \x26\xaf\xa7\x9c\x1a\x7c\x49\x68\xbc\x13\xa4\xa5\x50\xb8\x59\x05\xb4\xe4\x53\xda\xdc\x5f\
    \x13\x58\x4b\x56\x92\x0a\xf2\x28\x70\xf8\xa8\xb5\xab\x20\x15\x05\xe2\x2b\x81\x2d\x02\xa2\
    \xb9\x82\xb5\xa5\xdb\x2e\xcf\x0d\xc8\x1b\xc0\x24\xc0\x67\x41\x19\x32\x2e\x37\x70\x19\x02\
    \xc8\x9f\x5c\x80\x6e\x30\x09\xfa\x29\xb4\x87\x48\x54\x0d\x90\x05\xe0\x44\x83\x6a\xc0\xd5\
    \x30\xf2\x00\x4c\x00\x55\x00\x93\x00\x5d\xef\x21\x04\x30\xf2\xd5\xd0\x56\xc8\x79\xe2\x06\
    \xf1\xa6\x27\x03\xd4\x5d\xfb\x3f\x61\x34\xa0\xde\x80\x40\x11\xa0\xf7\x5e\xe4\x01\x7c\xcf\
    \x13\x5c\x82\xd6\x80\x7a\x07\x5c\x0c\x9e\xe7\x2f\xf2\x7c\x17\xb0\x1a\x8a\xa0\x1a\x8a\xc2\
    \xc3\x51\xd0\xde\x28\xb9\x95\x9f\x64\x1c\x97\x79\x26\x88\xb1\x86\x35\x81\x73\xbe\x31\x9d\
    \xe6\x59\x53\x93\xcc\xa2\x09\x36\x05\xe6\x06\xb7\xc4\xaa\xd4\xf0\xb8\x28\xbf\xff\x3a\xbc\
    \x08\x62\x2e\x54\xe0\x51\xcf\x79\x10\xc4\xba\x52\x5c\x25\xb2\x40\x11\xd4\xcd\xa3\xb6\xc2\
    \x6d\xc8\xf4\x17\xc9\x1e\x41\xb9\xec\xb7\xd2\x56\x90\x71\x26\xc9\xed\xc7\xcf\x22\xb2\xc7\
    \xae\x36\x50\x1c\xf1\x2a\xc0\xd3\x5b\x81\xee\x88\x3f\x94\xe1\xa3\x40\x73\x68\x43\x27\x81\
    \x70\xec\x26\x1e\x04\xcd\x71\xfa\xfa\x0f\xcd\x5a\x26\x7c\x9c\x86\x7f\x6f\x00\x00\x00\x00\
    \x49\x45\x4e\x44\xae\x42\x60\x82";

struct LoggingReader(MemoryAssetReader);

impl AssetReader for LoggingReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        info!("Reading asset: {}", path.display());
        self.0.read(path).await
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        self.0.read_meta(path).await
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        self.0.read_directory(path).await
    }

    async fn is_directory<'a>(&'a self, path: &'a Path) -> Result<bool, AssetReaderError> {
        self.0.is_directory(path).await
    }
}

#[derive(TypePath)]
struct GzipImageLoader;

impl AssetLoader for GzipImageLoader {
    type Asset = Image;
    type Settings = ();
    type Error = io::Error;

    fn extensions(&self) -> &[&str] {
        &["png.gz"]
    }

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> io::Result<Image> {
        let mut gzip = Vec::new();
        reader.read_to_end(&mut gzip).await?;
        let mut png = Vec::new();
        GzDecoder::new(gzip.as_slice()).read_to_end(&mut png)?;
        // Both loaders produce Image. A typed reader would select the last
        // registered Image loader again, so dispatch the inner file by extension.
        let path = context.path().path().with_extension("");
        let decoded = context
            .load_builder()
            .load_untyped_value_from_reader(path, &mut VecReader::new(png))
            .await
            .map_err(io::Error::other)?
            .downcast::<Image>()
            .map_err(|_| io::Error::other("PNG loader did not return an image"))?;
        Ok(decoded.take())
    }
}

#[derive(Component)]
struct PendingImage {
    world: World,
    handle: Handle<Image>,
}

impl PendingImage {
    fn new(path: &'static str) -> io::Result<Self> {
        IoTaskPool::try_get().ok_or_else(|| io::Error::other("Bevy IO pool not initialized"))?;
        let mut sources = AssetSourceBuilders::default();
        let local = Dir::default();
        local.insert_asset(Path::new("lake.png"), LAKE);
        if path.ends_with(".gz") {
            let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
            gzip.write_all(LAKE)?;
            local.insert_asset(Path::new(path), gzip.finish()?);
        }
        sources.insert(
            AssetSourceId::Default,
            AssetSourceBuilder::new(move || {
                Box::new(LoggingReader(MemoryAssetReader {
                    root: local.clone(),
                }))
            }),
        );
        let extra = Dir::default();
        extra.insert_asset(Path::new("sunset.png"), LAKE);
        sources.insert(
            "example_files",
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: extra.clone(),
                })
            }),
        );
        let embedded = EmbeddedAssetRegistry::default();
        embedded.insert_asset(file!().into(), Path::new("lab/lake.png"), LAKE);
        embedded.register_source(&mut sources);

        let server = AssetServer::new_with_meta_check(
            Arc::new(sources.build_sources(false, false)),
            AssetServerMode::Unprocessed,
            AssetMetaCheck::Never,
            false,
            UnapprovedPathMode::Forbid,
        );
        let mut world = World::new();
        world.init_resource::<Messages<UntypedAssetLoadFailedEvent>>();
        super::register::<Image>(&mut world, &server);
        server.register_loader(ImageLoader::new(CompressedImageFormats::NONE));
        server.register_loader(GzipImageLoader);
        let handle = server.load(path);
        world.insert_resource(server);
        Ok(Self { world, handle })
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(Update, show_loaded);
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let path = match id {
        "asset_decompression" => "lake.png.gz",
        "custom_asset_reader" => "lake.png",
        "embedded_asset" => "embedded://lab/lake.png",
        "extra_asset_source" => "example_files://sunset.png",
        _ => return false,
    };
    match PendingImage::new(path) {
        Ok(request) => {
            commands.spawn((ChildOf(root), request));
        }
        Err(error) => error!("Cannot start loading {path}: {error}"),
    }
    true
}

fn show_loaded(
    mut commands: Commands,
    mut pending: Query<(Entity, &ChildOf, &mut PendingImage)>,
    images: Option<ResMut<Assets<Image>>>,
) {
    let Some(mut images) = images else { return };
    for (entity, parent, mut request) in &mut pending {
        let PendingImage { world, handle } = &mut *request;
        handle_internal_asset_events(world);
        if let LoadState::Failed(error) = world.resource::<AssetServer>().load_state(handle.id()) {
            error!("Failed to load {:?}: {error}", handle.path());
            commands.entity(entity).despawn();
            continue;
        }
        let Some(mut image) = world.resource_mut::<Assets<Image>>().remove(handle.id()) else {
            continue;
        };
        // Transfer the decoded pixels, not the private server's asset ID.
        image.sampler = ImageSampler::nearest();
        commands.entity(entity).remove::<PendingImage>().insert((
            Sprite {
                image: images.add(image),
                custom_size: Some(Vec2::new(896., 504.)),
                ..default()
            },
            Transform::from_xyz(0., -40., 0.),
            STAGE,
        ));
        let target = images.add(Image::new_target_texture(
            1280,
            720,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ));
        commands.spawn((
            ChildOf(parent.parent()),
            Camera2d,
            Camera {
                order: -15,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.04, 0.07, 0.12)),
                ..default()
            },
            RenderTarget::Image(target.clone().into()),
            Msaa::Off,
            STAGE,
        ));
        commands.spawn((
            ChildOf(parent.parent()),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ImageNode::new(target),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn source_urls_decode_to_visible_sprites_without_replacing_host_sources() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>();
        plugin(&mut app);
        for (id, path) in [
            ("asset_decompression", "lake.png.gz"),
            ("custom_asset_reader", "lake.png"),
            ("embedded_asset", "embedded://lab/lake.png"),
            ("extra_asset_source", "example_files://sunset.png"),
        ] {
            let world = app.world_mut();
            let root = world.spawn(Node::default()).id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            let request = world.query::<&PendingImage>().single(world).unwrap();
            assert_eq!(request.handle.path().unwrap().to_string(), path);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                app.update();
                let world = app.world_mut();
                if world.query::<&PendingImage>().iter(world).next().is_none() {
                    break;
                }
                assert!(Instant::now() < deadline, "{id} timed out");
                std::thread::yield_now();
            }
            let world = app.world_mut();
            let sprite = world.query::<&Sprite>().single(world).unwrap();
            let lake = world
                .resource::<Assets<Image>>()
                .get(&sprite.image)
                .unwrap();
            assert_eq!(lake.size(), UVec2::new(64, 36));
            assert_eq!(&lake.data.as_ref().unwrap()[..4], &[20, 35, 72, 255]);
            assert!(world.query::<&Camera2d>().single(world).is_ok());
            assert!(world.query::<&ImageNode>().single(world).is_ok());
            assert!(world
                .resource::<AssetServer>()
                .get_source("example_files")
                .is_err());
            world.despawn(root);
        }
    }
}
