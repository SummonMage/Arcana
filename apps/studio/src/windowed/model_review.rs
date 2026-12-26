use arcana_mage_bridge::{Change, ChangeProposal};
use arcana_studio::session::{GeneratedModels, SeedMesh};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

mod render;
mod topology;

pub(super) fn render_contact_sheet(bytes: &[u8]) -> Result<(Vec<u8>, Value), String> {
    let (png, mut metadata) = render::render(bytes)?;
    let topology = topology::Topology::measure_validated(bytes)?;
    metadata["position_welded_topology"] = json!(topology);
    metadata["structural_rejection"] = json!(topology.invalid().then(|| topology.report()));
    Ok((png, metadata))
}

pub(super) enum VisualCheck {
    Rejected(String),
    Ready { png: Vec<u8>, report: String },
}

pub(super) fn visual_check(path: &Path) -> Result<VisualCheck, String> {
    let asset = arcana_content::import_local(arcana_content::ContentFormat::Glb, path)
        .map_err(|error| format!("read visual check GLB: {error}"))?;
    let topology = topology::Topology::measure_validated(&asset.bytes)?;
    let report = topology.report();
    if topology.invalid() {
        return Ok(VisualCheck::Rejected(report));
    }
    let (png, _) = render::render_validated(&asset.bytes).map_err(|e| format!("{report}. {e}"))?;
    Ok(VisualCheck::Ready { png, report })
}

#[cfg(test)]
fn visual_check_sheet(path: &Path) -> Result<Vec<u8>, String> {
    match visual_check(path)? {
        VisualCheck::Ready { png, .. } => Ok(png),
        VisualCheck::Rejected(report) => Err(report),
    }
}

pub(super) const SKILLS: &str = include_str!("modeling-skills.md");
const MAX_MODELS: usize = 4;
const MAX_DRAFTS_PER_MODEL: u32 = 6;
const MAX_FINDING_BYTES: usize = 800;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    Draft {
        id: String,
        source: String,
        #[serde(default)]
        preview: Option<Placement>,
    },
    Review {
        candidate: u32,
        pass: bool,
        finding: String,
        revision: Option<String>,
        #[serde(default)]
        discard_seed: bool,
        edits: Option<Value>,
    },
}

/// Presentation only. The final edit block independently selects what to save.
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(tag = "target", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Placement {
    Player,
    Scene { position: [f32; 3] },
}

pub(super) struct LiveDraft {
    pub placement: Placement,
    pub model: arcana_content::ValidatedAsset,
}

#[derive(Default)]
pub(super) struct Review {
    attempts: BTreeMap<String, u32>,
    serial: u32,
    approved: BTreeMap<String, u32>,
    models: GeneratedModels,
    shown: Option<Draft>,
    latest_source: String,
    require_seed: bool,
    seeds: BTreeMap<String, Seed>,
}

pub(super) enum Seed {
    Generated(Arc<SeedMesh>),
    Fallback(String),
}

struct Draft {
    id: String,
    serial: u32,
    placement: Option<Placement>,
    model: GeneratedModels,
    image: tempfile::NamedTempFile,
    structural_rejection: Option<String>,
}

impl Review {
    pub(super) fn requiring_seed() -> Self {
        Self {
            require_seed: true,
            ..Self::default()
        }
    }

    pub(super) fn seed_notes(&self) -> String {
        self.seeds
            .iter()
            .map(|(id, seed)| match seed {
                Seed::Fallback(reason) => format!("Model `{id}`: {reason}\n"),
                Seed::Generated(mesh) => {
                    let (_, triangles, _) = mesh.summary();
                    format!("Model `{id}`: Hunyuan generated a {triangles}-triangle seed.\n")
                }
            })
            .collect()
    }

    pub(super) fn seed(
        &mut self,
        id: String,
        plan_only: bool,
        generate: impl FnOnce() -> Result<Seed, String>,
    ) -> Result<Value, String> {
        if plan_only {
            return Err("Model seeds are not available in Plan mode.".into());
        }
        if self.shown.is_some() {
            return Err(
                "Review the currently attached candidate before seeding another model.".into(),
            );
        }
        if id.is_empty()
            || id.len() > 120
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(
                "Use a model ID of 1–120 ASCII letters, digits, hyphens or underscores.".into(),
            );
        }
        if self.seeds.contains_key(&id) {
            return Err(format!(
                "Model {id} already has a seed or fallback decision; reuse it for all revisions."
            ));
        }
        if self.seeds.len() >= MAX_MODELS {
            return Err("Studio can seed at most four model IDs per turn.".into());
        }
        let seed = generate()?;
        let result = match &seed {
            Seed::Generated(mesh) => {
                let (vertices, triangles, size) = mesh.summary();
                json!({"id": id, "method": "Hunyuan", "vertices": vertices, "triangles": triangles,
                       "normalizedSizeXYZ": size, "baseZ": 0, "scultaInput": "seed_part"})
            }
            Seed::Fallback(reason) => {
                json!({"id": id, "method": "direct Sculta fallback", "reason": reason})
            }
        };
        self.seeds.insert(id, seed);
        Ok(result)
    }

    pub(super) fn image(&self) -> Option<&Path> {
        self.shown.as_ref().map(|draft| draft.image.path())
    }

    pub(super) fn source_context(&self) -> &str {
        &self.latest_source
    }

    pub(super) fn run(
        &mut self,
        action: Action,
        plan_only: bool,
        show: impl FnOnce(LiveDraft),
    ) -> Result<Value, String> {
        if plan_only {
            return Err("Model drafts are not available in Plan mode.".into());
        }
        match action {
            Action::Draft {
                id,
                source,
                preview,
            } => self.bake(id, source, preview, show),
            Action::Review {
                candidate,
                pass,
                finding,
                revision,
                discard_seed,
                edits,
            } => {
                if pass && revision.is_some() || !pass && edits.is_some() {
                    return Err(
                        "Use revision only on a failed review and edits only on a passing review."
                            .into(),
                    );
                }
                if discard_seed && (pass || revision.is_none()) {
                    return Err("Discard a seed only on a failed review with a complete Sculta-only replacement in revision.".into());
                }
                let finding = finding.trim();
                if finding.is_empty() || finding.len() > MAX_FINDING_BYTES {
                    return Err(
                        "Describe the visual evidence or the correction needed (1–800 bytes)."
                            .into(),
                    );
                }
                if !self
                    .shown
                    .as_ref()
                    .is_some_and(|draft| draft.serial == candidate)
                {
                    return Err("Review the candidate shown in the attached contact sheet, not a stale candidate.".into());
                }
                if discard_seed
                    && !self.shown.as_ref().is_some_and(|draft| {
                        matches!(self.seeds.get(&draft.id), Some(Seed::Generated(_)))
                    })
                {
                    return Err("The candidate has no Hunyuan seed to discard.".into());
                }
                if let (true, Some(reason)) =
                    (pass, &self.shown.as_ref().unwrap().structural_rejection)
                {
                    return Err(format!(
                        "Cannot approve invalid mesh. {reason}. Revise the draft."
                    ));
                }
                let draft = self.shown.take().unwrap();
                if discard_seed {
                    self.approved.remove(&draft.id);
                    self.models.remove(&draft.id);
                    self.seeds.insert(
                        draft.id.clone(),
                        Seed::Fallback(format!("Hunyuan seed failed visual review: {finding}")),
                    );
                }
                if pass {
                    self.approved.insert(draft.id.clone(), candidate);
                    self.models.append(draft.model);
                }
                let mut result = json!({
                    "id": draft.id, "candidate": candidate, "passed": pass, "finding": finding,
                    "operation": pass.then(|| json!({
                        "op": "generateModel", "assetId": draft.id, "candidate": candidate
                    }))
                });
                if discard_seed {
                    result["seed_discarded"] = json!(true);
                }
                if let Some(source) = revision {
                    result["revision"] = match self.bake(draft.id, source, draft.placement, show) {
                        Ok(next) => next,
                        Err(error) => json!({"error": error}),
                    };
                }
                if let Some(edits) = edits {
                    result["edits"] = edits;
                }
                Ok(result)
            }
        }
    }

    fn bake(
        &mut self,
        id: String,
        source: String,
        preview: Option<Placement>,
        show: impl FnOnce(LiveDraft),
    ) -> Result<Value, String> {
        if self.shown.is_some() {
            return Err("Review the currently attached candidate before drafting another.".into());
        }
        if self.require_seed && !self.seeds.contains_key(&id) {
            return Err(format!(
                "Call model_seed successfully for {id} before making a Sculta draft."
            ));
        }
        if !self.attempts.contains_key(&id) && self.attempts.len() >= MAX_MODELS {
            return Err("Studio can review at most four model IDs per turn.".into());
        }
        let count = self.attempts.entry(id.clone()).or_default();
        if *count == MAX_DRAFTS_PER_MODEL {
            return Err(format!(
                "No model drafts remain for {id}. Do not submit an unverified model."
            ));
        }
        *count += 1;
        self.shown = None;
        self.approved.remove(&id);
        self.models.remove(&id);
        // Each Mage round starts fresh. Keep just the latest script,
        // including a failed bake, so the next round can revise it.
        self.latest_source.clear();
        if source.len() <= 32 * 1024 {
            self.latest_source.push_str(&source);
        }
        let model = match self.seeds.get(&id) {
            Some(Seed::Generated(mesh)) => {
                GeneratedModels::bake_seeded_candidate(id.clone(), source, mesh.clone())
            }
            _ => GeneratedModels::bake_candidate(id.clone(), source),
        }
        .map_err(|err| err.to_string())?;
        if let Some(placement) = preview {
            show(LiveDraft {
                placement,
                model: model[&id].0.clone(),
            });
        }
        let (png, metrics) = render_contact_sheet(&model[&id].0.bytes)?;
        let mut image = tempfile::Builder::new()
            .prefix("arcana-model-review-")
            .suffix(".png")
            .tempfile()
            .map_err(|err| err.to_string())?;
        image.write_all(&png).map_err(|err| err.to_string())?;
        self.serial += 1;
        self.shown = Some(Draft {
            id: id.clone(),
            serial: self.serial,
            placement: preview,
            model,
            image,
            structural_rejection: metrics["structural_rejection"].as_str().map(str::to_owned),
        });
        Ok(json!({
            "id": id, "candidate": self.serial, "metrics": metrics,
            "imageAttached": true, "views": [["front", "side"], ["back", "three-quarter"]],
            "draftsRemaining": MAX_DRAFTS_PER_MODEL - *count
        }))
    }

    /// Resolve turn-local approvals into the planner's source-based operations.
    pub(super) fn resolve(&self, block: &str) -> Result<String, String> {
        let mut value: Value =
            serde_json::from_str(block).map_err(|err| format!("Invalid scene proposal: {err}"))?;
        if let Some(ops) = value.get_mut("operations").and_then(Value::as_array_mut) {
            for op in ops.iter_mut().filter(|op| op["op"] == "generateModel") {
                let id = op["assetId"].as_str().unwrap_or_default();
                let candidate = op["candidate"].as_u64();
                let approved = self.approved.get(id).copied().map(u64::from);
                if candidate.is_none() || candidate != approved || op.get("source").is_some() {
                    return Err(format!("Model {id:?} has no matching visual approval from this turn. Review the rendered model and use its returned operation."));
                }
                let source = self.models[id].1.clone();
                let op = op.as_object_mut().unwrap();
                op.remove("candidate");
                op.insert("source".into(), Value::String(source));
            }
        }
        Ok(value.to_string())
    }

    pub(super) fn into_models(mut self, proposal: &ChangeProposal) -> GeneratedModels {
        let ids = proposal
            .changes
            .iter()
            .filter_map(|change| match change {
                Change::GenerateModel { asset_id, .. } => Some(asset_id.clone()),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        self.models.retain_ids(&ids);
        self.models
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_hunyuan_seed_is_not_required_or_saved_for_replacement() {
        let mut review = Review::requiring_seed();
        let seed = SeedMesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            vec![0, 2, 1, 0, 1, 3, 1, 2, 3, 2, 0, 3],
        )
        .unwrap();
        review
            .seed("test".into(), false, || Ok(Seed::Generated(Arc::new(seed))))
            .unwrap();
        let initial = review
            .run(
                Action::Draft {
                    id: "test".into(),
                    source: "-- arcana:mesh\npart(.4,.2,.6,.8); seed_part(1,1,1,0,0,0)".into(),
                    preview: None,
                },
                false,
                |_| unreachable!(),
            )
            .unwrap();
        let candidate = u32::try_from(initial["candidate"].as_u64().unwrap()).unwrap();
        let replacement = "-- arcana:mesh\npart(.4,.2,.6,.8); vertex(0,0,0); vertex(1,0,0); vertex(0,1,1); triangle(1,2,3)";
        let review_action = |candidate, pass, revision, discard_seed| Action::Review {
            candidate,
            pass,
            finding: "Seed is malformed".into(),
            revision,
            discard_seed,
            edits: None,
        };
        assert!(review
            .run(
                review_action(candidate, true, None, true),
                false,
                |_| unreachable!()
            )
            .is_err());
        assert!(review
            .run(
                review_action(candidate + 1, false, Some(replacement.into()), true),
                false,
                |_| unreachable!(),
            )
            .is_err());
        let result = review
            .run(
                review_action(candidate, false, Some(replacement.into()), true),
                false,
                |_| unreachable!(),
            )
            .unwrap();
        assert_eq!(result["seed_discarded"], true);
        assert!(matches!(review.seeds.get("test"), Some(Seed::Fallback(_))));
        let next = u32::try_from(
            result["revision"]["candidate"]
                .as_u64()
                .unwrap_or_else(|| panic!("{result}")),
        )
        .unwrap();
        assert_ne!(candidate, next);
        let proposal = |n| {
            json!({"operations":[{"op":"generateModel","assetId":"test","candidate":n}]})
                .to_string()
        };
        assert!(review.resolve(&proposal(next)).is_err());
        review
            .run(
                review_action(next, true, None, false),
                false,
                |_| unreachable!(),
            )
            .unwrap();
        assert!(review.resolve(&proposal(candidate)).is_err());
        let resolved: Value =
            serde_json::from_str(&review.resolve(&proposal(next)).unwrap()).unwrap();
        assert_eq!(resolved["operations"][0]["source"], replacement);
    }

    #[test]
    fn explicit_fallback_is_reported_and_cannot_be_reseeded() {
        let mut review = Review::requiring_seed();
        assert!(review.seed("desk".into(), true, || unreachable!()).is_err());
        assert!(review
            .seed("outside/path".into(), false, || unreachable!())
            .is_err());
        let value = review
            .seed("desk".into(), false, || {
                Ok(Seed::Fallback(
                    "Hunyuan 3D is not installed; using direct Sculta instead.".into(),
                ))
            })
            .unwrap();
        assert_eq!(value["method"], "direct Sculta fallback");
        assert!(review
            .seed_notes()
            .contains("Model `desk`: Hunyuan 3D is not installed"));
        assert!(review
            .seed("desk".into(), false, || unreachable!())
            .unwrap_err()
            .contains("reuse"));
        assert!(review
            .run(
                Action::Draft {
                    id: "desk".into(),
                    source: String::new(),
                    preview: None
                },
                false,
                |_| unreachable!()
            )
            .unwrap_err()
            .contains("source"));
    }

    #[test]
    fn model_review_is_turn_local_and_budgeted() {
        let mut review = Review::default();
        let draft = |id: &str| Action::Draft {
            id: id.into(),
            preview: None,
            source: String::new(),
        };
        assert!(review
            .run(draft("test"), true, |_| panic!(
                "Plan mode previewed a draft"
            ))
            .unwrap_err()
            .contains("Plan"));
        assert!(review.attempts.is_empty());
        for _ in 0..MAX_DRAFTS_PER_MODEL {
            assert!(review
                .run(draft("test"), false, |_| panic!(
                    "Invalid draft was previewed"
                ))
                .unwrap_err()
                .contains("source"));
        }
        assert!(review
            .run(draft("test"), false, |_| panic!(
                "Over-budget draft was previewed"
            ))
            .unwrap_err()
            .contains("No model drafts"));
        for id in ["another", "third", "fourth"] {
            assert!(review.run(draft(id), false, |_| unreachable!()).is_err());
        }
        assert!(review
            .run(draft("fifth"), false, |_| unreachable!())
            .unwrap_err()
            .contains("four model IDs"));
        assert!(review.image().is_none());
        assert!(review
            .run(
                Action::Review {
                    candidate: 1,
                    pass: true,
                    finding: "Not shown".into(),
                    revision: None,
                    discard_seed: false,
                    edits: None,
                },
                false,
                |_| unreachable!()
            )
            .unwrap_err()
            .contains("stale"));
        assert!(Review::default()
            .resolve(r#"{"operations":[{"op":"generateModel","assetId":"test","candidate":1}]}"#)
            .unwrap_err()
            .contains("no matching visual approval"));
    }
}
