pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "states" => "Follow a menu entity from OnEnter to DespawnOnExit.",
        "sub_states" => "Pause a game and watch its substate disappear on return to the menu.",
        "computed_states" => "Track InGame as Bevy derives it from the active screen.",
        "custom_transitions" => "Compare OnEnter with a schedule that also runs on reentry.",
        "log_diagnostics" => "Watch measured frame time and FPS update in the log every second.",
        "custom_diagnostic" => "Record system iterations and inspect their average.",
        "enabling_disabling_diagnostic" => "Toggle FPS recording and compare sample counts.",
        "async_compute" => "Apply a transform computed by a task through a CommandQueue.",
        "async_channel_pattern" => "Receive cube positions from tasks and spawn their transforms.",
        "external_source_external_thread" => "Read a worker thread’s samples as Bevy messages.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
