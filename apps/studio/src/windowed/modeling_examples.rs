//! Small, local retrieval index of original Sculta recipes and optional
//! independently licensed 3DCodeData visual examples.

mod encoder;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use image::{ImageFormat, Rgba, RgbaImage};
use serde::Deserialize;
use serde_json::{json, Value};

const KEYWORD_HITS: usize = 2;
const SEMANTIC_HITS: usize = 3;
const MAX_PREVIEWS: usize = 2;
// MiniLM's cosine scores are not probabilities. Reject weak matches and avoid
// filling the prompt with weaker recipes just because slots remain.
const MIN_SIMILARITY: f32 = 0.36;
const MAX_SIMILARITY_GAP: f32 = 0.14;
const MAX_QUERY_BYTES: usize = 512;
const MAX_CAPTION_BYTES: usize = 1024;
const MAX_DATASET_ENTRIES: usize = 256;
const TILE: u32 = 384;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    subject: String,
}

struct Example {
    name: &'static str,
    description: &'static str,
    dataset_id: &'static str,
    keywords: &'static [&'static str],
    source: &'static str,
}

const EXAMPLES: &[Example] = &[
    Example {
        name: "Armchair",
        description: "A low upholstered lounge chair for one person, with a deep seat cushion, \
            an angled padded backrest, rounded armrests and a wood frame with short legs. \
            Beveled boxes and rotated back and arms build the silhouette.",
        dataset_id: "ArmChair_000",
        keywords: &[
            "armchair", "chair", "seating", "sofa", "loveseat", "cushion",
        ],
        source: include_str!("modeling_examples/armchair.sculta"),
    },
    Example {
        name: "Table",
        description: "A freestanding coffee table with a broad rectangular tabletop on angled \
            legs above a low stretcher. Repeated leg parts and softly beveled edges make a \
            simple piece of wood furniture for setting drinks or objects on.",
        dataset_id: "CoffeeTable_000",
        keywords: &["table", "desk", "workbench", "counter", "nightstand"],
        source: include_str!("modeling_examples/table.sculta"),
    },
    Example {
        name: "Bookcase",
        description: "An upright open wooden bookcase and storage cabinet with compartments, \
            repeated horizontal shelves, a closed back and a pair of bottom doors with pulls. \
            Flat beveled boards and regularly spaced shelves divide the interior.",
        dataset_id: "Cabinet_000",
        keywords: &[
            "bookcase",
            "bookshelf",
            "shelf",
            "shelving",
            "cabinet",
            "cupboard",
        ],
        source: include_str!("modeling_examples/bookshelf.sculta"),
    },
    Example {
        name: "Planter",
        description: "A hollow cylindrical ceramic flower pot for growing herbs, with an open \
            top, thick rolled rim, gently tapered walls and a matching drip saucer. Revolved \
            profiles produce round vessels with an interior and an inset base.",
        dataset_id: "PlantPot_000",
        keywords: &["planter", "plantpot", "pot", "plant", "vase"],
        source: include_str!("modeling_examples/planter.sculta"),
    },
];

fn rank(subject: &str) -> Vec<&'static Example> {
    let subject = subject.to_ascii_lowercase();
    let words: Vec<_> = subject
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut ranked: Vec<_> = EXAMPLES
        .iter()
        .filter_map(|example| {
            let score: usize = example
                .keywords
                .iter()
                .enumerate()
                .filter(|(_, key)| {
                    words
                        .iter()
                        .any(|word| *word == **key || word.strip_suffix('s') == Some(**key))
                })
                .map(|(index, _)| if index == 0 { 3 } else { 1 })
                .sum();
            (score != 0).then_some((score, example))
        })
        .collect();
    // Stable sorting keeps catalog order as the tie break.
    ranked.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    ranked
        .into_iter()
        .take(KEYWORD_HITS)
        .map(|(_, entry)| entry)
        .collect()
}

struct SemanticIndex {
    encoder: encoder::Encoder,
    corpus: Vec<Vec<f32>>,
}

impl SemanticIndex {
    fn load(directory: &Path) -> anyhow::Result<Self> {
        let encoder = encoder::Encoder::load(directory)?;
        let corpus = EXAMPLES
            .iter()
            .map(|recipe| encoder.embed(recipe.description))
            .collect::<anyhow::Result<_>>()?;
        Ok(Self { encoder, corpus })
    }

    fn search(&self, subject: &str) -> anyhow::Result<Vec<&'static Example>> {
        let query = self.encoder.embed(subject)?;
        Ok(rank_embeddings(&query, &self.corpus))
    }
}

fn rank_embeddings(query: &[f32], corpus: &[Vec<f32>]) -> Vec<&'static Example> {
    let mut ranked: Vec<_> = corpus
        .iter()
        .zip(EXAMPLES)
        .filter_map(|(vector, recipe)| {
            // The encoder returns unit vectors, so cosine is the dot product.
            let score: f32 = query.iter().zip(vector).map(|(a, b)| a * b).sum();
            (score >= MIN_SIMILARITY).then_some((score, recipe))
        })
        .collect();
    // Keep corpus order for ties.
    ranked.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    let cutoff = ranked
        .first()
        .map_or(1.0, |(score, _)| score - MAX_SIMILARITY_GAP);
    ranked
        .into_iter()
        .take_while(|(score, _)| *score >= cutoff)
        .take(SEMANTIC_HITS)
        .map(|(_, recipe)| recipe)
        .collect()
}

fn semantic_rank(directory: &Path, subject: &str) -> anyhow::Result<Vec<&'static Example>> {
    // Retrieval runs on the author worker. Reuse the model and document vectors
    // across drafts; only the new subject needs to go through the encoder.
    static INDEX: Mutex<Option<(PathBuf, SemanticIndex)>> = Mutex::new(None);
    let mut cache = INDEX
        .lock()
        .map_err(|_| anyhow::anyhow!("semantic recipe cache was poisoned"))?;
    if let Some((path, index)) = &*cache {
        if path == directory {
            return index.search(subject);
        }
    }
    let index = SemanticIndex::load(directory)?;
    let hits = index.search(subject)?;
    *cache = Some((directory.into(), index));
    Ok(hits)
}

fn dataset_rank(root: &Path, subject: &str, recipes: &[&Example]) -> Vec<String> {
    let text = subject.to_ascii_lowercase();
    let words: Vec<_> = text
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let phrases: Vec<_> = words
        .windows(2)
        .map(|pair| pair.concat())
        .chain(words.iter().map(|word| word.to_string()))
        .collect();
    let mut ranked = Vec::new();
    if let Ok(entries) = root.read_dir() {
        for (index, entry) in entries.enumerate() {
            if index == MAX_DATASET_ENTRIES {
                // A bounded import is expected; don't depend on filesystem
                // iteration order when only part of a library could be read.
                ranked.clear();
                break;
            }
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            let Some((category, variant)) = id.rsplit_once('_') else {
                continue;
            };
            if category.is_empty()
                || !category.bytes().all(|byte| byte.is_ascii_alphanumeric())
                || variant.len() != 3
                || !variant.bytes().all(|byte| byte.is_ascii_digit())
            {
                continue;
            }
            let category = category.to_ascii_lowercase();
            if phrases.iter().any(|phrase| {
                phrase == &category || phrase.strip_suffix('s') == Some(category.as_str())
            }) {
                ranked.push(id);
            }
        }
    }
    ranked.sort_unstable();
    // Show different designs rather than spending both slots on variants of
    // one category. Fall back to the closest curated category when needed.
    let mut categories = std::collections::HashSet::new();
    let category = |id: &str| {
        id.split('_')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    ranked.retain(|id| categories.insert(category(id)));
    for recipe in recipes {
        if categories.insert(category(recipe.dataset_id)) {
            ranked.push(recipe.dataset_id.into());
        }
    }
    ranked
}

pub(super) fn retrieve(
    query: Query,
    screenshot: &mut Option<tempfile::NamedTempFile>,
) -> Result<Value, String> {
    let root = std::env::var_os("ARCANA_3DCODEDATA_DIR").map(PathBuf::from);
    let model = if std::env::var_os("ARCANA_MODEL_RETRIEVAL").as_deref() == Some("keyword".as_ref())
    {
        None
    } else {
        crate::modeling_embedding_model::directory()
    };
    let (result, sheet) = lookup(&query.subject, root.as_deref(), model.as_deref())?;
    *screenshot = sheet;
    Ok(result)
}

fn lookup(
    subject: &str,
    root: Option<&Path>,
    model: Option<&Path>,
) -> Result<(Value, Option<tempfile::NamedTempFile>), String> {
    if subject.trim().is_empty() || subject.len() > MAX_QUERY_BYTES {
        return Err(format!(
            "Example subject must be 1–{MAX_QUERY_BYTES} bytes."
        ));
    }
    let semantic = model.filter(|path| path.is_dir()).and_then(|path| {
        semantic_rank(path, subject)
            .map_err(|error| {
                eprintln!(
                    "studio: semantic recipe retrieval unavailable, using keywords: {error:#}"
                );
            })
            .ok()
    });
    let (matches, retrieval) = match semantic {
        Some(hits) => (hits, "semantic"),
        None => (rank(subject), "keyword"),
    };
    let examples: Vec<_> = matches
        .iter()
        .map(|example| {
            json!({
                "name": example.name,
                "description": example.description,
                "sculta": example.source,
            })
        })
        .collect();
    let mut previews = Vec::new();
    let mut visual_examples = Vec::new();
    if let Some(root) = root {
        for id in dataset_rank(root, subject, &matches) {
            let directory = root.join(&id);
            let Some(caption) = read_caption(&directory.join("caption.txt")) else {
                continue;
            };
            let Ok(image) = super::reference_images::load_pixels(&directory.join("preview.webp"))
            else {
                continue;
            };
            previews.push(image.thumbnail(TILE, TILE).into_rgba8());
            visual_examples.push(json!({
                "dataset": "YipengGao/3DCodeBench (3DCodeData)",
                "instance": id,
                "caption": caption,
                "image_tile_from_left": previews.len(),
            }));
            if previews.len() == MAX_PREVIEWS {
                break;
            }
        }
    }
    let sheet = make_sheet(&previews).map_err(|error| format!("Example preview: {error}"))?;
    Ok((
        json!({"recipe_retrieval": retrieval, "examples": examples, "dataset_examples": visual_examples, "example_sheet_attached": sheet.is_some()}),
        sheet,
    ))
}

fn read_caption(path: &Path) -> Option<String> {
    if !path.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_CAPTION_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CAPTION_BYTES {
        return None;
    }
    let caption = std::str::from_utf8(&bytes).ok()?.trim();
    (!caption.is_empty()).then(|| caption.to_owned())
}

fn make_sheet(tiles: &[RgbaImage]) -> Result<Option<tempfile::NamedTempFile>, image::ImageError> {
    if tiles.is_empty() {
        return Ok(None);
    }
    let mut sheet = RgbaImage::from_pixel(TILE * tiles.len() as u32, TILE, Rgba([24, 24, 24, 255]));
    for (index, tile) in tiles.iter().enumerate() {
        image::imageops::overlay(
            &mut sheet,
            tile,
            i64::from(TILE * index as u32 + (TILE - tile.width()) / 2),
            i64::from((TILE - tile.height()) / 2),
        );
    }
    let mut file = tempfile::Builder::new().suffix(".png").tempfile()?;
    sheet.write_to(file.as_file_mut(), ImageFormat::Png)?;
    Ok(Some(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_recipes_bake_as_studio_candidates() {
        for example in EXAMPLES {
            let id = example.name.to_ascii_lowercase();
            let models = arcana_studio::session::GeneratedModels::bake_candidate(
                id.clone(),
                example.source.to_owned(),
            )
            .unwrap_or_else(|error| panic!("{id}: {error}"));
            assert!(models[&id].0.bytes.starts_with(b"glTF"));
        }
    }

    #[test]
    fn ranks_related_recipes_without_forcing_matches() {
        let hits = rank("Low TABLE with upholstered armchairs and matching vase");
        assert_eq!(
            hits.iter().map(|hit| hit.name).collect::<Vec<_>>(),
            ["Armchair", "Table"]
        );
        assert!(rank("a playable android with thrusters").is_empty());
        assert!(lookup(&"a".repeat(MAX_QUERY_BYTES + 1), None, None).is_err());
    }

    #[test]
    fn semantic_ranking_limits_hits_and_drops_weak_matches() {
        let names = |corpus: &[Vec<f32>]| {
            rank_embeddings(&[1.0], corpus)
                .into_iter()
                .map(|hit| hit.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&[vec![0.65], vec![0.70], vec![0.65], vec![0.65]]),
            ["Table", "Armchair", "Bookcase"]
        );
        assert_eq!(
            names(&[vec![0.3], vec![0.55], vec![0.8], vec![0.75]]),
            ["Bookcase", "Planter"]
        );
        assert!(names(&[vec![0.35], vec![0.31], vec![0.2], vec![0.0]]).is_empty());
    }

    #[test]
    fn unusable_model_falls_back_to_keywords() {
        let model = tempfile::tempdir().unwrap();
        let (result, _) = lookup("table", None, Some(model.path())).unwrap();
        assert_eq!(result["recipe_retrieval"], "keyword");
        assert_eq!(result["examples"][0]["name"], "Table");
    }

    #[test]
    #[ignore = "requires the locally installed MiniLM weights"]
    fn installed_model_retrieves_paraphrases_without_keywords() {
        let model = crate::modeling_embedding_model::directory().expect("model location");
        for (subject, expected) in [
            ("a ceramic vessel for growing herbs", "Planter"),
            (
                "a padded seat for one person with a back and rests on either side",
                "Armchair",
            ),
            (
                "a low platform with splayed legs for resting drinks",
                "Table",
            ),
            (
                "a tall piece of furniture with rows for storing novels",
                "Bookcase",
            ),
        ] {
            let (keyword, _) = lookup(subject, None, None).unwrap();
            assert_eq!(keyword["examples"], json!([]), "{subject}");
            let (semantic, _) = lookup(subject, None, Some(&model)).unwrap();
            assert_eq!(semantic["recipe_retrieval"], "semantic");
            assert_eq!(
                semantic["examples"][0]["name"], expected,
                "{subject}: {semantic}"
            );
        }
        let (unrelated, _) =
            lookup("a playable android with thrusters", None, Some(&model)).unwrap();
        assert_eq!(unrelated["examples"], json!([]));
    }

    #[test]
    fn original_recipes_work_offline_and_bad_previews_do_not_hide_them() {
        let root = tempfile::tempdir().unwrap();
        let entry = root.path().join("ArmChair_000");
        std::fs::create_dir(&entry).unwrap();
        std::fs::write(entry.join("caption.txt"), "Traditional armchair").unwrap();
        std::fs::write(entry.join("preview.webp"), b"not an image").unwrap();
        let (result, sheet) = lookup("armchair", Some(root.path()), None).unwrap();
        assert!(!result["examples"][0]["sculta"].as_str().unwrap().is_empty());
        assert_eq!(result["dataset_examples"], json!([]));
        assert!(sheet.is_none());
    }

    #[test]
    fn sheet_order_corresponds_to_labelled_dataset_results() {
        let root = tempfile::tempdir().unwrap();
        for (id, pixel) in [
            ("ArmChair_000", [230, 0, 0, 255]),
            ("CoffeeTable_000", [0, 230, 0, 255]),
        ] {
            let entry = root.path().join(id);
            std::fs::create_dir(&entry).unwrap();
            std::fs::write(entry.join("caption.txt"), "Example caption").unwrap();
            RgbaImage::from_pixel(2, 2, Rgba(pixel))
                .save(entry.join("preview.webp"))
                .unwrap();
        }
        let (result, sheet) = lookup("armchair and table", Some(root.path()), None).unwrap();
        assert_eq!(result["dataset_examples"][1]["image_tile_from_left"], 2);
        let pixels = image::open(sheet.unwrap().path()).unwrap().to_rgba8();
        assert_eq!(pixels.get_pixel(TILE / 2, TILE / 2).0, [230, 0, 0, 255]);
        assert_eq!(
            pixels.get_pixel(TILE + TILE / 2, TILE / 2).0,
            [0, 230, 0, 255]
        );
    }

    #[test]
    fn imported_categories_need_no_hardcoded_recipe() {
        let root = tempfile::tempdir().unwrap();
        for id in [
            "AgaveMonocot_002",
            "AgaveMonocot_001",
            "AgaveMonocot_wrong",
            "WallLamp_000",
        ] {
            std::fs::create_dir(root.path().join(id)).unwrap();
        }
        assert_eq!(
            dataset_rank(root.path(), "an agave monocot", &[]),
            ["AgaveMonocot_001"]
        );
        assert!(dataset_rank(root.path(), "another unlisted design", &[]).is_empty());
    }
}
