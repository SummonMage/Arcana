use arcana_project::AssetId;
use serde::{Deserialize, Serialize};

use crate::{catalog::text, invalid, ContentCatalog, ContentError, ContentFormat, CONTENT_VERSION};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefabRecipe {
    pub version: u32,
    pub id: String,
    pub parts: Vec<PrefabPart>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefabPart {
    pub asset_id: AssetId,
    pub offset: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacementRecipe {
    pub origin: [f32; 3],
    pub yaw_degrees: f32,
    pub snap: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedPart {
    pub asset_id: AssetId,
    pub translation: [f32; 3],
    pub yaw_degrees: f32,
}

/// Resolves all references before returning any results. Units are meters;
/// right-handed +Y rotation is applied to offsets after snapping the anchor
/// on the XZ plane. Relative offsets are not individually snapped.
pub fn place_prefab(
    prefab: &PrefabRecipe,
    placement: &PlacementRecipe,
    catalog: &ContentCatalog,
) -> Result<Vec<PlacedPart>, ContentError> {
    text("prefab id", &prefab.id, 128)?;
    if prefab.version != CONTENT_VERSION || prefab.parts.is_empty() || prefab.parts.len() > 128 {
        return Err(invalid("prefab", "expected version 1 and 1-128 parts"));
    }
    if catalog.version != CONTENT_VERSION
        || !valid_position(placement.origin)
        || !placement.yaw_degrees.is_finite()
    {
        return Err(invalid(
            "placement",
            "invalid catalog version, origin or yaw",
        ));
    }
    let mut origin = placement.origin;
    if let Some(step) = placement.snap {
        if !(0.001..=1_000_000.0).contains(&step) {
            return Err(invalid(
                "placement",
                "grid step must be 0.001-1000000 meters",
            ));
        }
        origin[0] = (origin[0] / step).round() * step;
        origin[2] = (origin[2] / step).round() * step;
    }
    let yaw_degrees = placement.yaw_degrees.rem_euclid(360.0);
    let (sin, cos) = match yaw_degrees {
        0.0 | 360.0 => (0.0, 1.0),
        90.0 => (1.0, 0.0),
        180.0 => (0.0, -1.0),
        270.0 => (-1.0, 0.0),
        angle => angle.to_radians().sin_cos(),
    };
    prefab
        .parts
        .iter()
        .map(|part| {
            let entry = catalog.get(&part.asset_id).ok_or_else(|| {
                invalid("prefab asset", format!("missing asset {}", part.asset_id.0))
            })?;
            if entry.asset_id != part.asset_id
                || entry.format != ContentFormat::Glb
                || !valid_position(part.offset)
            {
                return Err(invalid(
                    "prefab part",
                    "expected a GLB asset and a valid offset",
                ));
            }
            let [x, y, z] = part.offset;
            let translation = [
                (cos * x + sin * z) + origin[0],
                y + origin[1],
                (-sin * x + cos * z) + origin[2],
            ];
            if !valid_position(translation) {
                return Err(invalid(
                    "prefab part",
                    "translated position exceeds world bounds",
                ));
            }
            Ok(PlacedPart {
                asset_id: part.asset_id.clone(),
                translation,
                yaw_degrees,
            })
        })
        .collect()
}

fn valid_position(position: [f32; 3]) -> bool {
    position
        .into_iter()
        .all(|axis| (-1_000_000.0..=1_000_000.0).contains(&axis))
}
