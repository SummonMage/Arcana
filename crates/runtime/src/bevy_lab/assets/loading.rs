//! Load local RON fixtures without changing the host application's asset sources.
use super::{debug, register, Result};
use bevy::{
    asset::{
        handle_internal_asset_events,
        io::{
            file::FileAssetReader, AssetSourceBuilder, AssetSourceBuilders, AssetSourceId, Reader,
        },
        uuid::Uuid,
        AssetLoader, AssetMetaCheck, AssetServerMode, LoadContext, LoadState, UnapprovedPathMode,
        UntypedAssetLoadFailedEvent,
    },
    camera::{visibility::RenderLayers, RenderTarget},
    mesh::VertexAttributeValues,
    prelude::*,
    render::render_resource::TextureFormat,
    tasks::IoTaskPool,
    ui::FocusPolicy,
};
use std::{
    fs, io,
    path::PathBuf,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

const STAGE: RenderLayers = RenderLayers::layer(63);
const PAIR: &[(&str, &str)] = &[(
    "pair.ron",
    "(rgb: (42, 211, 204), inner: 0.76, links: [(-0.8, 1.0), (0.8, -1.0)])",
)];
const CHAIN: &[(&str, &str)] = &[
    (
        "jade.ron",
        "(rgb: (42, 211, 204), inner: 0.82, links: [(-1.6, 1.0)])",
    ),
    (
        "amber.ron",
        "(rgb: (255, 168, 52), inner: 0.76, links: [(0.0, -1.0)])",
    ),
    (
        "iris.ron",
        "(rgb: (155, 128, 255), inner: 0.82, links: [(1.6, 1.0)])",
    ),
];

#[derive(Asset, TypePath, serde::Deserialize)]
struct Design {
    rgb: [u8; 3],
    inner: f32,
    // Horizontal offset and tilt of each instance of this design.
    links: Vec<(f32, f32)>,
}

#[derive(TypePath)]
struct DesignLoader;

impl AssetLoader for DesignLoader {
    type Asset = Design;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<Design> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        ron::de::from_bytes(&bytes).map_err(io::Error::other)
    }

    fn extensions(&self) -> &[&str] {
        &["ron"]
    }
}

struct Directory(PathBuf);

impl Directory {
    fn create() -> io::Result<Self> {
        let path = std::path::absolute(std::env::temp_dir())?
            .join(format!("arcana-loading-{}", Uuid::new_v4()));
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Component)]
struct Pending {
    world: World,
    handles: Vec<Handle<Design>>,
    barrier: Weak<Directory>,
}

impl Pending {
    fn new(directory: &Arc<Directory>, files: &[(&'static str, &str)]) -> Result<Self> {
        IoTaskPool::try_get().ok_or("Bevy IO pool not initialized")?;
        for (path, contents) in files {
            fs::write(directory.0.join(path), contents).map_err(debug)?;
        }
        let mut sources = AssetSourceBuilders::default();
        let root = directory.0.clone();
        sources.insert(
            AssetSourceId::Default,
            AssetSourceBuilder::new(move || Box::new(FileAssetReader::new(&root))),
        );
        let server = AssetServer::new_with_meta_check(
            Arc::new(sources.build_sources(false, false)),
            AssetServerMode::Unprocessed,
            AssetMetaCheck::Never,
            false,
            UnapprovedPathMode::Forbid,
        );
        let mut world = World::new();
        world.init_resource::<Messages<UntypedAssetLoadFailedEvent>>();
        register::<Design>(&mut world, &server);
        server.register_loader(DesignLoader);

        // Queue every read before polling any of them. The last worker releases
        // the directory, even if the preview was closed while IO was in flight.
        let handles = files
            .iter()
            .map(|&(path, _)| {
                server
                    .load_builder()
                    .with_guard(directory.clone())
                    .load(path)
            })
            .collect();
        world.insert_resource(server);
        Ok(Self {
            world,
            handles,
            barrier: Arc::downgrade(directory),
        })
    }

    fn ready(&mut self) -> Result<bool> {
        // Allow the tiny local reads to finish even in a tight headless frame
        // loop, but defer to a later update rather than stall on slow storage.
        let start = Instant::now();
        while self.barrier.strong_count() != 0 {
            if start.elapsed() >= Duration::from_millis(2) {
                return Ok(false);
            }
            std::thread::yield_now();
        }
        // Dropping the guard means completion, not success. Drain the worker
        // results into this server's Assets before publishing anything.
        handle_internal_asset_events(&mut self.world);
        let server = self.world.resource::<AssetServer>();
        for handle in &self.handles {
            match server.load_state(handle.id()) {
                LoadState::Loaded => {}
                LoadState::Failed(error) => return Err(debug(error)),
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(Update, show_loaded);
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let files = match id {
        "asset_loading" => PAIR,
        "multi_asset_sync" => CHAIN,
        _ => return false,
    };
    match Directory::create()
        .map_err(debug)
        .and_then(|dir| Pending::new(&Arc::new(dir), files))
    {
        Ok(pending) => {
            commands.spawn((ChildOf(root), pending));
        }
        Err(error) => error!("Cannot start {id}: {error}"),
    }
    true
}

fn show_loaded(
    mut commands: Commands,
    mut pending: Query<(Entity, &ChildOf, &mut Pending)>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (entity, parent, mut batch) in &mut pending {
        match batch.ready() {
            Ok(false) => continue,
            Err(error) => {
                error!("Could not load design: {error}");
                commands.entity(entity).despawn();
                continue;
            }
            Ok(true) => {}
        }
        let root = parent.parent();
        commands.entity(entity).despawn();
        let designs = batch.world.resource::<Assets<Design>>();
        for handle in &batch.handles {
            let design = designs.get(handle).expect("successfully loaded design");
            let mesh = meshes.add(banded_ring(design.inner));
            let [r, g, b] = design.rgb;
            let material = materials.add(StandardMaterial {
                base_color: Color::srgb_u8(r, g, b),
                metallic: 0.2,
                perceptual_roughness: 0.35,
                ..default()
            });
            for &(x, tilt) in &design.links {
                commands.spawn((
                    ChildOf(root),
                    STAGE,
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_xyz(x, 0., 0.).with_rotation(Quat::from_rotation_x(tilt)),
                ));
            }
        }
        let screen = images.add(Image::new_target_texture(
            768,
            432,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ));
        commands.spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ImageNode::new(screen.clone()),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
        commands.spawn((
            ChildOf(root),
            STAGE,
            Camera3d::default(),
            Camera {
                order: -16,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.04, 0.09, 0.16)),
                ..default()
            },
            RenderTarget::Image(screen.into()),
            Msaa::Off,
            Transform::from_xyz(0., 0., 4.6).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        commands.spawn((
            ChildOf(root),
            STAGE,
            DirectionalLight::default(),
            Transform::from_xyz(-4., 6., 5.).looking_at(Vec3::ZERO, Vec3::Y),
        ));
    }
}

fn banded_ring(inner: f32) -> Mesh {
    let mut mesh = Torus::new(inner, 1.14).mesh().major_resolution(96).build();
    if let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        let colors: Vec<[f32; 4]> = uvs
            .iter()
            .map(|[u, _]| {
                let shade = if (u * 96.).round() as u32 % 12 < 2 {
                    0.18
                } else {
                    1.
                };
                [shade, shade, shade, 1.]
            })
            .collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>();
        plugin(&mut app);
        let root = app.world_mut().spawn_empty().id();
        (app, root)
    }

    #[test]
    fn local_pair_shares_both_handles() {
        let (mut app, root) = setup();
        assert!(spawn(
            "asset_loading",
            root,
            &mut app.world_mut().commands()
        ));
        app.world_mut().flush();
        for _ in 0..5 {
            app.update();
        }
        let world = app.world_mut();
        let mut query = world.query::<(&Mesh3d, &MeshMaterial3d<StandardMaterial>, &Transform)>();
        let links: Vec<_> = query.iter(world).collect();
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].0.id(), links[1].0.id());
        assert_eq!(links[0].1.id(), links[1].1.id());
        assert_ne!(links[0].2.translation, links[1].2.translation);
    }

    #[test]
    fn parallel_reads_publish_one_image_only_after_last_guard() {
        let (mut app, root) = setup();
        let guard = Arc::new(Directory::create().unwrap());
        let batch = Pending::new(&guard, CHAIN).unwrap();
        assert_eq!(batch.handles.len(), 3);
        for (handle, (path, data)) in batch.handles.iter().zip(CHAIN) {
            assert_eq!(handle.path().unwrap().path(), std::path::Path::new(path));
            assert_eq!(fs::read_to_string(guard.0.join(path)).unwrap(), *data);
        }
        app.world_mut().spawn((ChildOf(root), batch));
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<&ImageNode>().iter(world).count(), 0);
        assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 0);
        drop(guard);
        for _ in 0..4 {
            app.update();
        }
        let world = app.world_mut();
        assert_eq!(world.query::<&ImageNode>().iter(world).count(), 1);
        assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 3);
        assert_eq!(world.resource::<Assets<StandardMaterial>>().len(), 3);
    }

    #[test]
    fn failed_read_never_publishes_partial_scene() {
        let (mut app, root) = setup();
        let files = [CHAIN[0], ("broken.ron", "not a design")];
        let batch = Pending::new(&Arc::new(Directory::create().unwrap()), &files).unwrap();
        app.world_mut().spawn((ChildOf(root), batch));
        for _ in 0..5 {
            app.update();
        }
        let world = app.world_mut();
        assert_eq!(world.query::<&Pending>().iter(world).count(), 0);
        assert_eq!(world.query::<&ImageNode>().iter(world).count(), 0);
        assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 0);
    }
}
