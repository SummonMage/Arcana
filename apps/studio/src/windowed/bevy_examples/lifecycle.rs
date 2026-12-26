pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "hello_world" => "A Startup system greets you once before the app returns.",
        "custom_loop" => "The ECS echoes two lines, then the exit command stops the custom runner.",
        "empty" => "An empty app runs one default update and returns its exit status.",
        "headless" => "A windowless app greets you once. A second app logs every 60th update.",
        "plugin" => "A plugin says hello once per simulated second, using half-second steps.",
        "plugin_group" => "Two plugins in one group each print their configured greeting in order.",
        "without_winit" => "One update spawns a 3D camera without a window or native event loop.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
