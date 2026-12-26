pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "drag_and_drop" => "Drag a file over this window, cancel or drop it to inspect the real window messages.",
        "empty_defaults" => "Inspect DefaultPlugins and tick its window and frame counter without a desktop backend.",
        "logs" => "Capture Bevy log levels in a local tracing subscriber.",
        "log_layers" => "Compare all events with a second layer filtered to warnings and errors.",
        "log_layers_ecs" => "Forward a tracing layer through a channel into Bevy ECS messages.",
        "return_after_run" => "Close a virtual window and return from the sandbox App::run.",
        "thread_pool_resources" => "Configure a private Bevy task pool and join scoped jobs.",
        "no_renderer" => "Update a headless Bevy app without installing a renderer.",
        "settings" => "Space adds one, Backspace subtracts one. Enter reloads an in-memory save.",
        "persisting_window_settings" => "O opens the sample from disk. Move/resize it, then C to save new & close, S to save & replace, or Esc to discard.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
