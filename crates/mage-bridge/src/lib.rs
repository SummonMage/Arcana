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

/// The full list of tool names this bridge understands.
pub const KNOWN_TOOLS: &[&str] = &[
    TOOL_CREATE_PROJECT,
    TOOL_SET_SCENE,
    TOOL_ADD_ENTITY,
    TOOL_ADD_COMPONENT,
    TOOL_IMPORT_ASSET,
    TOOL_ASK_INFERENCE,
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

/// Errors that can occur while applying a tool request.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// The requested tool name is not one of [`KNOWN_TOOLS`].
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    /// The tool's arguments could not be parsed.
    #[error("invalid arguments for {tool}: {reason}")]
    InvalidArgs { tool: String, reason: String },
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
#[derive(Debug, Default)]
pub struct BridgeSession {
    manifest: Option<Manifest>,
    scene: Option<Scene>,
    assets: Vec<AssetId>,
    inference_requests: Vec<serde_json::Value>,
}

impl BridgeSession {
    /// Create an empty session (no manifest, no scene, no assets).
    pub fn new() -> Self {
        Self::default()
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
    pub fn try_apply(&mut self, request: &ToolRequest) -> Result<ToolResponse, BridgeError> {
        match request.tool.as_str() {
            TOOL_CREATE_PROJECT => self.create_project(request),
            TOOL_SET_SCENE => self.set_scene(request),
            TOOL_ADD_ENTITY => self.add_entity(request),
            TOOL_ADD_COMPONENT => self.add_component(request),
            TOOL_IMPORT_ASSET => self.import_asset(request),
            TOOL_ASK_INFERENCE => self.ask_inference(request),
            other => Err(BridgeError::UnknownTool(other.to_string())),
        }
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
}
