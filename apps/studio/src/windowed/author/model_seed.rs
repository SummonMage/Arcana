use super::{concept, model_review::Seed};
use arcana_studio::session::SeedMesh;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    pub id: String,
    pub reference: Option<usize>,
    pub svg: Option<String>,
}

pub(super) fn from_input(
    references: &[PathBuf],
    reference: Option<usize>,
    svg: Option<&str>,
    generate: impl FnOnce(&Path) -> Result<Seed, String>,
) -> Result<Seed, String> {
    match (reference, svg) {
        (Some(index), None) => {
            let path = index
                .checked_sub(1)
                .and_then(|index| references.get(index))
                .ok_or_else(|| {
                    "Reference must be a 1-based index of a user-attached image.".to_owned()
                })?;
            generate(path)
        }
        (None, Some(svg)) if references.is_empty() => {
            let tmp = tempfile::Builder::new()
                .prefix("arcana-concept-")
                .suffix(".png")
                .tempfile()
                .map_err(|e| format!("Could not prepare local concept: {e}"))?;
            concept::save(svg, tmp.path())?;
            generate(tmp.path())
        }
        (None, Some(_)) => {
            Err("Use a 1-based index of a user-attached image instead of a concept SVG.".into())
        }
        _ => Err(
            "Provide exactly one reference index or (for a text-only brief) one concept SVG."
                .into(),
        ),
    }
}

pub(super) fn hunyuan(
    image: &Path,
    mut progress: impl FnMut(&str) -> anyhow::Result<()>,
) -> Result<Seed, String> {
    let dir = crate::hunyuan_model::directory();
    if !crate::hunyuan_model::is_installed(&dir) {
        return Ok(Seed::Fallback(
            "Hunyuan 3D is not installed; using direct Sculta instead.".into(),
        ));
    }
    progress("Generating a local Hunyuan seed…").map_err(|e| e.to_string())?;
    let result = crate::hunyuan_pipeline::generate(&dir, image, &mut progress);
    // Cancellation is not a decision to generate the model with Sculta instead.
    progress(if result.is_ok() {
        "Hunyuan mesh extracted."
    } else {
        "Hunyuan did not produce a mesh."
    })
    .map_err(|e| e.to_string())?;
    match result {
        Ok(mesh) => match SeedMesh::new(mesh.positions, mesh.indices) {
            Ok(mesh) => Ok(Seed::Generated(Arc::new(mesh))),
            Err(error) => Ok(Seed::Fallback(format!(
                "Hunyuan produced an unusable mesh; using direct Sculta instead: {error}"
            ))),
        },
        Err(error) => Ok(Seed::Fallback(format!(
            "Local Hunyuan generation was unavailable; using direct Sculta instead: {}",
            format!("{error:#}").chars().take(480).collect::<String>()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_selects_only_one_based_user_reference_without_opening_other_paths() {
        let references = [PathBuf::from("first.png"), PathBuf::from("actual.png")];
        assert!(from_input(&references, Some(2), None, |path| {
            assert_eq!(path, Path::new("actual.png"));
            Ok(Seed::Fallback("mock".into()))
        })
        .is_ok());
        for index in [0, 3] {
            assert!(from_input(&references, Some(index), None, |_| unreachable!()).is_err());
        }
        assert!(from_input(&references, None, Some("<svg/>"), |_| unreachable!()).is_err());
        assert!(from_input(&references, Some(2), Some("<svg/>"), |_| unreachable!()).is_err());
    }

    #[test]
    fn text_input_supplies_a_private_png_to_the_mock_generator() {
        let mut staged = None;
        let result = from_input(
            &[],
            None,
            Some(
                r#"<svg viewBox="0 0 512 512"><ellipse cx="256" cy="256" rx="128" ry="200"/></svg>"#,
            ),
            |path| {
                let pixels = image::open(path).unwrap().into_rgba8();
                assert_eq!(pixels.dimensions(), (512, 512));
                assert_eq!(pixels.get_pixel(0, 0).0[3], 0);
                assert_eq!(pixels.get_pixel(256, 256).0[3], 255);
                staged = Some(path.to_owned());
                Ok(Seed::Fallback("mock".into()))
            },
        );
        assert!(result.is_ok());
        assert!(!staged.unwrap().exists());
    }
}
