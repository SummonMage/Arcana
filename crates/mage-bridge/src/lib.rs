//! Editor tool bridge between MAGE and the project schema.
//!
//! This crate exposes a small, serde-driven tool protocol so an external agent
//! (MAGE) can assemble an Arcana project through a stable API instead of hand
//! writing JSON. The core type is [`BridgeSession`], which holds an in-memory
//! [`arcana_project::Manifest`] and [`arcana_project::Scene`] and applies
//! [`ToolRequest`]s ([`create_project`], [`set_scene`], [`add_entity`],
//! [`add_component`], [`import_asset`], [`ask_inference`]) to it. Validation is
//! delegated to [`arcana_project::validate_scene`], and the current scene can be
//! serialized back to the canonical scene JSON shape with [`scene_to_json`].
//!
//! ```
//! use arcana_mage_bridge::{BridgeSession, ToolRequest};
//! use serde_json::json;
//!
//! let mut session = BridgeSession::new();
//! let create = session.apply(&ToolRequest::new(
//!     "create_project",
//!     json!({ "project": "driving-demo" }),
//! ));
//! assert!(create.ok);
//!
//! let scene = session.apply(&ToolRequest::new("set_scene", json!({ "name": "main" })));
//! assert!(scene.ok);
//!
//! let entity = session.apply(&ToolRequest::new(
//!     "add_entity",
//!     json!({ "id": "car-1", "components": [{ "kind": "Transform", "data": {} }] }),
//! ));
//! assert!(entity.ok);
//!
//! assert!(session.validate().is_valid());
//! ```

use arcana_project::terrain::{TerrainEditRecipe, TerrainLayout, TerrainRef};
use arcana_project::{
    validate_scene, AssetId, Component, Entity, EntityId, Manifest, ProjectId, Report, Scene,
    Version,
};
use serde::{Deserialize, Serialize};

/// Tool name: create the project manifest.
pub const TOOL_CREATE_PROJECT: &str = "create_project";
/// Tool name: (re)set the current scene.
pub const TOOL_SET_SCENE: &str = "set_scene";
/// Tool name: add an entity to the current scene.
pub const TOOL_ADD_ENTITY: &str = "add_entity";
/// Tool name: add a component to an existing entity.
pub const TOOL_ADD_COMPONENT: &str = "add_component";
/// Tool name: register an imported asset.
pub const TOOL_IMPORT_ASSET: &str = "import_asset";
/// Tool name: forward a request to the inference provider.
pub const TOOL_ASK_INFERENCE: &str = "ask_inference";
/// Tool name: inspect the project schema the bridge supports.
pub const TOOL_SCHEMA: &str = "schema";

/// The full list of project/scene/asset tool names this bridge understands.
///
/// This is the historical tool list; for the complete dispatch surface of
/// [`BridgeSession::apply`] (including [`TOOL_SCHEMA`]) see [`ALL_TOOLS`].
pub const KNOWN_TOOLS: &[&str] = &[
    TOOL_CREATE_PROJECT,
    TOOL_SET_SCENE,
    TOOL_ADD_ENTITY,
    TOOL_ADD_COMPONENT,
    TOOL_IMPORT_ASSET,
    TOOL_ASK_INFERENCE,
];

/// Every tool name [`BridgeSession::apply`] dispatches, including [`TOOL_SCHEMA`].
pub const ALL_TOOLS: &[&str] = &[
    TOOL_CREATE_PROJECT,
    TOOL_SET_SCENE,
    TOOL_ADD_ENTITY,
    TOOL_ADD_COMPONENT,
    TOOL_IMPORT_ASSET,
    TOOL_ASK_INFERENCE,
    TOOL_SCHEMA,
];

/// A single tool invocation: a tool name plus free-form JSON arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolRequest {
    /// The tool to invoke (see [`KNOWN_TOOLS`]).
    pub tool: String,
    /// Tool-specific arguments. Defaults to `null` when omitted.
    #[serde(default)]
    pub args: serde_json::Value,
}

impl ToolRequest {
    /// Build a request invoking `tool` with `args`.
    pub fn new(tool: impl Into<String>, args: serde_json::Value) -> Self {
        Self {
            tool: tool.into(),
            args,
        }
    }
}

/// The result of applying a [`ToolRequest`].
///
/// `ok` indicates success; `message` carries a human-readable note (an error
/// description when `ok` is false); `data` carries any structured payload
/// (for example the serialized scene or a validation report).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolResponse {
    /// Whether the tool applied successfully.
    pub ok: bool,
    /// Human-readable note; an error message when `ok` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Structured payload, when the tool produces one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl ToolResponse {
    /// A successful response with no message or payload.
    pub fn ok() -> Self {
        Self {
            ok: true,
            message: None,
            data: None,
        }
    }

    /// A successful response carrying a `message`.
    pub fn ok_msg(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: Some(message.into()),
            data: None,
        }
    }

    /// A successful response carrying a `message` and structured `data`.
    pub fn ok_with(message: impl Into<String>, data: serde_json::Value) -> Self {
        Self {
            ok: true,
            message: Some(message.into()),
            data: Some(data),
        }
    }

    /// A failed response carrying an error `message`.
    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(message.into()),
            data: None,
        }
    }
}

/// One typed change inside a [`ChangeProposal`].
///
/// Changes are serialized with an internally tagged `"type"` field using
/// camelCase variant names (`"addEntity"`, `"setComponent"`,
/// `"removeComponent"`, `"removeEntity"`, `"setTerrain"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Change {
    /// Add a new entity to the current scene. The entity id must not already
    /// exist in the scene the proposal is validated against.
    AddEntity {
        /// The full entity to add, including its components.
        entity: Entity,
    },
    /// Set (add or replace) a component on an existing entity. If the entity
    /// already has a component of the same `kind`, its data is replaced;
    /// otherwise the component is appended.
    SetComponent {
        /// The target entity's stable id. Must exist in the scene.
        entity: EntityId,
        /// The component to set.
        component: Component,
    },
    /// Remove an existing component from an existing entity.
    RemoveComponent {
        /// The target entity's stable id. Must exist in the scene.
        entity: EntityId,
        /// The exact kind of an existing component on the entity.
        kind: String,
    },
    /// Remove an entity from the scene. The entity id must exist.
    RemoveEntity {
        /// The id of the entity to remove.
        entity: EntityId,
    },
    /// Set the singleton terrain to the output of a validated bake recipe.
    SetTerrain {
        layout: TerrainLayout,
        recipe: TerrainEditRecipe,
        origin: [f32; 3],
    },
    /// Remove the singleton terrain, leaving other scene entities unchanged.
    RemoveTerrain,
    /// Generate a model whose bytes are managed by the project host.
    GenerateModel { asset_id: String, source: String },
}

/// A typed, reviewable change proposal made against a specific session revision.
///
/// MAGE obtains proposals by inspecting the schema (see
/// [`BridgeSession::inspect_schema`]); each proposal records the
/// [`BridgeSession::revision`] it was authored against so the session can
/// reject it as stale if the scene changed underneath it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeProposal {
    /// Caller-chosen identifier for the proposal (used in errors and previews).
    pub id: String,
    /// The session revision this proposal was authored against. Applying it
    /// requires the session to still be at this revision; an older base
    /// revision makes the proposal stale.
    pub base_revision: u64,
    /// The ordered changes to apply.
    pub changes: Vec<Change>,
}

impl ChangeProposal {
    /// Terrain and content authoring must be explicitly approved.
    pub fn requires_explicit_approval(&self) -> bool {
        self.changes.iter().any(|change| match change {
            Change::SetTerrain { .. } | Change::RemoveTerrain | Change::GenerateModel { .. } => {
                true
            }
            Change::AddEntity { entity } => entity
                .components
                .iter()
                .any(|component| component.kind == arcana_project::ContentModel::KIND),
            Change::SetComponent { component, .. } => {
                component.kind == arcana_project::ContentModel::KIND
            }
            _ => false,
        })
    }
}

impl ChangeProposal {
    /// Build a proposal for `changes` against revision `base_revision`.
    pub fn new(id: impl Into<String>, base_revision: u64, changes: Vec<Change>) -> Self {
        Self {
            id: id.into(),
            base_revision,
            changes,
        }
    }
}

/// A preview of what applying a [`ChangeProposal`] would change.
///
/// Produced by [`BridgeSession::propose_change`] (without applying) and by
/// [`BridgeSession::apply_proposal`] (after applying). The `added_*`,
/// `removed_*` and `modified_*` lists are derived by diffing the scene before
/// and after the proposal's changes; entity lists hold entity ids, component
/// lists hold `"entityId.componentKind"` strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposalPreview {
    /// The proposal's id.
    pub proposal_id: String,
    /// The revision the proposal was authored against.
    pub base_revision: u64,
    /// The session revision at the time the preview was produced.
    pub current_revision: u64,
    /// `true` when `base_revision` is older than `current_revision`, i.e.
    /// applying this proposal now would be rejected as stale.
    pub stale: bool,
    /// Ids of entities the proposal would add.
    pub added_entities: Vec<String>,
    /// Ids of entities the proposal would remove.
    pub removed_entities: Vec<String>,
    /// `"entityId.componentKind"` for components added to surviving entities.
    pub added_components: Vec<String>,
    /// `"entityId.componentKind"` for components removed from surviving entities.
    #[serde(default)]
    pub removed_components: Vec<String>,
    /// `"entityId.componentKind"` for components whose data would change on
    /// surviving entities.
    pub modified_components: Vec<String>,
    /// A human-readable one-line summary of the changes (or "no changes").
    pub summary: String,
}

/// Errors that can occur while applying a tool request.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// The requested tool name is not one of [`KNOWN_TOOLS`].
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    /// The tool's arguments could not be parsed.
    #[error("invalid arguments for {tool}: {reason}")]
    InvalidArgs { tool: String, reason: String },
    /// A [`ChangeProposal`] was made against an older session revision than the
    /// one the session is currently at, so applying it could clobber newer edits.
    #[error(
        "stale proposal {id:?}: made against revision {base}, session is at revision {current}"
    )]
    StaleProposal { id: String, base: u64, current: u64 },
    /// A [`ChangeProposal`] is well-formed but does not fit the current state
    /// (e.g. setting a component on an entity that does not exist).
    #[error("invalid proposal: {reason}")]
    InvalidProposal { reason: String },
    /// [`BridgeSession::undo_last`] was called with an empty undo stack.
    #[error("nothing to undo")]
    NothingToUndo,
    /// A general bridge failure.
    #[error("{0}")]
    Other(String),
}

/// Parse `args` into the concrete argument type for `tool`.
fn parse_args<T: serde::de::DeserializeOwned>(
    tool: &str,
    args: &serde_json::Value,
) -> Result<T, BridgeError> {
    serde_json::from_value(args.clone()).map_err(|e| BridgeError::InvalidArgs {
        tool: tool.to_string(),
        reason: e.to_string(),
    })
}

// ---------------------------------------------------------------------------
// Argument shapes
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct CreateProjectArgs {
    project: String,
    #[serde(default)]
    entry_scene: Option<String>,
}

#[derive(Deserialize)]
struct SetSceneArgs {
    name: String,
}

#[derive(Deserialize)]
struct AddEntityArgs {
    id: String,
    #[serde(default)]
    prefab: Option<String>,
    #[serde(default)]
    components: Vec<ComponentArg>,
}

#[derive(Deserialize, Clone)]
struct ComponentArg {
    kind: String,
    #[serde(default)]
    data: serde_json::Value,
}

impl From<ComponentArg> for Component {
    fn from(arg: ComponentArg) -> Self {
        Component {
            kind: arg.kind,
            data: arg.data,
        }
    }
}

#[derive(Deserialize)]
struct AddComponentArgs {
    entity: String,
    kind: String,
    #[serde(default)]
    data: serde_json::Value,
}

#[derive(Deserialize)]
struct ImportAssetArgs {
    id: String,
}

// ---------------------------------------------------------------------------
// BridgeSession
// ---------------------------------------------------------------------------

/// An in-memory project assembly session.
///
/// A session starts empty. Apply [`ToolRequest`]s with [`BridgeSession::apply`]
/// to build up a [`Manifest`] and [`Scene`]; query the result with the
/// accessors, validate with [`BridgeSession::validate`], and serialize the
/// current scene with [`BridgeSession::current_scene_json`].
///
/// Sessions also support a proposal workflow: inspect the supported schema
/// with [`BridgeSession::inspect_schema`], build a [`ChangeProposal`] against
/// the session's current [`BridgeSession::revision`], preview it without
/// applying with [`BridgeSession::propose_change`], then
/// [`BridgeSession::apply_proposal`] (or revert it with
/// [`BridgeSession::undo_last`]). Proposals whose base revision is older than
/// the session's current revision are rejected as stale.
#[derive(Debug, Default)]
pub struct BridgeSession {
    manifest: Option<Manifest>,
    scene: Option<Scene>,
    assets: Vec<AssetId>,
    inference_requests: Vec<serde_json::Value>,
    /// The session's change counter. Every successful mutating tool request and every
    /// successful [`BridgeSession::apply_proposal`] /
    /// [`BridgeSession::undo_last`] bumps it by one; failed calls do not
    /// mutate the session and do not bump it.
    revision: u64,
    /// Undo stack: one entry per applied proposal, pairing the proposal id
    /// with a full snapshot of the scene as it was *before* that proposal
    /// was applied. [`BridgeSession::undo_last`] restores the most recent
    /// entry; snapshots are stored rather than inverse changes because
    /// scenes are small and full snapshots keep undo exact.
    undo_stack: Vec<(String, Scene)>,
}

impl BridgeSession {
    /// Create an empty session (no manifest, no scene, no assets).
    pub fn new() -> Self {
        Self::default()
    }

    /// The session's current change counter. Every successful mutation bumps
    /// it by one; it starts at `0` for a fresh session and is monotonically
    /// non-decreasing (undo bumps it too, so proposals can never become
    /// "fresh" again after an undo).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Keep revisions unique when loading a different scene into the same editor.
    pub fn advance_past(&mut self, previous: u64) {
        self.revision = self.revision.max(previous.saturating_add(1));
    }

    /// The number of applied proposals currently on the undo stack.
    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// Apply a tool request, mutating the session and returning a
    /// [`ToolResponse`. Unknown tools and bad arguments produce an error
    /// response rather than a panic.
    pub fn apply(&mut self, request: &ToolRequest) -> ToolResponse {
        match self.try_apply(request) {
            Ok(response) => response,
            Err(error) => ToolResponse::err(error.to_string()),
        }
    }

    /// Like [`BridgeSession::apply`], but surfaces failures as a
    /// [`BridgeError`] instead of folding them into the response.
    ///
    /// Successful mutations bump the session revision by one. Direct scene edits
    /// invalidate proposal snapshots so undo cannot overwrite later edits.
    pub fn try_apply(&mut self, request: &ToolRequest) -> Result<ToolResponse, BridgeError> {
        let response = match request.tool.as_str() {
            TOOL_CREATE_PROJECT => self.create_project(request),
            TOOL_SET_SCENE => self.set_scene(request),
            TOOL_ADD_ENTITY => self.add_entity(request),
            TOOL_ADD_COMPONENT => self.add_component(request),
            TOOL_IMPORT_ASSET => self.import_asset(request),
            TOOL_ASK_INFERENCE => self.ask_inference(request),
            TOOL_SCHEMA => return Ok(ToolResponse::ok_with(TOOL_SCHEMA, self.inspect_schema())),
            other => Err(BridgeError::UnknownTool(other.to_string())),
        };
        response.inspect(|_response| {
            if matches!(
                request.tool.as_str(),
                TOOL_SET_SCENE | TOOL_ADD_ENTITY | TOOL_ADD_COMPONENT
            ) {
                self.undo_stack.clear();
            }
            self.revision += 1;
        })
    }

    fn create_project(&mut self, request: &ToolRequest) -> Result<ToolResponse, BridgeError> {
        let args: CreateProjectArgs = parse_args(TOOL_CREATE_PROJECT, &request.args)?;
        let project_id = ProjectId(args.project.clone());
        project_id
            .validate()
            .map_err(|e| BridgeError::Other(e.to_string()))?;

        let manifest = Manifest {
            project: project_id,
            format: Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
            engine: Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
            entry_scene: args
                .entry_scene
                .unwrap_or_else(|| "scenes/main.scene.json".to_string()),
            bevy: None,
            license: None,
        };
        self.manifest = Some(manifest);
        Ok(ToolResponse::ok_msg(format!(
            "created project {:?}",
            args.project
        )))
    }

    fn set_scene(&mut self, request: &ToolRequest) -> Result<ToolResponse, BridgeError> {
        let args: SetSceneArgs = parse_args(TOOL_SET_SCENE, &request.args)?;
        let name = args.name.trim();
        if name.is_empty() {
            return Err(BridgeError::Other(
                "scene name must not be empty".to_string(),
            ));
        }
        self.scene = Some(Scene {
            name: name.to_string(),
            entities: Vec::new(),
        });
        Ok(ToolResponse::ok_msg(format!("set scene {:?}", name)))
    }

    fn add_entity(&mut self, request: &ToolRequest) -> Result<ToolResponse, BridgeError> {
        let scene = self
            .scene
            .as_mut()
            .ok_or_else(|| BridgeError::Other("no scene; call set_scene first".to_string()))?;
        let args: AddEntityArgs = parse_args(TOOL_ADD_ENTITY, &request.args)?;

        let id = EntityId(args.id.clone());

        let entity = Entity {
            id,
            prefab: args.prefab,
            components: args.components.into_iter().map(Component::from).collect(),
        };
        scene.entities.push(entity);
        Ok(ToolResponse::ok_msg(format!("added entity {:?}", args.id)))
    }

    fn add_component(&mut self, request: &ToolRequest) -> Result<ToolResponse, BridgeError> {
        let scene = self
            .scene
            .as_mut()
            .ok_or_else(|| BridgeError::Other("no scene; call set_scene first".to_string()))?;
        let args: AddComponentArgs = parse_args(TOOL_ADD_COMPONENT, &request.args)?;

        let entity = scene
            .entities
            .iter_mut()
            .find(|e| e.id.0 == args.entity)
            .ok_or_else(|| BridgeError::Other(format!("no entity {:?}", args.entity)))?;
        let message = format!(
            "added component {:?} to entity {:?}",
            args.kind, args.entity
        );
        entity.components.push(Component {
            kind: args.kind,
            data: args.data,
        });
        Ok(ToolResponse::ok_msg(message))
    }

    fn import_asset(&mut self, request: &ToolRequest) -> Result<ToolResponse, BridgeError> {
        let args: ImportAssetArgs = parse_args(TOOL_IMPORT_ASSET, &request.args)?;
        let asset_id = AssetId(args.id.clone());
        self.assets.push(asset_id);
        Ok(ToolResponse::ok_msg(format!(
            "imported asset {:?}",
            args.id
        )))
    }

    fn ask_inference(&mut self, request: &ToolRequest) -> Result<ToolResponse, BridgeError> {
        // The bridge does not own an inference provider; it records the request
        // so the host can forward it later. Echo the args back as the payload.
        self.inference_requests.push(request.args.clone());
        Ok(ToolResponse::ok_with(
            "recorded inference request",
            request.args.clone(),
        ))
    }

    // ------------------------------------------------------------------
    // Proposal workflow: schema inspection, preview, apply, undo, staleness
    // ------------------------------------------------------------------

    /// Describe the project schema this bridge supports as structured JSON.
    ///
    /// The description includes the session's current revision, every
    /// dispatchable tool with its argument shapes, the scene/entity/component
    /// data model, and the [`Change`] variants a [`ChangeProposal`] may
    /// carry, so MAGE can inspect before proposing changes.
    pub fn inspect_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "revision": self.revision,
            "tools": [
                {
                    "name": TOOL_CREATE_PROJECT,
                    "args": {
                        "project": "string (required, valid project id)",
                        "entry_scene": "string (optional)",
                    },
                },
                {
                    "name": TOOL_SET_SCENE,
                    "args": { "name": "string (required)" },
                },
                {
                    "name": TOOL_ADD_ENTITY,
                    "args": {
                        "id": "string (required)",
                        "prefab": "string (optional)",
                        "components": "array of {kind: string, data: any} (optional)",
                    },
                },
                {
                    "name": TOOL_ADD_COMPONENT,
                    "args": {
                        "entity": "string (required)",
                        "kind": "string (required)",
                        "data": "any (optional)",
                    },
                },
                {
                    "name": TOOL_IMPORT_ASSET,
                    "args": { "id": "string (required)" },
                },
                {
                    "name": TOOL_ASK_INFERENCE,
                    "args": { "prompt": "any (free-form, recorded and echoed)" },
                },
                {
                    "name": TOOL_SCHEMA,
                    "args": {},
                },
            ],
            "data_model": {
                "scene": {
                    "name": "string",
                    "entities": "array of entity",
                },
                "entity": {
                    "id": "stable string id, unique within the scene",
                    "prefab": "string or null",
                    "components": "array of component",
                },
                "component": {
                    "kind": "string (any kind; kinds must be unique per entity)",
                    "data": "any JSON value",
                },
            },
            "change_proposal": {
                "format": {
                    "id": "string (caller-chosen)",
                    "base_revision": "integer (session revision the proposal was authored against)",
                    "changes": "array of change, applied in order",
                },
                "changes": [
                    { "type": "addEntity", "entity": "entity" },
                    { "type": "setComponent", "entity": "entity id", "component": "component" },
                    { "type": "removeComponent", "entity": "entity id", "kind": "component kind" },
                    { "type": "removeEntity", "entity": "entity id" },
                    {
                        "type": "setTerrain",
                        "layout": {
                            "version": "u16",
                            "cells_x": "u16",
                            "cells_z": "u16",
                            "chunk_cells": "u16",
                            "spacing_mm": "u32",
                        },
                        "recipe": {
                            "version": "u16",
                            "source": "object tagged with kind: generated, heightmap, or baked",
                            "operations": "ordered array of objects tagged with kind: sculpt, smooth, flatten, stamp, paint, mask, scatter, erode, spline, or sculpt_delta",
                        },
                        "origin": "[x, y, z] (three finite world coordinates in metres)",
                        "example": {
                            "type": "setTerrain",
                            "layout": {
                                "version": arcana_project::terrain::TERRAIN_VERSION,
                                "cells_x": 32,
                                "cells_z": 32,
                                "chunk_cells": 16,
                                "spacing_mm": 1000,
                            },
                            "recipe": {
                                "version": arcana_project::terrain::TERRAIN_EDIT_VERSION,
                                "source": {
                                    "kind": "generated",
                                    "recipe": {
                                        "version": arcana_project::terrain::TERRAIN_VERSION,
                                        "seed": 0,
                                        "base_mm": 0,
                                        "shape": { "kind": "flat" },
                                    },
                                },
                                "operations": [],
                            },
                            "origin": [0.0, 0.0, 0.0],
                        },
                    },
                ],
                "rules": [
                    "addEntity: the entity id must not already exist in the scene",
                    "setComponent: the entity id must exist; an existing component of the same kind is replaced",
                    "removeComponent: the entity id and a component of the given kind on it must exist",
                    "removeEntity: the entity id must exist",
                    "setTerrain: validates the typed layout and recipe, computes the baked terrain path, and requires explicit approval",
                    "terrain is reserved; generic entity/component changes cannot edit Terrain or arcana-terrain",
                    "applying requires base_revision to equal the session revision, else the proposal is stale",
                ],
            },
        })
    }

    /// Validate a [`ChangeProposal`] against the current state without
    /// applying it, and describe what applying it would change.
    ///
    /// The proposal is rejected with [`BridgeError::InvalidProposal`] when a
    /// change does not fit the current scene (e.g. setting a component on a
    /// missing entity or adding an entity whose id already exists) or when no
    /// scene has been set. The returned [`ProposalPreview`] does not mutate
    /// the session; if the proposal's `base_revision` is older than
    /// [`BridgeSession::revision`], the preview is flagged `stale` and
    /// [`BridgeSession::apply_proposal`] would reject it.
    pub fn propose_change(&self, proposal: ChangeProposal) -> Result<ProposalPreview, BridgeError> {
        let before = self.scene_for_proposals()?;
        let after = Self::simulate_changes(before, &proposal.changes)?;
        Ok(Self::build_preview(
            &proposal,
            before,
            &after,
            self.revision,
        ))
    }

    /// Simulate a proposal against the current scene without changing the revision.
    /// Hosts can validate project-specific references and policy before committing.
    pub fn candidate_scene(&self, proposal: &ChangeProposal) -> Result<Scene, BridgeError> {
        self.check_proposal_revision(proposal)?;
        Self::simulate_changes(self.scene_for_proposals()?, &proposal.changes)
    }

    fn check_proposal_revision(&self, proposal: &ChangeProposal) -> Result<(), BridgeError> {
        if proposal.base_revision < self.revision {
            return Err(BridgeError::StaleProposal {
                id: proposal.id.clone(),
                base: proposal.base_revision,
                current: self.revision,
            });
        }
        if proposal.base_revision > self.revision {
            return Err(BridgeError::InvalidProposal {
                reason: format!(
                    "base revision {} is ahead of the session revision {}",
                    proposal.base_revision, self.revision
                ),
            });
        }
        Ok(())
    }

    /// Apply a [`ChangeProposal`] to the session, mutating it and bumping the
    /// revision; returns a [`ProposalPreview`] of what changed.
    ///
    /// A proposal whose `base_revision` is older than the session's current
    /// revision is rejected with [`BridgeError::StaleProposal`] and leaves the
    /// state unchanged; a base revision *ahead* of the session is rejected as
    /// an [`BridgeError::InvalidProposal`]. On success the prior scene is
    /// pushed onto the undo stack, so [`BridgeSession::undo_last`] can restore
    /// it exactly. The revision is still bumped by an undo, keeping staleness
    /// detection sound.
    pub fn apply_proposal(
        &mut self,
        proposal: ChangeProposal,
    ) -> Result<ProposalPreview, BridgeError> {
        if proposal
            .changes
            .iter()
            .any(|change| matches!(change, Change::GenerateModel { .. }))
        {
            return Err(BridgeError::InvalidProposal {
                reason: "model generation requires a project host".into(),
            });
        }
        self.apply_project_proposal(proposal)
    }

    /// Commit a proposal after the project host has installed its generated assets.
    pub fn apply_project_proposal(
        &mut self,
        proposal: ChangeProposal,
    ) -> Result<ProposalPreview, BridgeError> {
        // Validate against the current state first: the changes are simulated
        // on a clone, so an invalid proposal leaves the session untouched.
        let after = self.candidate_scene(&proposal)?;
        let before = self.scene_for_proposals()?.clone();
        let preview = Self::build_preview(&proposal, &before, &after, self.revision);

        let scene = self
            .scene
            .as_mut()
            .ok_or_else(|| BridgeError::InvalidProposal {
                reason: "no scene set".to_string(),
            })?;
        self.undo_stack.push((proposal.id.clone(), before));
        *scene = after;
        self.revision += 1;
        Ok(preview)
    }

    /// Revert the most recent applied proposal, restoring the scene snapshot
    /// taken before it was applied.
    ///
    /// Returns [`BridgeError::NothingToUndo`] when the undo stack is empty.
    /// The revision is bumped so that proposals authored before the undo stay
    /// stale.
    pub fn undo_last(&mut self) -> Result<ToolResponse, BridgeError> {
        let (proposal_id, scene) = self.undo_stack.pop().ok_or(BridgeError::NothingToUndo)?;
        self.scene = Some(scene);
        self.revision += 1;
        Ok(ToolResponse::ok_msg(format!(
            "undid proposal {proposal_id:?}"
        )))
    }

    /// Borrow the current scene, or reject with an invalid-proposal error when
    /// no scene has been set.
    fn scene_for_proposals(&self) -> Result<&Scene, BridgeError> {
        self.scene
            .as_ref()
            .ok_or_else(|| BridgeError::InvalidProposal {
                reason: "no scene set; apply set_scene first".to_string(),
            })
    }

    /// Apply `changes` to a clone of `scene`, returning the result without
    /// touching the caller's scene. Errors describe the first change that does
    /// not fit.
    /// Evaluate an ordered change batch against an immutable scene snapshot.
    /// The caller is responsible for revision checks and project validation.
    pub fn simulate_changes(scene: &Scene, changes: &[Change]) -> Result<Scene, BridgeError> {
        const TERRAIN_KIND: &str = "Terrain";
        const TERRAIN_ENTITY_ID: &str = "arcana-terrain";
        let terrain_edit_error = || BridgeError::InvalidProposal {
            reason: "terrain can only be edited through setTerrain".to_string(),
        };
        let mut working = scene.clone();
        for change in changes {
            match change {
                Change::GenerateModel { .. } => {}
                Change::AddEntity { entity } => {
                    if entity.id.0 == TERRAIN_ENTITY_ID
                        || entity.components.iter().any(|c| c.kind == TERRAIN_KIND)
                    {
                        return Err(terrain_edit_error());
                    }
                    if working.entities.iter().any(|e| e.id == entity.id) {
                        return Err(BridgeError::InvalidProposal {
                            reason: format!("entity '{}' already exists", entity.id.0),
                        });
                    }
                    working.entities.push(entity.clone());
                }
                Change::SetComponent { entity, component } => {
                    if entity.0 == TERRAIN_ENTITY_ID || component.kind == TERRAIN_KIND {
                        return Err(terrain_edit_error());
                    }
                    let target = working
                        .entities
                        .iter_mut()
                        .find(|e| &e.id == entity)
                        .ok_or_else(|| BridgeError::InvalidProposal {
                            reason: format!("entity '{}' not found", entity.0),
                        })?;
                    match target
                        .components
                        .iter_mut()
                        .find(|c| c.kind == component.kind)
                    {
                        Some(existing) => existing.data = component.data.clone(),
                        None => target.components.push(component.clone()),
                    }
                }
                Change::RemoveComponent { entity, kind } => {
                    if entity.0 == TERRAIN_ENTITY_ID || kind == TERRAIN_KIND {
                        return Err(terrain_edit_error());
                    }
                    let target = working
                        .entities
                        .iter_mut()
                        .find(|e| &e.id == entity)
                        .ok_or_else(|| BridgeError::InvalidProposal {
                            reason: format!("entity '{}' not found", entity.0),
                        })?;
                    let index = target
                        .components
                        .iter()
                        .position(|c| &c.kind == kind)
                        .ok_or_else(|| BridgeError::InvalidProposal {
                            reason: format!(
                                "component '{kind}' not found on entity '{}'",
                                entity.0
                            ),
                        })?;
                    target.components.remove(index);
                }
                Change::RemoveEntity { entity } => {
                    if entity.0 == TERRAIN_ENTITY_ID {
                        return Err(terrain_edit_error());
                    }
                    let index = working
                        .entities
                        .iter()
                        .position(|e| &e.id == entity)
                        .ok_or_else(|| BridgeError::InvalidProposal {
                            reason: format!("entity '{}' not found", entity.0),
                        })?;
                    if working.entities[index]
                        .components
                        .iter()
                        .any(|c| c.kind == TERRAIN_KIND)
                    {
                        return Err(terrain_edit_error());
                    }
                    working.entities.remove(index);
                }
                Change::SetTerrain {
                    layout,
                    recipe,
                    origin,
                } => {
                    arcana_project::terrain_path(*layout, recipe)
                        .and_then(|path| {
                            working.set_terrain(Some(TerrainRef {
                                path,
                                origin: *origin,
                            }))
                        })
                        .map_err(|err| BridgeError::InvalidProposal {
                            reason: err.to_string(),
                        })?;
                }
                Change::RemoveTerrain => {
                    working
                        .set_terrain(None)
                        .map_err(|err| BridgeError::InvalidProposal {
                            reason: err.to_string(),
                        })?;
                }
            }
        }
        Ok(working)
    }

    /// Build a [`ProposalPreview`] by diffing `before` and `after`.
    fn build_preview(
        proposal: &ChangeProposal,
        before: &Scene,
        after: &Scene,
        current_revision: u64,
    ) -> ProposalPreview {
        let added_entities: Vec<String> = after
            .entities
            .iter()
            .filter(|e| !before.entities.iter().any(|b| b.id == e.id))
            .map(|e| e.id.0.clone())
            .collect();
        let removed_entities: Vec<String> = before
            .entities
            .iter()
            .filter(|e| !after.entities.iter().any(|a| a.id == e.id))
            .map(|e| e.id.0.clone())
            .collect();
        let mut added_components: Vec<String> = Vec::new();
        let mut removed_components: Vec<String> = Vec::new();
        let mut modified_components: Vec<String> = Vec::new();
        for entity in &after.entities {
            let Some(before_entity) = before.entities.iter().find(|b| b.id == entity.id) else {
                continue;
            };
            for component in &before_entity.components {
                if !entity.components.iter().any(|c| c.kind == component.kind) {
                    removed_components.push(format!("{}.{}", entity.id.0, component.kind));
                }
            }
            for component in &entity.components {
                match before_entity
                    .components
                    .iter()
                    .find(|c| c.kind == component.kind)
                {
                    None => added_components.push(format!("{}.{}", entity.id.0, component.kind)),
                    Some(existing) if existing.data != component.data => {
                        modified_components.push(format!("{}.{}", entity.id.0, component.kind))
                    }
                    _ => {}
                }
            }
        }

        let mut parts: Vec<String> = Vec::new();
        if !added_entities.is_empty() {
            parts.push(format!("add entity {}", added_entities.join(", ")));
        }
        if !removed_entities.is_empty() {
            parts.push(format!("remove entity {}", removed_entities.join(", ")));
        }
        if !added_components.is_empty() {
            parts.push(format!("add component {}", added_components.join(", ")));
        }
        if !removed_components.is_empty() {
            parts.push(format!(
                "remove component {}",
                removed_components.join(", ")
            ));
        }
        if !modified_components.is_empty() {
            parts.push(format!(
                "modify component {}",
                modified_components.join(", ")
            ));
        }
        let summary = if parts.is_empty() {
            "no changes".to_string()
        } else {
            format!("proposal {}: {}", proposal.id, parts.join("; "))
        };

        ProposalPreview {
            proposal_id: proposal.id.clone(),
            base_revision: proposal.base_revision,
            current_revision,
            stale: proposal.base_revision < current_revision,
            added_entities,
            removed_entities,
            added_components,
            removed_components,
            modified_components,
            summary,
        }
    }

    /// Validate the current scene via [`arcana_project::validate_scene`].
    ///
    /// If no scene has been set, the returned report contains a single issue
    /// noting that.
    pub fn validate(&self) -> Report {
        match &self.scene {
            Some(scene) => validate_scene(scene),
            None => {
                let mut report = Report::default();
                report.push(None, "no scene set");
                report
            }
        }
    }

    /// The current manifest, if `create_project` has been applied.
    pub fn manifest(&self) -> Option<&Manifest> {
        self.manifest.as_ref()
    }

    /// The current scene, if `set_scene` has been applied.
    pub fn scene(&self) -> Option<&Scene> {
        self.scene.as_ref()
    }

    /// Assets registered via `import_asset`.
    pub fn assets(&self) -> &[AssetId] {
        &self.assets
    }

    /// Inference requests recorded via `ask_inference`, in order.
    pub fn inference_requests(&self) -> &[serde_json::Value] {
        &self.inference_requests
    }

    /// Serialize the current scene to the canonical scene JSON shape
    /// `{name, entities:[{id, prefab, components:[{kind, data}]}]}`.
    ///
    /// Returns `null` when no scene has been set.
    pub fn current_scene_json(&self) -> serde_json::Value {
        match &self.scene {
            Some(scene) => scene_to_json(scene),
            None => serde_json::Value::Null,
        }
    }
}

/// Serialize a [`Scene`] to the canonical scene JSON shape
/// `{name, entities:[{id, prefab, components:[{kind, data}]}]}`.
pub fn scene_to_json(scene: &Scene) -> serde_json::Value {
    serde_json::json!({
        "name": scene.name,
        "entities": scene
            .entities
            .iter()
            .map(|entity| serde_json::json!({
                "id": entity.id.0,
                "prefab": entity.prefab,
                "components": entity
                    .components
                    .iter()
                    .map(|component| serde_json::json!({
                        "kind": component.kind,
                        "data": component.data,
                    }))
                    .collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tool_request_roundtrips_through_json() {
        let request = ToolRequest::new(TOOL_SET_SCENE, json!({ "name": "main" }));
        let text = serde_json::to_string(&request).unwrap();
        let back: ToolRequest = serde_json::from_str(&text).unwrap();
        assert_eq!(request, back);
    }

    #[test]
    fn tool_response_omits_empty_fields() {
        let text = serde_json::to_string(&ToolResponse::ok()).unwrap();
        assert_eq!(text, r#"{"ok":true}"#);
    }

    #[test]
    fn create_project_then_set_scene_then_add_entity_validates() {
        let mut session = BridgeSession::new();

        let create = session.apply(&ToolRequest::new(
            TOOL_CREATE_PROJECT,
            json!({ "project": "driving-demo" }),
        ));
        assert!(create.ok, "create_project failed: {:?}", create.message);
        assert!(session.manifest().is_some());

        let scene = session.apply(&ToolRequest::new(TOOL_SET_SCENE, json!({ "name": "main" })));
        assert!(scene.ok, "set_scene failed: {:?}", scene.message);

        let entity = session.apply(&ToolRequest::new(
            TOOL_ADD_ENTITY,
            json!({
                "id": "car-1",
                "prefab": "car",
                "components": [{ "kind": "Transform", "data": { "position": [0.0, 0.0, 0.0] } }]
            }),
        ));
        assert!(entity.ok, "add_entity failed: {:?}", entity.message);

        // Validation passes: named scene, unique ids, entity has a component.
        let report = session.validate();
        assert!(report.is_valid(), "validation issues: {:?}", report.issues);
    }

    #[test]
    fn add_entity_without_components_fails_validation() {
        let mut session = BridgeSession::new();
        session.apply(&ToolRequest::new(TOOL_SET_SCENE, json!({ "name": "main" })));
        session.apply(&ToolRequest::new(TOOL_ADD_ENTITY, json!({ "id": "empty" })));

        let report = session.validate();
        assert!(!report.is_valid());
        assert!(report
            .issues
            .iter()
            .any(|i| i.message.contains("no components")));
    }

    #[test]
    fn add_component_targets_existing_entity() {
        let mut session = BridgeSession::new();
        session.apply(&ToolRequest::new(TOOL_SET_SCENE, json!({ "name": "main" })));
        session.apply(&ToolRequest::new(
            TOOL_ADD_ENTITY,
            json!({ "id": "car-1", "components": [{ "kind": "Transform", "data": {} }] }),
        ));

        let add = session.apply(&ToolRequest::new(
            TOOL_ADD_COMPONENT,
            json!({ "entity": "car-1", "kind": "Mesh", "data": { "mesh": "box" } }),
        ));
        assert!(add.ok, "add_component failed: {:?}", add.message);

        let scene = session.scene().unwrap();
        let entity = scene.entities.iter().find(|e| e.id.0 == "car-1").unwrap();
        assert_eq!(entity.components.len(), 2);
        assert_eq!(entity.components[1].kind, "Mesh");
    }

    #[test]
    fn add_component_to_missing_entity_errors() {
        let mut session = BridgeSession::new();
        session.apply(&ToolRequest::new(TOOL_SET_SCENE, json!({ "name": "main" })));
        let add = session.apply(&ToolRequest::new(
            TOOL_ADD_COMPONENT,
            json!({ "entity": "ghost", "kind": "Mesh", "data": {} }),
        ));
        assert!(!add.ok);
        assert!(add.message.unwrap().contains("ghost"));
    }

    #[test]
    fn scene_tools_require_a_scene() {
        let mut session = BridgeSession::new();
        let entity = session.apply(&ToolRequest::new(TOOL_ADD_ENTITY, json!({ "id": "x" })));
        assert!(!entity.ok);
        assert!(entity.message.unwrap().contains("set_scene"));
    }

    #[test]
    fn unknown_tool_returns_error_response() {
        let mut session = BridgeSession::new();
        let response = session.apply(&ToolRequest::new("fly_to_moon", json!({})));
        assert!(!response.ok);
        assert_eq!(response.message.unwrap(), "unknown tool: fly_to_moon");
    }

    #[test]
    fn invalid_args_return_error_response() {
        let mut session = BridgeSession::new();
        // create_project requires a "project" field.
        let response = session.apply(&ToolRequest::new(TOOL_CREATE_PROJECT, json!({})));
        assert!(!response.ok);
        assert!(response.message.unwrap().contains("invalid arguments"));
    }

    #[test]
    fn create_project_rejects_invalid_id() {
        let mut session = BridgeSession::new();
        let response = session.apply(&ToolRequest::new(
            TOOL_CREATE_PROJECT,
            json!({ "project": "Has Caps" }),
        ));
        assert!(!response.ok);
    }

    #[test]
    fn import_asset_records_asset() {
        let mut session = BridgeSession::new();
        let import = session.apply(&ToolRequest::new(
            TOOL_IMPORT_ASSET,
            json!({ "id": "car-mesh" }),
        ));
        assert!(import.ok);
        assert_eq!(session.assets(), &[AssetId("car-mesh".to_string())]);
    }

    #[test]
    fn ask_inference_records_request_and_echoes_args() {
        let mut session = BridgeSession::new();
        let args = json!({ "prompt": "make a car" });
        let response = session.apply(&ToolRequest::new(TOOL_ASK_INFERENCE, args.clone()));
        assert!(response.ok);
        assert_eq!(response.data, Some(args.clone()));
        assert_eq!(session.inference_requests(), &[args]);
    }

    #[test]
    fn validate_without_scene_reports_issue() {
        let session = BridgeSession::new();
        let report = session.validate();
        assert!(!report.is_valid());
        assert!(report.issues.iter().any(|i| i.message == "no scene set"));
    }

    #[test]
    fn scene_to_json_matches_canonical_shape() {
        let scene = Scene {
            name: "main".to_string(),
            entities: vec![Entity {
                id: EntityId("car-1".to_string()),
                prefab: Some("car".to_string()),
                components: vec![Component {
                    kind: "Transform".to_string(),
                    data: json!({ "position": [0.0, 0.0, 0.0] }),
                }],
            }],
        };

        let expected = json!({
            "name": "main",
            "entities": [
                {
                    "id": "car-1",
                    "prefab": "car",
                    "components": [
                        { "kind": "Transform", "data": { "position": [0.0, 0.0, 0.0] } }
                    ]
                }
            ]
        });
        assert_eq!(scene_to_json(&scene), expected);
    }

    #[test]
    fn current_scene_json_reflects_session_state() {
        let mut session = BridgeSession::new();
        // No scene yet -> null.
        assert_eq!(session.current_scene_json(), serde_json::Value::Null);

        session.apply(&ToolRequest::new(TOOL_SET_SCENE, json!({ "name": "main" })));
        session.apply(&ToolRequest::new(
            TOOL_ADD_ENTITY,
            json!({ "id": "car-1", "components": [{ "kind": "Transform", "data": {} }] }),
        ));

        let expected = json!({
            "name": "main",
            "entities": [
                {
                    "id": "car-1",
                    "prefab": null,
                    "components": [
                        { "kind": "Transform", "data": {} }
                    ]
                }
            ]
        });
        assert_eq!(session.current_scene_json(), expected);
    }

    #[test]
    fn known_tools_lists_all_six() {
        assert_eq!(KNOWN_TOOLS.len(), 6);
        assert!(KNOWN_TOOLS.contains(&TOOL_CREATE_PROJECT));
        assert!(KNOWN_TOOLS.contains(&TOOL_ASK_INFERENCE));
    }

    // ------------------------------------------------------------------
    // Phase 3: schema inspection, proposals, preview, apply/undo, staleness
    // ------------------------------------------------------------------

    /// Helper: a session with scene "main" containing a single entity
    /// "car-1" (prefab "car") carrying a Transform component.
    fn session_with_car() -> BridgeSession {
        let mut session = BridgeSession::new();
        session.apply(&ToolRequest::new(TOOL_SET_SCENE, json!({ "name": "main" })));
        session.apply(&ToolRequest::new(
            TOOL_ADD_ENTITY,
            json!({
                "id": "car-1",
                "prefab": "car",
                "components": [{ "kind": "Transform", "data": { "position": [0.0, 0.0, 0.0] } }]
            }),
        ));
        session
    }

    #[test]
    fn schema_inspection_lists_supported_tools() {
        let mut session = session_with_car();

        let schema = session.inspect_schema();
        // The schema reports the current session revision.
        assert_eq!(schema["revision"], session.revision());

        // Every dispatchable tool (including `schema` itself) is listed with
        // its argument shape.
        let listed_tools: Vec<&str> = schema["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .map(|t| t["name"].as_str().expect("tool name"))
            .collect();
        for tool in ALL_TOOLS {
            assert!(listed_tools.contains(tool), "missing tool {tool}");
        }

        // The change-proposal format and its rules are described too.
        assert!(schema["change_proposal"]["changes"].is_array());
        assert!(schema["change_proposal"]["rules"].is_array());
        assert!(schema["change_proposal"]["changes"]
            .as_array()
            .unwrap()
            .contains(&json!({
                "type": "removeComponent", "entity": "entity id", "kind": "component kind"
            })));

        // The schema is also reachable through the tool dispatch surface.
        let response = session.apply(&ToolRequest::new(TOOL_SCHEMA, json!({})));
        assert!(response.ok);
        let dispatched = response.data.expect("schema data");
        assert_eq!(dispatched["revision"], session.revision());
        assert_eq!(dispatched["tools"], schema["tools"]);
        assert_eq!(dispatched["data_model"], schema["data_model"]);
    }

    fn terrain_change(session: &BridgeSession) -> serde_json::Value {
        session.inspect_schema()["change_proposal"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|change| change["type"] == "setTerrain")
            .expect("schema documents setTerrain")["example"]
            .clone()
    }

    #[test]
    fn terrain_proposal_previews_applies_and_undoes() {
        let mut session = session_with_car();
        let revision = session.revision();
        let scene_before = session.current_scene_json();
        let mut change_json = terrain_change(&session);
        change_json["origin"] = json!([1.0, 2.0, 3.0]);
        let change: Change = serde_json::from_value(change_json.clone()).unwrap();
        assert_eq!(serde_json::to_value(&change).unwrap(), change_json);

        let Change::SetTerrain {
            layout,
            recipe,
            origin,
        } = &change
        else {
            panic!("expected typed terrain change");
        };
        let expected = TerrainRef {
            path: arcana_project::terrain_path(*layout, recipe).unwrap(),
            origin: *origin,
        };
        let proposal = ChangeProposal::new("terrain", revision, vec![change]);
        assert!(proposal.requires_explicit_approval());
        let preview = session.propose_change(proposal.clone()).unwrap();
        assert_eq!(preview.added_entities, ["arcana-terrain"]);
        assert!(preview.added_components.is_empty());
        assert_eq!(session.revision(), revision);
        assert_eq!(session.current_scene_json(), scene_before);
        assert_eq!(
            session
                .candidate_scene(&proposal)
                .unwrap()
                .terrain()
                .unwrap(),
            Some(expected.clone())
        );
        assert_eq!(session.apply_proposal(proposal).unwrap(), preview);
        assert_eq!(session.scene().unwrap().terrain().unwrap(), Some(expected));

        // A second edit modifies the existing singleton; it does not add an entity.
        change_json["recipe"]["source"]["recipe"]["base_mm"] = json!(1000);
        let replacement = ChangeProposal::new(
            "raise-terrain",
            session.revision(),
            vec![serde_json::from_value(change_json).unwrap()],
        );
        let preview = session.propose_change(replacement).unwrap();
        assert!(preview.added_entities.is_empty());
        assert_eq!(preview.modified_components, ["arcana-terrain.Terrain"]);

        session.undo_last().unwrap();
        assert_eq!(session.current_scene_json(), scene_before);
    }

    #[test]
    fn terrain_proposal_rejects_malformed_fields_and_invalid_values() {
        let mut session = session_with_car();
        let change = terrain_change(&session);
        let mut malformed = change.clone();
        malformed["layout"]["cells_x"] = json!("32");
        assert!(serde_json::from_value::<Change>(malformed).is_err());
        let mut malformed = change.clone();
        malformed["recipe"]["source"]["kind"] = json!("unknown");
        assert!(serde_json::from_value::<Change>(malformed).is_err());
        let mut malformed = change.clone();
        malformed["origin"] = json!([0.0, 1.0]);
        assert!(serde_json::from_value::<Change>(malformed).is_err());

        let mut invalid_layout = change.clone();
        invalid_layout["layout"]["spacing_mm"] = json!(0);
        let mut invalid_recipe = change.clone();
        invalid_recipe["recipe"]["source"]["recipe"]["base_mm"] = json!(i32::MAX);
        let mut invalid_origin: Change = serde_json::from_value(change).unwrap();
        if let Change::SetTerrain { origin, .. } = &mut invalid_origin {
            origin[1] = f32::NAN;
        }

        let revision = session.revision();
        let scene_before = session.current_scene_json();
        for change in [
            serde_json::from_value(invalid_layout).unwrap(),
            serde_json::from_value(invalid_recipe).unwrap(),
            invalid_origin,
        ] {
            let proposal = ChangeProposal::new("invalid-terrain", revision, vec![change]);
            assert!(matches!(
                session.propose_change(proposal.clone()),
                Err(BridgeError::InvalidProposal { .. })
            ));
            assert!(matches!(
                session.apply_proposal(proposal),
                Err(BridgeError::InvalidProposal { .. })
            ));
        }
        assert_eq!(session.revision(), revision);
        assert_eq!(session.current_scene_json(), scene_before);
        assert_eq!(session.undo_depth(), 0);
    }

    #[test]
    fn generic_changes_cannot_edit_or_remove_terrain() {
        let mut session = session_with_car();
        // Imported scenes may use an entity ID other than the canonical slot.
        session
            .try_apply(&ToolRequest::new(
                TOOL_ADD_ENTITY,
                json!({
                    "id": "imported-terrain",
                    "components": [{
                        "kind": "Terrain",
                        "data": { "path": "terrain/old.json", "origin": [0.0, 0.0, 0.0] }
                    }],
                }),
            ))
            .unwrap();
        let revision = session.revision();
        let scene_before = session.current_scene_json();
        let terrain = Component {
            kind: "Terrain".to_string(),
            data: json!({}),
        };
        let ordinary = Component {
            kind: "Transform".to_string(),
            data: json!({}),
        };
        let reserved = EntityId("arcana-terrain".to_string());
        let imported = EntityId("imported-terrain".to_string());
        for change in [
            Change::AddEntity {
                entity: Entity {
                    id: EntityId("new-terrain".to_string()),
                    prefab: None,
                    components: vec![terrain.clone()],
                },
            },
            Change::AddEntity {
                entity: Entity {
                    id: reserved.clone(),
                    prefab: None,
                    components: vec![],
                },
            },
            Change::SetComponent {
                entity: EntityId("car-1".to_string()),
                component: terrain,
            },
            Change::SetComponent {
                entity: reserved.clone(),
                component: ordinary,
            },
            Change::RemoveComponent {
                entity: imported.clone(),
                kind: "Terrain".to_string(),
            },
            Change::RemoveComponent {
                entity: reserved.clone(),
                kind: "Transform".to_string(),
            },
            Change::RemoveEntity { entity: imported },
            Change::RemoveEntity { entity: reserved },
        ] {
            let proposal = ChangeProposal::new("terrain-bypass", revision, vec![change]);
            assert!(matches!(
                session.apply_proposal(proposal),
                Err(BridgeError::InvalidProposal { reason }) if reason.contains("setTerrain")
            ));
        }
        assert_eq!(session.revision(), revision);
        assert_eq!(session.current_scene_json(), scene_before);
        assert!(!ChangeProposal::new("ordinary", revision, vec![]).requires_explicit_approval());
    }

    #[test]
    fn change_proposal_preview_before_apply() {
        let session = session_with_car();
        let revision = session.revision();
        let scene_before = session.current_scene_json();

        let proposal = ChangeProposal::new(
            "p1",
            revision,
            vec![
                Change::AddEntity {
                    entity: Entity {
                        id: EntityId("truck-1".to_string()),
                        prefab: None,
                        components: vec![Component {
                            kind: "Transform".to_string(),
                            data: json!({}),
                        }],
                    },
                },
                Change::SetComponent {
                    entity: EntityId("car-1".to_string()),
                    component: Component {
                        kind: "Mesh".to_string(),
                        data: json!({ "asset": "truck.glb" }),
                    },
                },
                Change::SetComponent {
                    entity: EntityId("car-1".to_string()),
                    component: Component {
                        kind: "Transform".to_string(),
                        data: json!({ "position": [1.0, 2.0, 3.0] }),
                    },
                },
            ],
        );

        let preview = session
            .propose_change(proposal.clone())
            .expect("valid preview");
        assert_eq!(preview.proposal_id, "p1");
        assert!(!preview.stale);
        assert_eq!(preview.added_entities, vec!["truck-1".to_string()]);
        assert!(preview.removed_entities.is_empty());
        assert!(preview.added_components.contains(&"car-1.Mesh".to_string()));
        assert!(preview
            .modified_components
            .contains(&"car-1.Transform".to_string()));
        assert!(preview.summary.contains("truck-1"));
        assert!(preview.summary.contains("car-1.Mesh"));

        // Previewing must not mutate the session at all.
        assert_eq!(session.revision(), revision);
        assert_eq!(session.current_scene_json(), scene_before);
        assert_eq!(session.undo_depth(), 0);

        // A proposal JSON round-trip keeps the typed changes intact.
        let text = serde_json::to_string(&proposal).unwrap();
        let back: ChangeProposal = serde_json::from_str(&text).unwrap();
        assert_eq!(back, proposal);
    }

    #[test]
    fn remove_component_previews_applies_and_undoes() {
        let mut session = session_with_car();
        let entity = EntityId("car-1".into());
        let mesh = Component {
            kind: "Mesh".into(),
            data: json!({ "asset": "car.glb" }),
        };
        session
            .apply_proposal(ChangeProposal::new(
                "mesh",
                session.revision(),
                vec![Change::SetComponent {
                    entity: entity.clone(),
                    component: mesh.clone(),
                }],
            ))
            .unwrap();
        let scene_before = session.current_scene_json();
        let revision = session.revision();
        let wire = json!({ "type": "removeComponent", "entity": "car-1", "kind": "Transform" });
        let remove: Change = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&remove).unwrap(), wire);
        let proposal = ChangeProposal::new("remove-transform", revision, vec![remove]);

        let preview = session.propose_change(proposal.clone()).unwrap();
        assert_eq!(preview.removed_components, ["car-1.Transform"]);
        assert_eq!(
            preview.summary,
            "proposal remove-transform: remove component car-1.Transform"
        );
        assert_eq!(session.current_scene_json(), scene_before);
        assert_eq!(session.revision(), revision);
        assert_eq!(session.undo_depth(), 1);

        assert_eq!(session.apply_proposal(proposal).unwrap(), preview);
        let remaining = &session.scene().unwrap().entities[0];
        assert_eq!(remaining.id, entity);
        assert_eq!(remaining.components, [mesh]);
        session.undo_last().unwrap();
        assert_eq!(session.current_scene_json(), scene_before);
    }

    #[test]
    fn removing_a_missing_component_does_not_commit_earlier_changes() {
        let mut session = session_with_car();
        let scene_before = session.current_scene_json();
        let revision = session.revision();
        let remove = Change::RemoveComponent {
            entity: EntityId("car-1".into()),
            kind: "Transform".into(),
        };
        let proposal = ChangeProposal::new("remove-twice", revision, vec![remove.clone(), remove]);
        let check_error = |error| match error {
            BridgeError::InvalidProposal { reason } => {
                assert_eq!(reason, "component 'Transform' not found on entity 'car-1'");
            }
            other => panic!("expected invalid proposal, got {other:?}"),
        };

        check_error(session.propose_change(proposal.clone()).unwrap_err());
        check_error(session.apply_proposal(proposal).unwrap_err());
        assert_eq!(session.current_scene_json(), scene_before);
        assert_eq!(session.revision(), revision);
        assert_eq!(session.undo_depth(), 0);
    }

    #[test]
    fn apply_then_undo_restores_state() {
        let mut session = session_with_car();
        let scene_before = session.current_scene_json();
        let revision = session.revision();

        let proposal = ChangeProposal::new(
            "p1",
            session.revision(),
            vec![Change::AddEntity {
                entity: Entity {
                    id: EntityId("truck-1".to_string()),
                    prefab: None,
                    components: vec![],
                },
            }],
        );

        let preview = session.apply_proposal(proposal).expect("apply succeeds");
        assert_eq!(preview.added_entities, vec!["truck-1".to_string()]);
        assert!(session
            .scene()
            .unwrap()
            .entities
            .iter()
            .any(|e| e.id == EntityId("truck-1".to_string())));
        assert!(session.revision() > revision);
        assert_eq!(session.undo_depth(), 1);

        // Undo restores the exact prior scene.
        let undone = session.undo_last().expect("undo succeeds");
        assert!(undone.ok);
        assert!(undone.message.unwrap().contains("p1"));
        assert_eq!(session.current_scene_json(), scene_before);
        assert_eq!(session.undo_depth(), 0);

        // The undo stack is empty again: a second undo is rejected.
        let err = session.undo_last().expect_err("nothing left to undo");
        assert!(matches!(err, BridgeError::NothingToUndo));
    }

    #[test]
    fn undo_cannot_overwrite_a_replacement_scene() {
        let mut session = session_with_car();
        let proposal = ChangeProposal::new(
            "remove",
            session.revision(),
            vec![Change::RemoveEntity {
                entity: EntityId("car-1".to_string()),
            }],
        );
        session.apply_proposal(proposal).unwrap();
        session
            .try_apply(&ToolRequest::new(TOOL_SET_SCENE, json!({"name": "new"})))
            .unwrap();
        assert!(matches!(
            session.undo_last(),
            Err(BridgeError::NothingToUndo)
        ));
        assert_eq!(session.scene().unwrap().name, "new");
    }

    #[test]
    fn stale_proposal_is_rejected() {
        let mut session = session_with_car();

        // Proposal A is authored against the current revision and applies.
        let base_revision = session.revision();
        let proposal_a = ChangeProposal::new(
            "A",
            base_revision,
            vec![Change::AddEntity {
                entity: Entity {
                    id: EntityId("truck-1".to_string()),
                    prefab: None,
                    components: vec![],
                },
            }],
        );
        session
            .apply_proposal(proposal_a)
            .expect("proposal A applies");
        let scene_after_a = session.current_scene_json();

        // Proposal B was authored against the now-stale base revision.
        let proposal_b = ChangeProposal::new(
            "B",
            base_revision,
            vec![Change::AddEntity {
                entity: Entity {
                    id: EntityId("van-1".to_string()),
                    prefab: None,
                    components: vec![],
                },
            }],
        );
        let revision = session.revision();
        let err = session
            .apply_proposal(proposal_b.clone())
            .expect_err("stale proposal is rejected");
        assert!(matches!(
            err,
            BridgeError::StaleProposal { .. } if err.to_string().contains("stale")
        ));

        // The rejection left the state untouched.
        assert_eq!(session.current_scene_json(), scene_after_a);
        assert_eq!(session.revision(), revision);

        // A preview of the stale proposal reports staleness without error.
        let preview = session.propose_change(proposal_b).expect("preview ok");
        assert!(preview.stale);
        assert_eq!(preview.current_revision, revision);
    }

    #[test]
    fn invalid_proposal_is_rejected() {
        let mut session = session_with_car();

        // Setting a component on a missing entity is invalid.
        let proposal = ChangeProposal::new(
            "ghost",
            session.revision(),
            vec![Change::SetComponent {
                entity: EntityId("ghost".to_string()),
                component: Component {
                    kind: "Mesh".to_string(),
                    data: json!({}),
                },
            }],
        );
        let err = session
            .propose_change(proposal.clone())
            .expect_err("missing entity");
        assert!(matches!(err, BridgeError::InvalidProposal { .. }));
        let err = session
            .apply_proposal(proposal)
            .expect_err("apply also rejects");
        assert!(matches!(err, BridgeError::InvalidProposal { .. }));

        // Adding an entity whose id already exists is invalid too.
        let duplicate = ChangeProposal::new(
            "dup",
            session.revision(),
            vec![Change::AddEntity {
                entity: Entity {
                    id: EntityId("car-1".to_string()),
                    prefab: None,
                    components: vec![],
                },
            }],
        );
        assert!(session.propose_change(duplicate.clone()).is_err());
        assert!(session.apply_proposal(duplicate).is_err());

        // None of the failures changed the session.
        assert_eq!(session.undo_depth(), 0);
        assert_eq!(
            session.scene().unwrap().entities.len(),
            1,
            "state unchanged after invalid proposals"
        );

        // Without a scene, proposals are rejected as well.
        let empty = BridgeSession::new();
        let proposal = ChangeProposal::new("no-scene", 0, vec![]);
        assert!(empty.propose_change(proposal).is_err());
    }
}
