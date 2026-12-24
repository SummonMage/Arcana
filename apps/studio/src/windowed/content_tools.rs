//! Render project models from the saved scene or a staged review.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use arcana_content::ContentFormat;
use arcana_project::{ContentModel, PlayerController};
use arcana_runtime::scene::parse_transform;
use bevy::{
    asset::{
        io::{
            memory::{Dir, MemoryAssetReader},
            AssetSourceBuilder,
        },
        AssetApp,
    },
    gltf::Gltf,
    prelude::*,
    world_serialization::prelude::WorldAssetRoot,
};

use super::model_review::{LiveDraft, Placement};
use super::{Editor, StudioSession};

pub(super) fn live_draft<'a>(editor: &'a Editor, session: &StudioSession) -> Option<&'a LiveDraft> {
    if editor.pending.is_none()
        && editor.author_job.is_some()
        && editor.author_revision == session.revision()
    {
        editor.model_draft.as_ref()
    } else {
        None
    }
}

const MODEL_SOURCE: &str = "studio-content";

#[derive(Resource, Default)]
pub(super) struct ProjectModels(Dir);

pub(super) struct ProjectModelSourcePlugin;

impl Plugin for ProjectModelSourcePlugin {
    fn build(&self, app: &mut App) {
        let directory = Dir::default();
        let reader_directory = directory.clone();
        app.register_asset_source(
            MODEL_SOURCE,
            AssetSourceBuilder::new(move || {
                Box::new(MemoryAssetReader {
                    root: reader_directory.clone(),
                })
            }),
        );
        app.insert_resource(ProjectModels(directory));
    }
}

#[derive(Component)]
pub(super) struct ModelVisual {
    key: String,
    gltf: Handle<Gltf>,
}

#[derive(Default)]
pub(super) struct ModelCache {
    project: Option<PathBuf>,
    observed_revision: Option<u64>,
    observed_terrain: u64,
    pending: Option<arcana_project::Scene>,
    draft: Option<(String, Placement)>,
    entities: BTreeMap<String, Entity>,
    player: Option<(String, Transform)>,
    attempts: BTreeSet<String>,
    paths: BTreeMap<String, PathBuf>,
}

pub(super) fn scene_models(
    mut commands: Commands,
    session: Res<StudioSession>,
    editor: Res<Editor>,
    live: Res<super::live::LiveWalk>,
    terrain: Res<super::terrain_tools::TerrainRender>,
    memory: Res<ProjectModels>,
    server: Res<AssetServer>,
    gltfs: Res<Assets<Gltf>>,
    visuals: Query<(&ModelVisual, Option<&WorldAssetRoot>)>,
    mut cache: Local<ModelCache>,
) {
    let project = session.project_root();
    let revision = session.revision();
    let pending = editor.pending.as_ref().map(|pending| &pending.candidate);
    let draft = live_draft(&editor, &session);
    let draft_key = draft.map(|draft| (draft.model.sha256.clone(), draft.placement));
    if cache.project.as_deref() != project {
        for (_, entity) in std::mem::take(&mut cache.entities) {
            commands.entity(entity).despawn();
        }
        cache.project = project.map(Path::to_path_buf);
        cache.observed_revision = None;
    }
    if cache.observed_revision != Some(revision)
        || cache.pending.as_ref() != pending
        || cache.observed_terrain != terrain.generation
        || cache.draft != draft_key
    {
        cache.observed_revision = Some(revision);
        cache.observed_terrain = terrain.generation;
        cache.pending = pending.cloned();
        cache.draft = draft_key;
        let scene = pending.or_else(|| session.scene());
        let player_draft = draft.is_some_and(|draft| draft.placement == Placement::Player);
        cache.player = scene
            .into_iter()
            .flat_map(|scene| &scene.entities)
            .find_map(|entity| {
                PlayerController::from_entity(entity).map(|controller| (entity, controller))
            })
            .filter(|(entity, _)| player_draft || ContentModel::from_entity(entity).is_some())
            .map(|(entity, controller)| {
                (
                    entity.id.0.clone(),
                    Transform::from_translation(Vec3::from_array(controller.spawn)),
                )
            });
        let mut models = scene
            .into_iter()
            .flat_map(|scene| &scene.entities)
            .filter_map(|entity| {
                ContentModel::from_entity(entity).map(|model| {
                    (
                        entity.id.0.clone(),
                        PlayerController::from_entity(entity).map_or_else(
                            || {
                                entity
                                    .components
                                    .iter()
                                    .find(|component| component.kind == "Transform")
                                    .and_then(|component| parse_transform(&component.data))
                                    .unwrap_or_default()
                            },
                            |controller| {
                                Transform::from_translation(Vec3::from_array(controller.spawn))
                            },
                        ),
                        model.asset_id,
                    )
                })
            })
            .collect::<Vec<_>>();
        let draft_id = if let Some(draft) = draft {
            match draft.placement {
                Placement::Player => cache.player.clone(),
                Placement::Scene { position } => Some((
                    ":studio-live-model".into(),
                    Transform::from_translation(Vec3::from_array(position)),
                )),
            }
            .map(|(id, pose)| {
                models.retain(|(placed, _, _)| *placed != id);
                models.push((id.clone(), pose, ":studio-live-model".into()));
                id
            })
        } else {
            None
        };
        models.extend(
            terrain
                .scatter
                .iter()
                .enumerate()
                .map(|(i, (id, pose))| (format!(":terrain-scatter:{i}"), *pose, id.clone())),
        );
        let keep = models
            .iter()
            .map(|(id, _, _)| id.clone())
            .collect::<BTreeSet<_>>();
        cache.entities.retain(|id, entity| {
            if keep.contains(id) {
                true
            } else {
                commands.entity(*entity).despawn();
                false
            }
        });
        if !models.is_empty() {
            let Ok(catalog) = session.content_catalog() else {
                return;
            };
            for (id, pose, asset_id) in models {
                let generated = draft
                    .filter(|_| draft_id.as_ref() == Some(&id))
                    .map(|draft| &draft.model)
                    .or_else(|| {
                        editor
                            .pending
                            .as_ref()
                            .and_then(|pending| pending.generated_models.get(&asset_id))
                            .map(|(model, _)| model)
                    });
                let Some(key) = generated.map(|model| model.sha256.clone()).or_else(|| {
                    catalog
                        .entries
                        .get(&asset_id)
                        .filter(|entry| entry.format == ContentFormat::Glb)
                        .map(|entry| entry.sha256.clone())
                }) else {
                    continue;
                };
                if let Some(&entity) = cache.entities.get(&id) {
                    if visuals
                        .get(entity)
                        .is_ok_and(|(visual, _)| visual.key == key)
                    {
                        commands.entity(entity).insert(pose);
                        continue;
                    }
                    commands.entity(entity).despawn();
                    cache.entities.remove(&id);
                }
                if !cache.paths.contains_key(&key) {
                    let path = PathBuf::from(format!("{key}.glb"));
                    if cache.attempts.insert(key.clone()) {
                        let bytes = if let Some(model) = generated {
                            Ok(model.bytes.clone())
                        } else {
                            session.content_model_bytes(&asset_id)
                        };
                        match bytes {
                            Ok(bytes) => {
                                memory.0.insert_asset(&path, bytes);
                                cache.paths.insert(key.clone(), path);
                            }
                            Err(err) => {
                                warn!("Could not load content model {asset_id}: {err}")
                            }
                        }
                    }
                }
                let Some(path) = cache.paths.get(&key) else {
                    continue;
                };
                let asset_path = bevy::asset::AssetPath::from_path(path)
                    .into_owned()
                    .with_source(MODEL_SOURCE);
                let gltf = server.load(asset_path);
                let entity = commands
                    .spawn((
                        Name::new(format!("Content: {id}")),
                        ModelVisual { key, gltf },
                        pose,
                        Visibility::default(),
                    ))
                    .id();
                cache.entities.insert(id, entity);
            }
        }
    }
    if let Some((id, spawn_pose)) = &cache.player {
        if let Some(&entity) = cache.entities.get(id) {
            let pose = if pending.is_none() && live.is_walking() {
                live.player_pose().map_or(*spawn_pose, |pose| {
                    Transform::from_translation(pose.translation - Vec3::Y * (pose.scale.y * 0.5))
                })
            } else {
                *spawn_pose
            };
            commands.entity(entity).insert(pose);
        }
    }
    for &entity in cache.entities.values() {
        let Ok((visual, None)) = visuals.get(entity) else {
            continue;
        };
        let Some(gltf) = gltfs.get(&visual.gltf) else {
            continue;
        };
        let Some(scene) = gltf.default_scene.as_ref().or_else(|| gltf.scenes.first()) else {
            continue;
        };
        commands
            .entity(entity)
            .insert(WorldAssetRoot(scene.clone()));
    }
}
