use arcana_mage_bridge::{Change, ChangeProposal};
use std::path::Path;

use arcana_project::terrain::{
    terrain_bake_sha256, TerrainEditRecipe, TerrainLayout, TerrainRef, TerrainSource,
    TERRAIN_EDIT_VERSION,
};
use arcana_project::{project_file, Scene};
use arcana_runtime::terrain::TerrainGround;
use arcana_terrain::{Heightfield, TerrainBake, TerrainVisualBake, MAX_TERRAIN_VISUAL_BYTES};

use super::{fs, io, ApplyReport, EditSource, StagedFile, StudioError, StudioSession};

const MAX_TERRAIN_BYTES: u64 = MAX_TERRAIN_VISUAL_BYTES as u64;
const MAX_RECIPE_BYTES: u64 = 2 * 1024 * 1024;

pub(super) struct PreparedTerrain {
    pub path: String,
    pub bytes: Vec<u8>,
    pub recipe_bytes: Vec<u8>,
}

impl StudioSession {
    /// Load a scene's saved terrain using the same bake reader as Player. The
    /// supplied scene can also be a not-yet-applied headless playtest candidate.
    pub fn load_terrain_ground(
        project_root: Option<&Path>,
        scene: &Scene,
    ) -> Result<Option<TerrainGround>, StudioError> {
        scene
            .terrain()?
            .map(|reference| {
                let root = project_root.ok_or(StudioError::NoProject)?;
                Ok(TerrainGround::load(root, &reference)?)
            })
            .transpose()
    }

    pub fn terrain_heightfield(&self) -> Result<Option<(TerrainRef, Heightfield)>, StudioError> {
        Ok(Self::terrain_visual_for(
            self.project_root(),
            self.scene().ok_or(StudioError::NoScene)?,
        )?
        .map(|(reference, visual)| (reference, visual.into_heightfield())))
    }

    pub fn terrain_visual_for(
        project_root: Option<&Path>,
        scene: &Scene,
    ) -> Result<Option<(TerrainRef, TerrainVisualBake)>, StudioError> {
        let Some(reference) = scene.terrain()? else {
            return Ok(None);
        };
        let root = project_root.ok_or(StudioError::NoProject)?;
        let path = project_file(root, &reference.path)?;
        let visual = TerrainVisualBake::from_bytes(&read_limited(&path, MAX_TERRAIN_BYTES)?)
            .map_err(invalid)?;
        Ok(Some((reference, visual)))
    }

    pub fn terrain_recipe(
        &self,
    ) -> Result<Option<(TerrainLayout, TerrainEditRecipe)>, StudioError> {
        Self::terrain_recipe_for(
            self.project_root(),
            self.scene().ok_or(StudioError::NoScene)?,
        )
    }

    pub fn terrain_recipe_for(
        project_root: Option<&Path>,
        scene: &Scene,
    ) -> Result<Option<(TerrainLayout, TerrainEditRecipe)>, StudioError> {
        let Some(reference) = scene.terrain()? else {
            return Ok(None);
        };
        let root = project_root.ok_or(StudioError::NoProject)?;
        let path = project_file(root, &recipe_path(&reference.path))?;
        let bytes = match read_limited(&path, MAX_RECIPE_BYTES) {
            Err(StudioError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {
                // The previous bake is our immutable source. Do not create a
                // sidecar or rewrite the loaded bake just to inspect or edit it.
                let bytes = read_limited(&project_file(root, &reference.path)?, MAX_TERRAIN_BYTES)?;
                let visual = TerrainVisualBake::from_bytes(&bytes).map_err(invalid)?;
                let layout = visual.heightfield.layout();
                let recipe = TerrainEditRecipe {
                    version: TERRAIN_EDIT_VERSION,
                    source: TerrainSource::ProjectBake {
                        path: reference.path,
                        sha256: terrain_bake_sha256(&bytes),
                    },
                    operations: Vec::new(),
                };
                recipe.validate(layout).map_err(invalid)?;
                return Ok(Some((layout, recipe)));
            }
            other => other?,
        };
        let (layout, recipe) = serde_json::from_slice(&bytes).map_err(invalid)?;
        if arcana_project::terrain_path(layout, &recipe)? != reference.path {
            return Err(invalid("terrain recipe does not match its baked reference"));
        }
        Ok(Some((layout, recipe)))
    }

    pub fn preview_terrain(
        &self,
        layout: TerrainLayout,
        recipe: &TerrainEditRecipe,
    ) -> Result<TerrainBake, StudioError> {
        Self::preview_terrain_for(self.project_root(), layout, recipe)
    }

    pub fn preview_terrain_for(
        project_root: Option<&Path>,
        layout: TerrainLayout,
        recipe: &TerrainEditRecipe,
    ) -> Result<TerrainBake, StudioError> {
        Self::preview_terrain_with(project_root, layout, recipe, |id| {
            Self::inventory_bytes_for(project_root, id)
        })
    }

    fn preview_terrain_with(
        project_root: Option<&Path>,
        layout: TerrainLayout,
        recipe: &TerrainEditRecipe,
        inventory_bytes: impl FnOnce(&str) -> Result<Vec<u8>, StudioError>,
    ) -> Result<TerrainBake, StudioError> {
        // Reject invalid layout, parameters and paths before doing any IO.
        recipe.validate(layout).map_err(invalid)?;
        let (input, project_bake) = match &recipe.source {
            TerrainSource::Generated { .. } => (None, None),
            TerrainSource::Heightmap { asset, .. } | TerrainSource::Baked { asset } => {
                (Some((asset, inventory_bytes(&asset.0)?)), None)
            }
            TerrainSource::ProjectBake { path, .. } => {
                let root = project_root.ok_or(StudioError::NoProject)?;
                (
                    None,
                    Some(read_limited(&project_file(root, path)?, MAX_TERRAIN_BYTES)?),
                )
            }
        };
        TerrainBake::bake_with(
            layout,
            recipe,
            |asset| {
                input
                    .as_ref()
                    .filter(|(id, _)| *id == asset)
                    .map(|(_, bytes)| bytes.as_slice())
            },
            |_| project_bake.as_deref(),
        )
        .map_err(invalid)
    }

    pub fn bake_terrain(
        &mut self,
        layout: TerrainLayout,
        recipe: &TerrainEditRecipe,
        origin: [f32; 3],
    ) -> Result<ApplyReport, StudioError> {
        self.apply(
            ChangeProposal::new(
                "Bake terrain",
                self.revision(),
                vec![Change::SetTerrain {
                    layout,
                    recipe: recipe.clone(),
                    origin,
                }],
            ),
            EditSource::Manual,
        )
    }

    pub(super) fn prepare_authored_changes(
        &self,
        proposal: &ChangeProposal,
        install: bool,
    ) -> Result<Vec<PreparedTerrain>, StudioError> {
        let mut prepared = Vec::new();
        for change in &proposal.changes {
            if let Change::SetTerrain { layout, recipe, .. } = change {
                let terrain = self.prepare_terrain(*layout, recipe)?;
                if install {
                    let root = &self.project.as_ref().ok_or(StudioError::NoProject)?.root;
                    let field_path = project_file(root, &terrain.path)?;
                    let sidecar = project_file(root, &recipe_path(&terrain.path))?;
                    write_immutable(&field_path, &terrain.bytes, MAX_TERRAIN_BYTES)?;
                    write_immutable(&sidecar, &terrain.recipe_bytes, MAX_RECIPE_BYTES)?;
                } else {
                    prepared.push(terrain);
                }
            }
        }
        Ok(prepared)
    }

    fn prepare_terrain(
        &self,
        layout: TerrainLayout,
        recipe: &TerrainEditRecipe,
    ) -> Result<PreparedTerrain, StudioError> {
        let path = arcana_project::terrain_path(layout, recipe)?;
        let recipe_bytes = serde_json::to_vec(&(layout, recipe)).map_err(invalid)?;
        if recipe_bytes.len() as u64 > MAX_RECIPE_BYTES {
            return Err(invalid("terrain recipe exceeds size limit"));
        }
        let bytes = self
            .preview_terrain(layout, recipe)?
            .to_visual_bytes()
            .map_err(invalid)?;
        Ok(PreparedTerrain {
            path,
            bytes,
            recipe_bytes,
        })
    }
}

fn recipe_path(baked: &str) -> String {
    format!("{baked}.recipe.json")
}

pub(super) fn read_limited(path: &std::path::Path, limit: u64) -> Result<Vec<u8>, StudioError> {
    use std::io::Read;
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(invalid("expected a regular file within the size limit"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("file exceeds size limit"));
    }
    Ok(bytes)
}

pub(super) fn write_immutable(
    path: &std::path::Path,
    bytes: &[u8],
    limit: u64,
) -> Result<(), StudioError> {
    write_immutable_new(path, bytes, limit).map(|_| ())
}

pub(super) fn write_immutable_new(
    path: &std::path::Path,
    bytes: &[u8],
    limit: u64,
) -> Result<bool, StudioError> {
    if bytes.len() as u64 > limit {
        return Err(invalid("file exceeds size limit"));
    }
    match read_limited(path, limit) {
        Ok(current) if current == bytes => return Ok(false),
        Ok(_) => {
            return Err(invalid(
                "immutable terrain output disagrees with its expected bytes",
            ))
        }
        Err(StudioError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::create_dir_all(
        path.parent()
            .ok_or_else(|| invalid("missing terrain directory"))?,
    )?;
    let staged = StagedFile::from_bytes(path, false, bytes)?;
    match fs::hard_link(staged.0.as_ref().expect("staged file exists"), path) {
        Ok(()) => Ok(true),
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists && read_limited(path, limit)? == bytes =>
        {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

fn invalid(error: impl std::fmt::Display) -> StudioError {
    StudioError::Validation(error.to_string())
}
