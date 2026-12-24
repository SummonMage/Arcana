//! Render saved terrain and terrain changes staged for review.

use std::sync::Arc;

use arcana_project::{terrain::TerrainRef, ProjectError, Scene};
use arcana_runtime::terrain::TerrainGround;
use arcana_terrain::{ChunkCoord, Heightfield, TerrainVisualBake};
use bevy::prelude::*;

use super::{Editor, StudioSession};

/// A missing reference explicitly hides committed terrain. A missing override
/// leaves it alone.
pub(super) struct PendingTerrain {
    reference: Option<TerrainRef>,
    bytes: Option<Vec<u8>>,
}

impl PendingTerrain {
    pub(super) fn new(
        session: &StudioSession,
        candidate: &Scene,
        bytes: Option<Vec<u8>>,
    ) -> Result<Option<Arc<Self>>, ProjectError> {
        let reference = candidate.terrain()?;
        let loaded = session.scene().map(Scene::terrain).transpose()?.flatten();
        Ok((bytes.is_some() || reference != loaded).then(|| Arc::new(Self { reference, bytes })))
    }

    fn load(&self, session: &StudioSession) -> Option<(TerrainGround, [f32; 3])> {
        let reference = self.reference.as_ref()?;
        let ground = match &self.bytes {
            Some(bytes) => {
                let visuals = TerrainVisualBake::from_bytes(bytes).ok()?;
                Some(TerrainGround::from_visual_bake(reference.origin, visuals))
            }
            None => TerrainGround::load(session.project_root()?, reference).ok(),
        }?;
        Some((ground, reference.origin))
    }
}

#[derive(Resource, Default)]
pub(super) struct TerrainRender {
    key: Option<(Option<std::path::PathBuf>, Option<TerrainRef>)>,
    chunks: std::collections::HashMap<ChunkCoord, Entity>,
    water: Vec<Entity>,
    previous: Option<([f32; 3], Heightfield, bool)>,
    bounds: Option<(Vec3, f32)>,
    pending: Option<Arc<PendingTerrain>>,
    pub(super) scatter: Vec<(String, Transform)>,
    pub(super) generation: u64,
}

impl TerrainRender {
    pub(super) fn bounds(&self) -> Option<(Vec3, f32)> {
        self.bounds
    }
}

pub(super) fn render(
    mut commands: Commands,
    session: Res<StudioSession>,
    editor: Res<Editor>,
    mut render: ResMut<TerrainRender>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let reference = session
        .scene()
        .and_then(|scene| scene.terrain().ok().flatten());
    let key = (
        session.project_root().map(std::path::Path::to_path_buf),
        reference.clone(),
    );
    let pending = editor
        .pending
        .as_ref()
        .filter(|pending| {
            editor.has_visible_proposal() && pending.proposal.base_revision == session.revision()
        })
        .and_then(|pending| pending.terrain.as_ref());
    let same_pending = match (render.pending.as_ref(), pending) {
        (None, None) => true,
        (Some(previous), Some(next)) => Arc::ptr_eq(previous, next),
        _ => false,
    };
    if render.key.as_ref() == Some(&key) && same_pending {
        return;
    }
    for chunk in render.water.drain(..) {
        commands.entity(chunk).despawn();
    }
    render.key = Some(key);
    render.pending = pending.cloned();
    render.generation = render.generation.wrapping_add(1);
    render.scatter.clear();
    render.bounds = None;
    let ground = match pending {
        Some(candidate) => candidate.load(&session),
        None => reference.and_then(|reference| {
            let ground = TerrainGround::load(session.project_root()?, &reference).ok()?;
            Some((ground, reference.origin))
        }),
    };
    let Some((ground, origin)) = ground else {
        render.previous = None;
        for (_, entity) in render.chunks.drain() {
            commands.entity(entity).despawn();
        }
        return;
    };
    let grid = ground.visuals().heightfield().layout();
    render.scatter = ground
        .scatter_instances()
        .map(|placement| {
            (
                placement.asset.0.clone(),
                Transform::from_translation(placement.position)
                    .with_rotation(Quat::from_rotation_y(placement.yaw_radians)),
            )
        })
        .collect();
    let step = grid.spacing_mm as f32 / 1000.0;
    let size = Vec2::new(grid.cells_x as f32 * step, grid.cells_z as f32 * step);
    let center = Vec3::from_array(origin) + Vec3::new(size.x * 0.5, 0.0, size.y * 0.5);
    render.bounds = Some((center, (size.length() * 0.5).max(1.0)));
    let field = ground.visuals().heightfield();
    let painted = ground.visuals().has_paint();
    let partial = render
        .previous
        .as_ref()
        .and_then(|(prior_origin, prior, was_painted)| {
            (*prior_origin == origin && !painted && !was_painted)
                .then(|| field.changed_chunks_since(prior))
                .flatten()
        });
    let coords = partial.unwrap_or_else(|| {
        for (_, entity) in render.chunks.drain() {
            commands.entity(entity).despawn();
        }
        field.chunks().collect()
    });
    render.previous = Some((origin, field.clone(), painted));
    if !coords.is_empty() {
        let material = materials.add(ground.render_material());
        for (coord, mesh) in ground.render_selected_chunks(coords.into_iter()) {
            if let Some(entity) = render.chunks.remove(&coord) {
                commands.entity(entity).despawn();
            }
            let entity = commands
                .spawn((
                    Mesh3d(meshes.add(mesh)),
                    MeshMaterial3d(material.clone()),
                    Transform::default(),
                ))
                .id();
            render.chunks.insert(coord, entity);
        }
    }
    let water = materials.add(arcana_runtime::terrain::water_material());
    for surface in ground.water_surfaces() {
        render.water.push(
            commands
                .spawn((
                    Mesh3d(
                        meshes.add(
                            Plane3d::default()
                                .mesh()
                                .size(surface.size.x, surface.size.y),
                        ),
                    ),
                    MeshMaterial3d(water.clone()),
                    Transform::from_translation(surface.center),
                ))
                .id(),
        );
    }
}
