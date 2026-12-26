//! Allowlisted in-process examples. No paths, shell commands or arbitrary scripts.
use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyLab";
pub const DESCRIBE: &str = r#"BevyLab (one per scene): {"id":"hello_world","caption":"A startup system greets you."}. Use the ID from an installed starter and a caption of 1–256 bytes."#;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lab<'a> {
    pub id: &'a str,
    pub caption: &'a str,
}

pub const IDS: &[&str] = &[
    "hello_world", "custom_loop", "empty", "headless", "plugin", "plugin_group", "without_winit",
    "ecs_guide", "change_detection", "callbacks", "component_hooks", "custom_executor",
    "custom_schedule", "extraction", "custom_query_param", "dynamic", "message", "entity_disabling",
    "generic_system", "hierarchy", "immutable_components", "iter_combinations", "one_shot_systems",
    "parallel_query", "relationships", "removal_detection", "run_conditions", "fallible_params",
    "error_handling", "startup_system", "delayed_commands", "system_piping", "state_scoped",
    "system_closure", "system_param", "nondeterministic_system_order", "observers",
    "observer_propagation", "contiguous_query",
    "states", "sub_states", "computed_states", "custom_transitions", "log_diagnostics",
    "custom_diagnostic", "enabling_disabling_diagnostic", "async_compute", "async_channel_pattern",
    "external_source_external_thread", "reflection", "serialization", "custom_attributes",
    "annotations", "dynamic_types", "function_reflection", "generic_reflection", "reflection_types",
    "type_data", "mutation_by_reflection", "auto_register_static", "world_serialization", "bsn",
];

pub fn parse(data: &Value) -> Option<Lab<'_>> {
    let lab = Lab::deserialize(data).ok()?;
    (IDS.contains(&lab.id) && !lab.caption.trim().is_empty() && lab.caption.len() <= 256)
        .then_some(lab)
}

pub fn valid(data: &Value) -> bool {
    parse(data).is_some()
}
