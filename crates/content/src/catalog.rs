use std::collections::{BTreeMap, HashSet};

use arcana_project::AssetId;
use serde::{Deserialize, Serialize};

use crate::{invalid, AssetInfo, ContentError, ContentFormat, GeometryRecipe, CONTENT_VERSION};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AssetRights {
    #[default]
    Unverified,
    ProjectOwned,
    Licensed {
        license: String,
        attribution: String,
        redistribution: bool,
    },
}

impl AssetRights {
    pub fn redistributable(&self) -> bool {
        matches!(
            self,
            Self::ProjectOwned
                | Self::Licensed {
                    redistribution: true,
                    ..
                }
        )
    }

    pub fn validate(&self) -> Result<(), ContentError> {
        if let Self::Licensed {
            license,
            attribution,
            ..
        } = self
        {
            text("license", license, 256)?;
            text("attribution", attribution, 2048)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ContentSource {
    Local { file_name: String },
    Procedural { recipe: GeometryRecipe },
    Sculta { source_sha256: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
    pub asset_id: AssetId,
    pub label: String,
    pub relative_path: String,
    pub format: ContentFormat,
    pub sha256: String,
    pub info: AssetInfo,
    pub rights: AssetRights,
    pub source: ContentSource,
    #[serde(default)]
    pub dependencies: Vec<AssetId>,
}

impl CatalogEntry {
    pub fn validate(&self) -> Result<(), ContentError> {
        text("asset id", &self.asset_id.0, 256)?;
        text("asset label", &self.label, 256)?;
        if self.relative_path.len() > 1024
            || !self.relative_path.starts_with("assets/")
            || self
                .relative_path
                .split('/')
                .any(|part| !safe_path_part(part))
            || ContentFormat::from_path(self.relative_path.as_ref()) != Some(self.format)
        {
            return Err(invalid(
                "catalog path",
                "expected a safe relative path under assets/",
            ));
        }
        if self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || self.info.format() != self.format
        {
            return Err(invalid(
                "catalog metadata",
                "invalid digest or mismatched format",
            ));
        }
        self.rights.validate()?;
        match &self.source {
            ContentSource::Local { file_name } => {
                if !safe_path_part(file_name) {
                    return Err(invalid("source file name", "expected only a file name"));
                }
            }
            ContentSource::Procedural { recipe } => {
                recipe.validate()?;
                if self.format != ContentFormat::Glb {
                    return Err(invalid("catalog source", "geometry recipe requires GLB"));
                }
            }
            ContentSource::Sculta { source_sha256 } => {
                if self.format != ContentFormat::Glb
                    || source_sha256.len() != 64
                    || !source_sha256
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return Err(invalid(
                        "catalog source",
                        "invalid Sculta source digest or format",
                    ));
                }
            }
        }
        let mut seen = HashSet::new();
        if self.dependencies.len() > 128
            || self.dependencies.iter().any(|id| {
                id == &self.asset_id || text("asset id", &id.0, 256).is_err() || !seen.insert(id)
            })
        {
            return Err(invalid(
                "catalog dependencies",
                "invalid, duplicate or self reference",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentCatalog {
    pub version: u32,
    pub entries: BTreeMap<String, CatalogEntry>,
}

impl Default for ContentCatalog {
    fn default() -> Self {
        Self {
            version: CONTENT_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

impl ContentCatalog {
    pub fn get(&self, id: &AssetId) -> Option<&CatalogEntry> {
        self.entries.get(&id.0)
    }

    /// Installs metadata for a new or existing asset ID. References may
    /// resolve to project assets stored elsewhere; they are not file paths.
    pub fn insert(&mut self, entry: CatalogEntry) -> Result<Option<CatalogEntry>, ContentError> {
        self.check_version()?;
        entry.validate()?;
        if !self.entries.contains_key(&entry.asset_id.0) && self.entries.len() >= 10_000 {
            return Err(ContentError::Limit("more than 10000 catalog entries"));
        }
        Ok(self.entries.insert(entry.asset_id.0.clone(), entry))
    }

    pub fn validate(&self) -> Result<(), ContentError> {
        self.check_version()?;
        if self.entries.len() > 10_000 {
            return Err(ContentError::Limit("more than 10000 catalog entries"));
        }
        for (id, entry) in &self.entries {
            if id != &entry.asset_id.0 {
                return Err(invalid("catalog", "entry key and asset id differ"));
            }
            entry.validate()?;
        }
        Ok(())
    }

    fn check_version(&self) -> Result<(), ContentError> {
        if self.version != CONTENT_VERSION {
            return Err(invalid("catalog version", self.version.to_string()));
        }
        Ok(())
    }

    pub fn search(&self, query: &CatalogQuery) -> Vec<&CatalogEntry> {
        let needle = query.text.trim().to_lowercase();
        self.entries
            .values()
            .filter(|entry| query.format.is_none_or(|format| entry.format == format))
            .filter(|entry| !query.redistributable_only || entry.rights.redistributable())
            .filter(|entry| {
                needle.is_empty()
                    || entry.label.to_lowercase().contains(&needle)
                    || entry.asset_id.0.to_lowercase().contains(&needle)
                    || entry.relative_path.to_lowercase().contains(&needle)
            })
            .take(query.limit.min(1024))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CatalogQuery {
    pub text: String,
    pub format: Option<ContentFormat>,
    pub redistributable_only: bool,
    pub limit: usize,
}

impl Default for CatalogQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            format: None,
            redistributable_only: false,
            limit: 50,
        }
    }
}

pub(crate) fn text(field: &'static str, s: &str, max: usize) -> Result<(), ContentError> {
    if s.trim().is_empty() || s.len() > max || s.chars().any(char::is_control) {
        return Err(invalid(
            field,
            "empty, too long or contains a control character",
        ));
    }
    Ok(())
}

fn safe_path_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.trim() == s
        && !s.ends_with('.')
        && s.chars().all(|c| {
            !c.is_control() && !matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        })
}
