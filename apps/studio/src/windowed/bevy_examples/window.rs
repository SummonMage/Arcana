pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "clear_color" => "Resize the solid-color window. Press Space to change its clear color.",
        "multiple_windows" => "Move the two camera windows independently to compare their views.",
        "scale_factor_override" => "Use Up/Down to change scale, Enter to toggle the override.",
        "screenshot" => "Press Space in the sample window to save screenshot-N.png and preview it here.",
        "transparent_window" => "Look through the gaps around the shapes. Esc closes it.",
        "window_settings" => "Press V in the sample window to toggle vertical sync.",
        "window_drag_move" => "Drag the interior to move, or an edge to resize. Esc closes it.",
        "window_resizing" => "Drag a window edge or press 1, 2 or 3 to change the resolution.",
        "monitor_info" => "Compare the resolution and scale shown on each attached display.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
