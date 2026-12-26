pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "relationships" => "Retarget a drone and inspect both reverse links",
        "removal_detection" => "Detect a removed component without despawning its owner",
        "run_conditions" => "Wait two seconds, then press Space or Enter, click or tap.",
        "fallible_params" => "Run Single with zero, one and two matches",
        "error_handling" => "Catch a failed system, repair its input and retry",
        "startup_system" => "Compare Startup and Update across three frames",
        "delayed_commands" => "Advance a scratch clock to a delayed spawn",
        "system_piping" => "Pipe a sensor total into a scaling system",
        "state_scoped" => "Leave the menu and check which entities survive",
        "system_closure" => "Keep a running sequence inside a captured closure",
        "system_param" => "Bundle a query and resource into one custom parameter",
        "nondeterministic_system_order" => "Compare unordered writes with an explicit chain",
        "observers" => "Trigger a global observer and a target-specific observer",
        "observer_propagation" => "Block a hit and bubble excess damage to the parent",
        "contiguous_query" => "Update paired component slices across two tables",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
