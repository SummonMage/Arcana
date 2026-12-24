use std::{collections::BTreeMap, path::Path, sync::Arc};

use arcana_content::{
    AssetRights, CatalogEntry, ContentCatalog, ContentFormat, ContentSource, PlacementRecipe,
    PrefabRecipe, ValidatedAsset,
};
use arcana_mage_bridge::{Change, ChangeProposal};
use arcana_project::{project_file, AssetId, Component, ContentModel, Entity, EntityId};
use arcana_storage::{AssetRecord, Digest, RightsScope};

use super::terrain::{read_limited, write_immutable};
use super::{json, sculta, SeedMesh, StudioError, StudioSession};

const CATALOG_KEY: &str = "arcana_content";
const MAX_OBJECT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct GeneratedModels(
    BTreeMap<String, (ValidatedAsset, String)>,
    BTreeMap<String, Arc<SeedMesh>>,
);

impl std::ops::Deref for GeneratedModels {
    type Target = BTreeMap<String, (ValidatedAsset, String)>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl GeneratedModels {
    /// Bake in isolation. Project conflicts are checked when the proposal is staged.
    pub fn bake_candidate(id: String, source: String) -> Result<Self, StudioError> {
        validate_id(&id)?;
        let asset = sculta::bake(&source)?;
        Ok(Self(
            BTreeMap::from([(id, (asset, source))]),
            BTreeMap::new(),
        ))
    }

    /// The host, not the Lua source, supplies the exact seed for this draft.
    pub fn bake_seeded_candidate(
        id: String,
        source: String,
        seed: Arc<SeedMesh>,
    ) -> Result<Self, StudioError> {
        validate_id(&id)?;
        let asset = sculta::bake_with_seed(&source, Some(&seed))?;
        Ok(Self(
            BTreeMap::from([(id.clone(), (asset, source))]),
            BTreeMap::from([(id, seed)]),
        ))
    }

    pub fn append(&mut self, mut other: Self) {
        self.1.retain(|id, _| !other.0.contains_key(id));
        self.0.append(&mut other.0);
        self.1.append(&mut other.1);
    }

    pub fn remove(&mut self, id: &str) {
        self.0.remove(id);
        self.1.remove(id);
    }

    pub fn retain_ids(&mut self, ids: &std::collections::BTreeSet<String>) {
        self.0.retain(|id, _| ids.contains(id));
        self.1.retain(|id, _| ids.contains(id));
    }
}

fn sculta_metadata(source: &str) -> ContentSource {
    ContentSource::Sculta {
        source_sha256: arcana_storage::Digest::of(source.as_bytes()).0,
    }
}

fn sculta_path(root: &Path, id: &str) -> Result<std::path::PathBuf, StudioError> {
    Ok(project_file(root, &format!("assets/content/{id}.sculta"))?)
}

impl StudioSession {
    /// Bake a bounded batch for preview without writing anything to the project.
    pub(super) fn preview_generated_models(
        &self,
        proposal: &ChangeProposal,
    ) -> Result<GeneratedModels, StudioError> {
        let mut models = GeneratedModels::default();
        for change in &proposal.changes {
            let Change::GenerateModel { asset_id, source } = change else {
                continue;
            };
            if models.len() == 4 || models.contains_key(asset_id) {
                return Err(invalid(
                    "generate at most four distinct models in one proposal",
                ));
            }
            models.append(GeneratedModels::bake_candidate(
                asset_id.clone(),
                source.clone(),
            )?);
        }
        Ok(models)
    }

    pub(super) fn validate_generated_model_ids(
        &self,
        models: &GeneratedModels,
    ) -> Result<(), StudioError> {
        if !models.is_empty() && self.project.is_some() {
            let records = self.asset_records()?;
            for (asset_id, (asset, source)) in models.iter() {
                let Some(record) = records.iter().find(|r| r.id == *asset_id) else {
                    continue;
                };
                let (expected, _) = content_record(
                    asset_id,
                    asset,
                    AssetRights::ProjectOwned,
                    sculta_metadata(source),
                )?;
                if *record != expected {
                    return Err(invalid(format!(
                        "asset ID {asset_id} already exists; use a new ID"
                    )));
                }
            }
        }
        Ok(())
    }

    pub(super) fn validate_reviewed_models(
        proposal: &ChangeProposal,
        models: &GeneratedModels,
    ) -> Result<(), StudioError> {
        let mut ids = std::collections::BTreeSet::new();
        for change in &proposal.changes {
            if let Change::GenerateModel { asset_id, source } = change {
                if !ids.insert(asset_id)
                    || !models
                        .get(asset_id)
                        .is_some_and(|(_, script)| script == source)
                {
                    return Err(invalid("reviewed model does not match proposal"));
                }
            }
        }
        if ids.len() != models.len() || ids.len() > 4 {
            return Err(invalid("unexpected reviewed model"));
        }
        Ok(())
    }

    pub(super) fn validate_model_references(
        &self,
        models: &GeneratedModels,
        candidate: &arcana_project::Scene,
    ) -> Result<(), StudioError> {
        let mut catalog = None;
        for component in candidate
            .entities
            .iter()
            .flat_map(|entity| &entity.components)
        {
            if component.kind != ContentModel::KIND {
                continue;
            }
            let model: ContentModel =
                serde_json::from_value(component.data.clone()).map_err(invalid)?;
            let id = model.asset_id;
            if models.contains_key(&id) {
                continue;
            }
            if catalog.is_none() {
                catalog = Some(self.content_catalog()?);
            }
            if !catalog
                .as_ref()
                .and_then(|c| c.entries.get(&id))
                .is_some_and(|entry| entry.format == ContentFormat::Glb)
            {
                return Err(invalid(format!(
                    "model asset {} is not in this project",
                    id
                )));
            }
        }
        Ok(())
    }

    pub(super) fn install_generated_models(
        &mut self,
        models: GeneratedModels,
    ) -> Result<(), StudioError> {
        if !models.is_empty() {
            let root = &self.project.as_ref().ok_or(StudioError::NoProject)?.root;
            let mut files = Vec::new();
            let records = super::read_asset_inventory(root)?;
            for (id, (asset, source)) in models.0 {
                let metadata = sculta_metadata(&source);
                files.push((
                    sculta_path(root, &id)?,
                    source.into_bytes(),
                    sculta::MAX_SOURCE_BYTES,
                ));
                if let Some(seed) = models.1.get(&id) {
                    // Retain normalized, editable geometry only when the user
                    // accepts this exact candidate.
                    files.push((
                        project_file(root, &format!("assets/content/{id}.seed.obj"))?,
                        seed.obj()?,
                        MAX_OBJECT_BYTES,
                    ));
                }
                let (expected, _) =
                    content_record(&id, &asset, AssetRights::ProjectOwned, metadata.clone())?;
                if records.iter().any(|r| r.id == id && *r != expected) {
                    return Err(invalid(format!(
                        "asset ID {id} already exists; use a new ID"
                    )));
                }
                files.extend(
                    content_files(root, &id, &asset, AssetRights::ProjectOwned, metadata)?.1,
                );
            }
            let mut staged = Vec::new();
            for (path, bytes, limit) in files {
                if super::terrain::write_immutable_new(&path, &bytes, limit)? {
                    staged.push(super::StagedFile(Some(path)));
                }
            }
            let assets = super::read_asset_inventory(root)?;
            for file in &mut staged {
                file.0 = None;
            }
            self.project.as_mut().ok_or(StudioError::NoProject)?.assets = assets;
        }
        Ok(())
    }

    pub fn content_catalog(&self) -> Result<ContentCatalog, StudioError> {
        let mut catalog = ContentCatalog::default();
        if self.project.is_none() {
            return Ok(catalog);
        }
        for record in self.asset_records()? {
            if let Some(value) = record.import.get(CATALOG_KEY) {
                let entry: CatalogEntry = serde_json::from_value(value.clone()).map_err(invalid)?;
                if entry.asset_id.0 != record.id
                    || entry.sha256 != record.digest.0
                    || entry.rights.redistributable() != record.source_scope.ships_bytes()
                {
                    return Err(invalid("content metadata disagrees with the asset record"));
                }
                catalog.insert(entry).map_err(invalid)?;
            }
        }
        catalog.validate().map_err(invalid)?;
        Ok(catalog)
    }

    pub fn import_local_content(
        &mut self,
        source: &Path,
        id: &str,
        rights: AssetRights,
    ) -> Result<CatalogEntry, StudioError> {
        let format = ContentFormat::from_path(source)
            .ok_or_else(|| invalid("choose a local GLB, PNG or WAV file"))?;
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("asset filename must be UTF-8"))?;
        let asset = arcana_content::import_local(format, source).map_err(invalid)?;
        self.install_content(
            id,
            asset,
            rights,
            ContentSource::Local {
                file_name: name.into(),
            },
        )
    }

    pub fn content_model_source_for(
        project_root: Option<&Path>,
        id: &str,
    ) -> Result<Option<String>, StudioError> {
        validate_id(id)?;
        let Some(root) = project_root else {
            return Ok(None);
        };
        let Some(record) = super::read_asset_inventory(root)?
            .into_iter()
            .find(|r| r.id == id)
        else {
            return Ok(None);
        };
        let Some(value) = record.import.get(CATALOG_KEY) else {
            return Ok(None);
        };
        let entry: CatalogEntry = serde_json::from_value(value.clone()).map_err(invalid)?;
        if !matches!(entry.source, ContentSource::Sculta { .. }) {
            return Ok(None);
        }
        let bytes = read_limited(&sculta_path(root, id)?, sculta::MAX_SOURCE_BYTES)?;
        let source = String::from_utf8(bytes).map_err(invalid)?;
        if sculta_metadata(&source) != entry.source {
            return Err(invalid("Sculta source does not match its asset record"));
        }
        Ok(Some(source))
    }

    pub fn content_preview(&self, asset_id: &str) -> Result<Option<Vec<u8>>, StudioError> {
        let entry = self.find_content(asset_id)?;
        let asset = ValidatedAsset::from_bytes(entry.format, self.inventory_bytes(asset_id)?)
            .map_err(invalid)?;
        arcana_content::thumbnail(&asset).map_err(invalid)
    }

    pub fn content_model_bytes(&self, asset_id: &str) -> Result<Vec<u8>, StudioError> {
        let entry = self.find_content(asset_id)?;
        if entry.format != ContentFormat::Glb {
            return Err(invalid("only GLB assets can be placed as models"));
        }
        let bytes = self.inventory_bytes(asset_id)?;
        arcana_content::validate(ContentFormat::Glb, &bytes).map_err(invalid)?;
        Ok(bytes)
    }

    pub fn propose_local_placement(
        &self,
        asset_id: &str,
        entity_id: &str,
        position: [f32; 3],
    ) -> Result<ChangeProposal, StudioError> {
        self.content_model_bytes(asset_id)?;
        if !position.iter().all(|v| v.is_finite()) {
            return Err(invalid("placement requires a finite position"));
        }
        validate_id(entity_id)?;
        Ok(ChangeProposal::new(
            format!("Place {asset_id}"),
            self.revision(),
            vec![Change::AddEntity {
                entity: Entity {
                    id: EntityId(entity_id.into()),
                    prefab: None,
                    components: vec![
                        Component {
                            kind: "Transform".into(),
                            data: json!({ "translation": position }),
                        },
                        Component {
                            kind: ContentModel::KIND.into(),
                            data: json!({ "asset_id": asset_id }),
                        },
                    ],
                },
            }],
        ))
    }

    pub fn propose_prefab_placement(
        &self,
        prefab: &PrefabRecipe,
        placement: &PlacementRecipe,
        instance_id: &str,
    ) -> Result<ChangeProposal, StudioError> {
        validate_id(instance_id)?;
        let parts = arcana_content::place_prefab(prefab, placement, &self.content_catalog()?)
            .map_err(invalid)?;
        let mut changes = Vec::with_capacity(parts.len());
        let mut validated = std::collections::HashSet::new();
        for (index, part) in parts.into_iter().enumerate() {
            if validated.insert(part.asset_id.0.clone()) {
                self.content_model_bytes(&part.asset_id.0)?;
            }
            let id = format!("{instance_id}-{index}");
            validate_id(&id)?;
            let half_yaw = part.yaw_degrees.to_radians() * 0.5;
            changes.push(Change::AddEntity {
                entity: Entity {
                    id: EntityId(id),
                    prefab: None,
                    components: vec![
                        Component {
                            kind: "Transform".into(),
                            data: json!({
                                "translation": part.translation,
                                "rotation": [0.0, half_yaw.sin(), 0.0, half_yaw.cos()],
                            }),
                        },
                        Component {
                            kind: ContentModel::KIND.into(),
                            data: json!({
                                "asset_id": part.asset_id.0,
                            }),
                        },
                    ],
                },
            });
        }
        Ok(ChangeProposal::new(
            format!("Place {}", prefab.id),
            self.revision(),
            changes,
        ))
    }

    pub(super) fn inventory_bytes(&self, id: &str) -> Result<Vec<u8>, StudioError> {
        Self::inventory_bytes_for(self.project_root(), id)
    }

    pub(super) fn inventory_bytes_for(
        root: Option<&Path>,
        id: &str,
    ) -> Result<Vec<u8>, StudioError> {
        let root = root.ok_or(StudioError::NoProject)?;
        let record = super::read_asset_inventory(root)?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| invalid(format!("unknown asset {id:?}")))?;
        if !Digest::is_valid_hex(&record.digest.0) {
            return Err(invalid("invalid object address"));
        }
        let path = project_file(root, &format!("objects/sha256/{}", record.digest.0))?;
        let bytes = read_limited(&path, MAX_OBJECT_BYTES)?;
        if Digest::of(&bytes) != record.digest || bytes.len() as u64 != record.byte_count {
            return Err(invalid("object does not match the tracked digest and size"));
        }
        Ok(bytes)
    }

    fn find_content(&self, id: &str) -> Result<CatalogEntry, StudioError> {
        self.content_catalog()?
            .entries
            .remove(id)
            .ok_or_else(|| invalid(format!("unknown content asset {id:?}")))
    }

    fn install_content(
        &mut self,
        id: &str,
        asset: ValidatedAsset,
        rights: AssetRights,
        source: ContentSource,
    ) -> Result<CatalogEntry, StudioError> {
        validate_id(id)?;
        if self.asset_records()?.iter().any(|record| record.id == id) {
            return Err(invalid(
                "asset ID already exists; import immutable inputs under a new ID",
            ));
        }
        let root = &self.project.as_ref().ok_or(StudioError::NoProject)?.root;
        let (entry, files) = content_files(root, id, &asset, rights, source)?;
        for (path, bytes, limit) in files {
            write_immutable(&path, &bytes, limit)?;
        }
        self.project.as_mut().ok_or(StudioError::NoProject)?.assets =
            super::read_asset_inventory(root)?;
        Ok(entry)
    }

    fn asset_records(&self) -> Result<Vec<AssetRecord>, StudioError> {
        super::read_asset_inventory(&self.project.as_ref().ok_or(StudioError::NoProject)?.root)
    }
}

type ContentFile = (std::path::PathBuf, Vec<u8>, u64);

fn content_files(
    root: &Path,
    id: &str,
    asset: &ValidatedAsset,
    rights: AssetRights,
    source: ContentSource,
) -> Result<(CatalogEntry, [ContentFile; 2]), StudioError> {
    let (record, entry) = content_record(id, asset, rights, source)?;
    let object = project_file(root, &format!("objects/sha256/{}", record.digest.0))?;
    let record_path = project_file(root, &record.record_path)?;
    let mut record_bytes = serde_json::to_vec_pretty(&record).map_err(invalid)?;
    record_bytes.push(b'\n');
    Ok((
        entry,
        [
            (object, asset.bytes.clone(), MAX_OBJECT_BYTES),
            (record_path, record_bytes, 1024 * 1024),
        ],
    ))
}

fn content_record(
    id: &str,
    asset: &ValidatedAsset,
    rights: AssetRights,
    source: ContentSource,
) -> Result<(AssetRecord, CatalogEntry), StudioError> {
    let entry = CatalogEntry {
        asset_id: AssetId(id.into()),
        label: id.into(),
        relative_path: format!("assets/content/{id}.{}", asset.format.extension()),
        format: asset.format,
        sha256: asset.sha256.clone(),
        info: asset.info.clone(),
        rights,
        source,
        dependencies: Vec::new(),
    };
    entry.validate().map_err(invalid)?;
    let digest = Digest::of(&asset.bytes);
    let record_path = format!("assets/{id}.asset.json");
    let record = AssetRecord {
        id: id.into(),
        record_path: record_path.clone(),
        content_type: match entry.format {
            ContentFormat::Glb => "model/gltf-binary",
            ContentFormat::Png => "image/png",
            ContentFormat::Wav => "audio/wav",
        }
        .into(),
        source_scope: if entry.rights.redistributable() {
            RightsScope::ShipOnly
        } else {
            RightsScope::SourceOnly
        },
        rights: serde_json::to_string(&entry.rights).map_err(invalid)?,
        digest: digest.clone(),
        byte_count: asset.bytes.len() as u64,
        import: [(
            CATALOG_KEY.into(),
            serde_json::to_value(&entry).map_err(invalid)?,
        )]
        .into_iter()
        .collect(),
        dependencies: Vec::new(),
    };
    Ok((record, entry))
}

fn validate_id(id: &str) -> Result<(), StudioError> {
    if id.is_empty()
        || id.len() > 120
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(invalid(
            "IDs use 1–120 ASCII letters, digits, hyphens or underscores",
        ));
    }
    Ok(())
}

fn invalid(error: impl std::fmt::Display) -> StudioError {
    StudioError::Assets(error.to_string())
}
