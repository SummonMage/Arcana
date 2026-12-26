pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "relationships" => "Retarget a drone and inspect both reverse links",
        "removal_detection" => "After 2 seconds the marker is removed and the square turns blue. Space: remove / reset.",
        "run_conditions" => "Wait two seconds, then press Space or Enter, click or tap.",
        "fallible_params" => "A: add a ship. R: remove one. The scout tracks only a single enemy.",
        "error_handling" => "Catch a failed system, repair its input and retry",
        "startup_system" => "Compare Startup and Update across three frames",
        "delayed_commands" => "Click a cell to schedule a ripple, or press Space to start at the center.",
        "system_piping" => "Pipe valid and invalid text through a number parser and result handler",
        "state_scoped" => "Watch entry and exit labels change as A, B and C cycle each second.",
        "system_closure" => "Compare a captured value with an ECS round counter over four runs",
        "system_param" => "Count players with a custom query and resource parameter",
        "nondeterministic_system_order" => "Compare unordered writes with an explicit chain",
        "observers" => "Click a mine to start a chain reaction. Space: pause / resume. R: rearm.",
        "observer_propagation" => "Block a hit and bubble excess damage to the parent",
        "contiguous_query" => "Decay health across two tables and remove a depleted entity",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
