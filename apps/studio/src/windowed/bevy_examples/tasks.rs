pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "states" => "Play or Enter • arrows move • Backspace returns to the menu.",
        "sub_states" => "Enter to play • arrows move • Space pauses • Backspace removes the substate.",
        "computed_states" => "Enter to play • arrows move • Space pauses • T toggles turbo • Backspace for menu.",
        "custom_transitions" => "Enter to play • arrows move • R restarts without leaving the game • Backspace for menu.",
        "log_diagnostics" => "Q toggles filtering; 1–3 select frame, entity and system diagnostics.",
        "custom_diagnostic" => "Record system iterations and inspect their average.",
        "enabling_disabling_diagnostic" => "Watch FPS sampling switch on and off every ten seconds.",
        "async_compute" => "Tasks place the cubes via command queues. Space pauses; R restarts.",
        "async_channel_pattern" => "Watch cubes arrive from a task channel. Space pauses; R restarts.",
        "external_source_external_thread" => "Watch the worker thread’s numbers fall. Space pauses; R restarts.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
