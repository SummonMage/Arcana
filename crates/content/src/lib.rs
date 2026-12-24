//! Offline, bounded asset validation and data-only authoring. This crate never
//! writes project files, performs network calls or resolves external GLB URIs.

mod catalog;
mod formats;
mod geometry;
mod material;
mod placement;
mod preview;

pub use catalog::{AssetRights, CatalogEntry, CatalogQuery, ContentCatalog, ContentSource};
pub use geometry::{
    generate, GeometryPart, GeometryPrimitive, GeometryRecipe, GeometryShape, PbrMaterial,
};
pub use material::{generate_pbr_textures, PbrTextureRecipe, PbrTextureSet};
pub use placement::{place_prefab, PlacedPart, PlacementRecipe, PrefabPart, PrefabRecipe};
pub use preview::thumbnail;

use std::fs::OpenOptions;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const CONTENT_VERSION: u32 = 1;
pub const MAX_ASSET_BYTES: usize = 32 * 1024 * 1024;
/// The largest GLB that Studio's inventory and Player's model loader accept.
pub const MAX_GLB_BYTES: usize = 64 * 1024 * 1024;
/// Maximum vertex count for stored or instantiated GLB geometry.
pub const MAX_GLB_VERTICES: usize = 2_000_000;
/// Maximum triangle count for stored or instantiated GLB geometry.
pub const MAX_GLB_TRIANGLES: usize = 4_000_000;
pub const MAX_IMAGE_EDGE: u32 = 4096;
pub const MAX_MESH_TRIANGLES: usize = 250_000;

#[derive(Debug, thiserror::Error)]
pub enum ContentError {
    #[error("invalid {0}: {1}")]
    Invalid(&'static str, String),
    #[error("content limit exceeded: {0}")]
    Limit(&'static str),
    #[error("content I/O: {0}")]
    Io(#[from] std::io::Error),
}

pub(crate) fn invalid(kind: &'static str, reason: impl Into<String>) -> ContentError {
    ContentError::Invalid(kind, reason.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentFormat {
    Glb,
    Png,
    Wav,
}

impl ContentFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Glb => "glb",
            Self::Png => "png",
            Self::Wav => "wav",
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "glb" => Some(Self::Glb),
            "png" => Some(Self::Png),
            "wav" => Some(Self::Wav),
            _ => None,
        }
    }

    fn max_bytes(self) -> usize {
        match self {
            Self::Glb => MAX_GLB_BYTES,
            Self::Png | Self::Wav => MAX_ASSET_BYTES,
        }
    }

    fn check_size(self, len: u64) -> Result<(), ContentError> {
        if len > self.max_bytes() as u64 {
            return Err(ContentError::Limit(match self {
                Self::Glb => "GLB is larger than 64 MiB",
                Self::Png | Self::Wav => "asset is larger than 32 MiB",
            }));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssetInfo {
    Glb {
        meshes: usize,
        vertices: usize,
        triangles: usize,
        textures: usize,
    },
    Png {
        width: u32,
        height: u32,
        channels: u8,
        bit_depth: u8,
    },
    Wav {
        channels: u16,
        sample_rate: u32,
        bits_per_sample: u16,
        frames: u32,
    },
}

impl AssetInfo {
    pub fn format(&self) -> ContentFormat {
        match self {
            Self::Glb { .. } => ContentFormat::Glb,
            Self::Png { .. } => ContentFormat::Png,
            Self::Wav { .. } => ContentFormat::Wav,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedAsset {
    pub format: ContentFormat,
    pub info: AssetInfo,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

impl ValidatedAsset {
    pub fn from_bytes(format: ContentFormat, bytes: Vec<u8>) -> Result<Self, ContentError> {
        let info = validate(format, &bytes)?;
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        Ok(Self {
            format,
            info,
            bytes,
            sha256,
        })
    }
}

pub fn validate(format: ContentFormat, bytes: &[u8]) -> Result<AssetInfo, ContentError> {
    format.check_size(bytes.len() as u64)?;
    match format {
        ContentFormat::Glb => formats::glb(bytes).map(|(_, info)| info),
        ContentFormat::Png => formats::png(bytes).map(|(info, _)| info),
        ContentFormat::Wav => formats::wav(bytes).map(|wav| wav.info()),
    }
}

/// Reads a user-selected regular file without following a final symlink.
/// Project-relative inlet/path policy belongs to the caller.
pub fn import_local(format: ContentFormat, path: &Path) -> Result<ValidatedAsset, ContentError> {
    if ContentFormat::from_path(path) != Some(format) {
        return Err(invalid(
            "asset path",
            "extension does not match requested format",
        ));
    }
    if !path.symlink_metadata()?.is_file() {
        return Err(invalid(
            "asset path",
            "expected a regular file, not a symlink",
        ));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Do not follow a symlink or wait on a FIFO swapped in after our check.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid("asset path", "expected a regular file"));
    }
    format.check_size(metadata.len())?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(format.max_bytes() as u64 + 1)
        .read_to_end(&mut bytes)?;
    ValidatedAsset::from_bytes(format, bytes)
}
