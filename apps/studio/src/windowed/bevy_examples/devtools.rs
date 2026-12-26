pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "fps_overlay" => "Frame rate and frame time • F toggles overlay",
        "diagnostics_overlay" => "Live timing, ECS and asset counters • F toggles overlay",
        "schedule_data" => "Update schedule • in-memory dependencies • Space refreshes",
        "infinite_grid" => "Perspective grid • arrows pan • P toggles lines",
        "infinite_grid_2d" => "Orthographic grid • arrows pan • +/- zoom • P toggles lines",
        "custom_inspector_panel" => "Transform editor • Tab selects • arrows rotate and scale",
        "local_inspector" => "Local scene entities and components • Tab selects",
        "testbed_2d" => "2D testbed • Space cycles sprite and shapes",
        "testbed_3d" => "3D testbed • Space cycles lit PBR scenes",
        "testbed_ui" => "UI testbed • Space cycles grid, borders and gradients",
        "testbed_text" => "Text testbed • Space cycles glyphs, wrapping and alignment",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
