pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "clear_color" => "Resize the solid-color window. Press Space to change its clear color.",
        "multiple_windows" => "Move the two camera windows independently to compare their views.",
        "scale_factor_override" => "Use Up/Down to change scale, Enter to toggle the override.",
        "screenshot" => "Press Space in the sample window to save screenshot-N.png and preview it here.",
        "transparent_window" => "Look through the gaps around the shapes. Esc closes it.",
        "window_settings" => "In the sample: V vsync, F theme, T stacking, 1/2/3 minimize/maximize/close buttons. Space locks or releases the cursor, left/right clicks cycle icons. Esc closes.",
        "window_drag_move" => "Drag inside to move or at edges to resize. A cycles Move/Resize/None; S/D select the resize direction. Esc closes it.",
        "window_resizing" => "Drag a sample edge or press 1/2/3 for 640×360, 800×600 or 1920×1080. Watch the reported logical size.",
        "monitor_info" => "Compare the resolution and scale shown on each attached display.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
