pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "relationships" => "Retarget a drone and inspect both reverse links",
        "removal_detection" => "After 2 seconds the marker is removed and the square turns blue. Space: remove / reset.",
        "run_conditions" => "Wait two seconds, then press Space or Enter, click or tap.",
        "fallible_params" => "A: add a ship. R: remove one. The scout tracks only a single enemy.",
        "error_handling" => "Catch a failed system, repair its input and retry",
        "startup_system" => "Compare Startup and Update across three frames",
        "delayed_commands" => "Click a cell to schedule a ripple, or press Space to start at the center.",
        "system_piping" => "Pipe a sensor total into a scaling system",
        "state_scoped" => "Watch entry and exit labels change as A, B and C cycle each second.",
        "system_closure" => "Keep a running sequence inside a captured closure",
        "system_param" => "Bundle a query and resource into one custom parameter",
        "nondeterministic_system_order" => "Compare unordered writes with an explicit chain",
        "observers" => "Click a mine to start a chain reaction. Space: pause / resume. R: rearm.",
        "observer_propagation" => "Block a hit and bubble excess damage to the parent",
        "contiguous_query" => "Update paired component slices across two tables",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
