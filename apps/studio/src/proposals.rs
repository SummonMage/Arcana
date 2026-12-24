//! Proposal review — affected objects, compilation needs and export
//! compatibility, shown *before* a MAGE proposal is applied.
//!
//! When MAGE proposes changes, the chat panel should let the user see what
//! the proposal will touch before committing to it. [`ProposalReview::preview`]
//! answers three questions about a [`ChangeProposal`] against a [`Scene`],
//! without mutating anything:
//!
//! * **What does it affect?** [`ProposalReview::affected_objects`] lists the
//!   entity ids and `"entityId.componentKind"` component keys the proposal
//!   touches (the same key vocabulary as [`crate::edit_history::Edit`]).
//! * **Does it need a compile step?** [`CompilationNeeds`] is `true` when the
//!   proposal adds entities that instantiate a prefab — those introduce asset
//!   work that must be built before export. Plain component edits and
//!   entity removals need no compilation.
//! * **Is it export-compatible?** [`ExportCompat`] carries a
//!   [`CompatVerdict`] (compatible / deprecated / uncompatible) with a reason:
//!   the standard change kinds are compatible; a proposal that would not apply
//!   as-is against the scene (duplicate add, missing entity or component) is
//!   uncompatible; edits to component kinds the current export profile marks
//!   deprecated are deprecated.
//!
//! This module is Bevy-free: previewing is pure logic over the bridge's
//! `ChangeProposal` and the project's `Scene`.

use std::collections::{hash_map::Entry, HashMap};

use arcana_mage_bridge::Change;
use arcana_project::{Component, Scene};

/// Component kinds the current export profile treats as deprecated.
///
/// A proposal that only edits these kinds is still applicable, but the review
/// flags it [`CompatVerdict::Deprecated`] so the user knows the export path
/// will eventually drop them.
const DEPRECATED_COMPONENT_KINDS: &[&str] = &["LegacyAudio", "LegacyRigidbody"];

/// Compilation requirements derived from a proposal's changes.
///
/// Adding an entity with a prefab introduces asset work that must be built
/// before the project can be exported, so such proposals set
/// [`CompilationNeeds::requires_build`] to `true` and list the prefabs in
/// [`CompilationNeeds::assets`]. Component edits and entity removals do not
/// introduce new assets, so they need no compilation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompilationNeeds {
    /// Whether applying the proposal requires a compile/build step.
    pub requires_build: bool,
    /// Prefab (asset) names introduced by the proposal; non-empty exactly when
    /// `requires_build` is `true`.
    pub assets: Vec<String>,
}

impl CompilationNeeds {
    /// A review state with no compilation requirement.
    pub fn none() -> Self {
        Self {
            requires_build: false,
            assets: Vec::new(),
        }
    }

    /// Compilation needs introduced by `assets`; empty assets means none.
    fn from_assets(assets: Vec<String>) -> Self {
        Self {
            requires_build: !assets.is_empty(),
            assets,
        }
    }
}

/// The verdict of an export-compatibility check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CompatVerdict {
    /// The proposal applies as-is and uses current component kinds.
    Compatible,
    /// The proposal applies, but touches component kinds the current export
    /// profile marks deprecated.
    Deprecated,
    /// The proposal would not apply as-is against the scene (duplicate entity
    /// add, or a change targeting a missing entity or component).
    Uncompatible,
}

/// Whether a proposal is compatible with the current export profile/format.
///
/// The verdict is the worst case over all of the proposal's changes; `reason`
/// explains it in human-readable form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportCompat {
    /// The overall verdict (worst case over the proposal's changes).
    pub verdict: CompatVerdict,
    /// Human-readable explanation of the verdict.
    pub reason: String,
}

/// A pre-apply review of a [`ChangeProposal`]: affected objects, compilation
/// requirements and export compatibility.
///
/// Built with [`ProposalReview::preview`], which never mutates the scene it
/// is given; render it for the user with [`ProposalReview::render`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalReview {
    /// The reviewed proposal's id.
    pub proposal_id: String,
    /// The revision the proposal was authored against.
    pub base_revision: u64,
    /// Object keys the proposal touches: entity ids for added/removed
    /// entities, `"entityId.componentKind"` for component edits.
    pub affected_objects: Vec<String>,
    /// Whether (and for which assets) applying the proposal needs a build.
    pub compilation: CompilationNeeds,
    /// Export-profile compatibility verdict and reason.
    pub export_compat: ExportCompat,
}

impl ProposalReview {
    /// Compute the review of `proposal` against `scene` without applying it.
    ///
    /// The scene is only read: affected objects are derived from the proposal's
    /// changes (deduplicated, in change order), the compilation need from the
    /// prefabs of entities the proposal would add, and the export verdict from
    /// whether the changes would apply as-is and which component kinds they
    /// touch.
    pub fn preview(proposal: &arcana_mage_bridge::ChangeProposal, scene: &Scene) -> Self {
        let mut affected_objects: Vec<String> = Vec::new();
        let mut prefab_assets: Vec<String> = Vec::new();
        let mut verdict = CompatVerdict::Compatible;
        let mut reasons: Vec<String> = Vec::new();

        // The bridge applies changes in order, including within a single batch.
        fn kinds(components: &[Component]) -> Vec<&str> {
            components.iter().map(|c| c.kind.as_str()).collect()
        }
        let mut entities: HashMap<_, _> = scene
            .entities
            .iter()
            .map(|e| (e.id.0.as_str(), kinds(&e.components)))
            .collect();
        let track = |key: String, affected: &mut Vec<String>| {
            if !affected.contains(&key) {
                affected.push(key);
            }
        };

        for change in &proposal.changes {
            match change {
                Change::GenerateModel { asset_id, .. } => {
                    track(format!("asset:{asset_id}"), &mut affected_objects);
                }
                Change::SetTerrain { .. } | Change::RemoveTerrain => {
                    track("arcana-terrain".into(), &mut affected_objects);
                }
                Change::AddEntity { entity } => {
                    track(entity.id.0.clone(), &mut affected_objects);
                    // An added entity with a prefab introduces asset work.
                    if let Some(prefab) = &entity.prefab {
                        if !prefab_assets.contains(prefab) {
                            prefab_assets.push(prefab.clone());
                        }
                    }
                    match entities.entry(entity.id.0.as_str()) {
                        Entry::Vacant(entry) => {
                            entry.insert(kinds(&entity.components));
                        }
                        Entry::Occupied(_) => {
                            verdict = CompatVerdict::Uncompatible;
                            reasons.push(format!("entity {:?} already exists", entity.id.0));
                        }
                    }
                }
                Change::RemoveEntity { entity } => {
                    track(entity.0.clone(), &mut affected_objects);
                    if entities.remove(entity.0.as_str()).is_none() {
                        verdict = CompatVerdict::Uncompatible;
                        reasons.push(format!("entity {:?} not found", entity.0));
                    }
                }
                Change::SetComponent { entity, component } => {
                    track(
                        format!("{}.{}", entity.0, component.kind),
                        &mut affected_objects,
                    );
                    let Some(kinds) = entities.get_mut(entity.0.as_str()) else {
                        verdict = CompatVerdict::Uncompatible;
                        reasons.push(format!("entity {:?} not found", entity.0));
                        continue;
                    };
                    if !kinds.contains(&component.kind.as_str()) {
                        kinds.push(component.kind.as_str());
                    }
                    if DEPRECATED_COMPONENT_KINDS.contains(&component.kind.as_str()) {
                        if verdict < CompatVerdict::Deprecated {
                            verdict = CompatVerdict::Deprecated;
                        }
                        reasons.push(format!(
                            "component {:?} is deprecated in the current export profile",
                            component.kind
                        ));
                    }
                }
                Change::RemoveComponent { entity, kind } => {
                    track(format!("{}.{kind}", entity.0), &mut affected_objects);
                    let Some(kinds) = entities.get_mut(entity.0.as_str()) else {
                        verdict = CompatVerdict::Uncompatible;
                        reasons.push(format!("entity {:?} not found", entity.0));
                        continue;
                    };
                    if let Some(index) = kinds.iter().position(|candidate| *candidate == kind) {
                        kinds.remove(index);
                    } else {
                        verdict = CompatVerdict::Uncompatible;
                        reasons.push(format!(
                            "component {kind:?} not found on entity {:?}",
                            entity.0
                        ));
                    }
                }
            }
        }

        let export_compat = if proposal.changes.is_empty() {
            ExportCompat {
                verdict: CompatVerdict::Compatible,
                reason: "no changes: nothing to export differently".to_string(),
            }
        } else {
            let reason = match verdict {
                CompatVerdict::Compatible => format!(
                    "all {} change(s) fit the current export profile",
                    proposal.changes.len()
                ),
                CompatVerdict::Deprecated | CompatVerdict::Uncompatible => reasons.join("; "),
            };
            ExportCompat { verdict, reason }
        };

        Self {
            proposal_id: proposal.id.clone(),
            base_revision: proposal.base_revision,
            affected_objects,
            compilation: CompilationNeeds::from_assets(prefab_assets),
            export_compat,
        }
    }

    /// Render the review as a human-readable, multi-line summary for the chat
    /// panel — affected objects, compilation requirements and export
    /// compatibility, in that order.
    pub fn render(&self) -> String {
        let affected = if self.affected_objects.is_empty() {
            "(none)".to_string()
        } else {
            self.affected_objects.join(", ")
        };
        let compilation = if self.compilation.requires_build {
            format!(
                "compilation required: build asset(s) before export ({})",
                self.compilation.assets.join(", ")
            )
        } else {
            "compilation: not required".to_string()
        };
        let compat = match self.export_compat.verdict {
            CompatVerdict::Compatible => {
                format!("export: compatible — {}", self.export_compat.reason)
            }
            CompatVerdict::Deprecated => {
                format!("export: deprecated — {}", self.export_compat.reason)
            }
            CompatVerdict::Uncompatible => {
                format!("export: uncompatible — {}", self.export_compat.reason)
            }
        };
        format!(
            "proposal {:?} (base revision {})\naffected objects: {}\n{}\n{}",
            self.proposal_id, self.base_revision, affected, compilation, compat
        )
    }
}

/// Build a [`Component`] for tests and callers assembling proposals.
///
/// Convenience wrapper so scene/proposal fixtures do not repeat the struct
/// literal.
pub fn component(kind: &str, data: serde_json::Value) -> Component {
    Component {
        kind: kind.to_string(),
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::{component, CompatVerdict, CompilationNeeds, ProposalReview};
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_project::{Entity, EntityId, Scene};

    fn sample_scene() -> Scene {
        Scene {
            name: "main".to_string(),
            entities: vec![Entity {
                id: EntityId("player".to_string()),
                prefab: None,
                components: vec![component("Transform", serde_json::json!({}))],
            }],
        }
    }

    #[test]
    fn preview_tracks_entity_lifetimes_within_a_batch() {
        let scene = sample_scene();
        let add = Change::AddEntity {
            entity: scene.entities[0].clone(),
        };
        let remove = Change::RemoveEntity {
            entity: EntityId("player".into()),
        };
        let edit = Change::SetComponent {
            entity: EntityId("player".into()),
            component: component("Transform", serde_json::json!({})),
        };
        let verdict = |changes| {
            let proposal = ChangeProposal::new("batch", 0, changes);
            ProposalReview::preview(&proposal, &scene)
                .export_compat
                .verdict
        };
        assert_eq!(
            verdict(vec![remove.clone(), add, edit.clone()]),
            CompatVerdict::Compatible
        );
        assert_eq!(verdict(vec![remove, edit]), CompatVerdict::Uncompatible);
    }

    #[test]
    fn preview_tracks_component_removal_within_a_batch() {
        let scene = sample_scene();
        let remove = Change::RemoveComponent {
            entity: EntityId("player".into()),
            kind: "Transform".into(),
        };
        let set = Change::SetComponent {
            entity: EntityId("player".into()),
            component: component("Transform", serde_json::json!({})),
        };
        let review = |changes| {
            let proposal = ChangeProposal::new("batch", 0, changes);
            ProposalReview::preview(&proposal, &scene)
        };

        let valid = review(vec![remove.clone(), set, remove.clone()]);
        assert_eq!(valid.affected_objects, ["player.Transform"]);
        assert_eq!(valid.export_compat.verdict, CompatVerdict::Compatible);
        assert_eq!(valid.compilation, CompilationNeeds::none());

        let invalid = review(vec![remove.clone(), remove]);
        assert_eq!(invalid.export_compat.verdict, CompatVerdict::Uncompatible);
        assert!(invalid
            .export_compat
            .reason
            .contains("component \"Transform\" not found on entity \"player\""));
    }

    #[test]
    fn preview_does_not_mutate_scene() {
        let scene = sample_scene();
        let before = scene.clone();
        let proposal = ChangeProposal::new(
            "add-gate",
            3,
            vec![
                Change::AddEntity {
                    entity: Entity {
                        id: EntityId("gate-0".to_string()),
                        prefab: Some("gate.prefab".to_string()),
                        components: vec![],
                    },
                },
                Change::SetComponent {
                    entity: EntityId("player".to_string()),
                    component: component(
                        "Transform",
                        serde_json::json!({"position": [1.0, 2.0, 3.0]}),
                    ),
                },
            ],
        );

        let review = ProposalReview::preview(&proposal, &scene);
        assert_eq!(scene, before, "preview must not mutate the scene");
        assert_eq!(review.proposal_id, "add-gate");
        assert_eq!(review.base_revision, 3);
    }

    #[test]
    fn affected_objects_and_compile_need() {
        let scene = sample_scene();
        let proposal = ChangeProposal::new(
            "add-enemies",
            1,
            vec![
                Change::AddEntity {
                    entity: Entity {
                        id: EntityId("goblin-1".to_string()),
                        prefab: Some("goblin.prefab".to_string()),
                        components: vec![],
                    },
                },
                Change::AddEntity {
                    entity: Entity {
                        id: EntityId("torch".to_string()),
                        prefab: None,
                        components: vec![component("Light", serde_json::json!({}))],
                    },
                },
            ],
        );
        let review = ProposalReview::preview(&proposal, &scene);

        // Affected objects: entity ids, deduplicated, in change order.
        assert_eq!(review.affected_objects, vec!["goblin-1", "torch"]);
        // Compile need comes from the prefab only.
        assert_eq!(
            review.compilation,
            CompilationNeeds {
                requires_build: true,
                assets: vec!["goblin.prefab".to_string()],
            }
        );

        // A component-only proposal needs no compilation.
        let tweak = ChangeProposal::new(
            "tweak",
            1,
            vec![Change::SetComponent {
                entity: EntityId("player".to_string()),
                component: component(
                    "Transform",
                    serde_json::json!({"position": [9.0, 0.0, 0.0]}),
                ),
            }],
        );
        let tweak_review = ProposalReview::preview(&tweak, &scene);
        assert!(!tweak_review.compilation.requires_build);
        assert!(tweak_review.compilation.assets.is_empty());
        assert_eq!(tweak_review.affected_objects, vec!["player.Transform"]);
    }

    #[test]
    fn export_compat_verdict() {
        let scene = sample_scene();

        // Standard changes against an existing scene are compatible.
        let ok = ChangeProposal::new(
            "ok",
            1,
            vec![Change::SetComponent {
                entity: EntityId("player".to_string()),
                component: component("Transform", serde_json::json!({})),
            }],
        );
        let ok_review = ProposalReview::preview(&ok, &scene);
        assert_eq!(ok_review.export_compat.verdict, CompatVerdict::Compatible);

        // A change targeting a missing entity is uncompatible.
        let bad = ChangeProposal::new(
            "bad",
            1,
            vec![Change::RemoveEntity {
                entity: EntityId("ghost".to_string()),
            }],
        );
        let bad_review = ProposalReview::preview(&bad, &scene);
        assert_eq!(
            bad_review.export_compat.verdict,
            CompatVerdict::Uncompatible
        );
        assert!(bad_review.export_compat.reason.contains("ghost"));

        // Editing a deprecated component kind is deprecated.
        let legacy = ChangeProposal::new(
            "legacy",
            1,
            vec![Change::SetComponent {
                entity: EntityId("player".to_string()),
                component: component("LegacyAudio", serde_json::json!({})),
            }],
        );
        let legacy_review = ProposalReview::preview(&legacy, &scene);
        assert_eq!(
            legacy_review.export_compat.verdict,
            CompatVerdict::Deprecated
        );
    }

    #[test]
    fn remove_entity_is_reflected() {
        let scene = sample_scene();
        let proposal = ChangeProposal::new(
            "clean-up",
            2,
            vec![Change::RemoveEntity {
                entity: EntityId("player".to_string()),
            }],
        );
        let review = ProposalReview::preview(&proposal, &scene);

        assert_eq!(review.affected_objects, vec!["player"]);
        assert!(!review.compilation.requires_build);
        assert_eq!(review.export_compat.verdict, CompatVerdict::Compatible);
        // The render mentions the removed entity and needs no build.
        let rendered = review.render();
        assert!(rendered.contains("player"));
        assert!(rendered.contains("not required"));
    }
}
