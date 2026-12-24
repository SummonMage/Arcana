use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use arcana_package::{ReleaseManifest, RELEASE_FILE};
use arcana_project::project_file;
use arcana_runtime::scene::{ControlledCube, PlacedContentModel};
use arcana_storage::{AssetRecord, Digest};
use bevy::{
    asset::{
        io::{
            memory::{Dir, MemoryAssetReader},
            AssetSourceBuilder,
        },
        AssetPath,
    },
    gltf::Gltf,
    prelude::*,
    world_serialization::prelude::WorldAssetRoot,
};

use arcana_content::{validate, ContentFormat};

const SOURCE: &str = "arcana-local-content";
const MAX_BYTES: u64 = 64 * 1024 * 1024;

pub(super) struct ModelSource(PathBuf);
impl ModelSource {
    pub(super) fn new(project: &Path) -> Self {
        Self(project.to_path_buf())
    }
}

impl Plugin for ModelSource {
    fn build(&self, app: &mut App) {
        let dir = Dir::default();
        let reader = dir.clone();
        app.register_asset_source(
            SOURCE,
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: reader.clone(),
                })
            }),
        );
        app.insert_resource(Models {
            root: self.0.clone(),
            dir,
            loaded: HashMap::new(),
            release: read_bounded(&self.0.join(RELEASE_FILE), 8 * 1024 * 1024)
                .and_then(|bytes| serde_json::from_slice(&bytes).ok()),
        })
        .add_systems(Update, (start_models, attach_models).chain());
    }
}

#[derive(Resource)]
struct Models {
    root: PathBuf,
    dir: Dir,
    release: Option<ReleaseManifest>,
    loaded: HashMap<String, Option<Handle<Gltf>>>,
}

#[derive(Component)]
struct PendingModel(Handle<Gltf>);

fn start_models(
    mut commands: Commands,
    source: Res<AssetServer>,
    mut models: ResMut<Models>,
    placed: Query<(Entity, &PlacedContentModel), Added<PlacedContentModel>>,
) {
    for (entity, model) in &placed {
        if !models.loaded.contains_key(&model.0) {
            let handle = model_bytes(&models.root, models.release.as_ref(), &model.0).map(
                |(bytes, digest)| {
                    let path = PathBuf::from(format!("{}.glb", digest.0));
                    models.dir.insert_asset(&path, bytes);
                    source.load(AssetPath::from_path(&path).into_owned().with_source(SOURCE))
                },
            );
            if handle.is_none() {
                warn!("Could not load placed GLB {}", model.0);
            }
            models.loaded.insert(model.0.clone(), handle);
        }
        if let Some(handle) = &models.loaded[&model.0] {
            commands
                .entity(entity)
                .insert((PendingModel(handle.clone()), Visibility::Inherited));
        }
    }
}

fn attach_models(
    mut commands: Commands,
    gltfs: Res<Assets<Gltf>>,
    pending: Query<(Entity, &PendingModel, Option<&ControlledCube>), Without<WorldAssetRoot>>,
) {
    for (entity, model, controller) in &pending {
        let Some(gltf) = gltfs.get(&model.0) else {
            continue;
        };
        if let Some(scene) = gltf.default_scene.as_ref().or_else(|| gltf.scenes.first()) {
            let mut entity = commands.entity(entity);
            entity.remove::<PendingModel>();
            let root = WorldAssetRoot(scene.clone());
            if let Some(ControlledCube(player)) = controller {
                // The controller is centered; the native-scale GLB is authored at floor origin.
                entity.with_children(|children| {
                    children.spawn((root, Transform::from_xyz(0.0, -player.size / 2.0, 0.0)));
                });
            } else {
                entity.insert(root);
            }
        }
    }
}

fn model_bytes(
    project: &Path,
    release: Option<&ReleaseManifest>,
    id: &str,
) -> Option<(Vec<u8>, Digest)> {
    if id.is_empty()
        || id.len() > 120
        || !id
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || v == b'-' || v == b'_')
    {
        return None;
    }
    let (digest, count, path) = if let Some(release) = release {
        let asset = release
            .assets
            .iter()
            .find(|asset| asset.id == id && asset.content_type == "model/gltf-binary")?;
        (asset.digest.clone(), asset.byte_count, asset.path.clone())
    } else {
        let record_path = project_file(project, &format!("assets/{id}.asset.json")).ok()?;
        let record: AssetRecord =
            serde_json::from_slice(&read_bounded(&record_path, 1024 * 1024)?).ok()?;
        if record.id != id || record.content_type != "model/gltf-binary" {
            return None;
        }
        let path = format!("objects/sha256/{}", record.digest.0);
        (record.digest, record.byte_count, path)
    };
    if !Digest::is_valid_hex(&digest.0) || path != format!("objects/sha256/{}", digest.0) {
        return None;
    }
    let bytes = read_bounded(&project_file(project, &path).ok()?, MAX_BYTES)?;
    if bytes.len() as u64 != count || Digest::of(&bytes) != digest {
        return None;
    }
    validate(ContentFormat::Glb, &bytes).ok()?;
    Some((bytes, digest))
}

fn read_bounded(path: &Path, max: u64) -> Option<Vec<u8>> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > max {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}
