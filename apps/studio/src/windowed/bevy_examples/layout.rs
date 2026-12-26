pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "box_shadow" => "Up / Down changes the right card's shadow blur",
        "display_and_visibility" => "Space toggles hidden and removed items",
        "overflow" => "Visible overflow vs. clipped overflow",
        "overflow_clip_margin" => "Up / Down adjusts the right clip margin",
        "overflow_debug" => "O cycles clipping, S changes frame size, Space plays or pauses motion",
        "overflow_transform" => "Nested clips rotate and scale with their panels",
        "size_constraints" => "Resize the window: 240 px minimum, 600 px maximum",
        "flex_layout" => "Main-axis spacing and cross-axis alignment",
        "fixed_node" => "The fixed badge stays anchored as its parent moves",
        "ghost_nodes" => "The inner pair shares a layout-transparent parent",
        "grid" => "Resize the window: the header spans both columns",
        "named_grid" => "Named areas and lines resolve to responsive grid tracks",
        "ui_scaling" => "Up / Down scales text and controls together",
        "ui_transform" => "Only the middle tile moves, rotates and scales",
        "image_node_resizing" => "Arrow keys resize the frames: auto vs. stretch",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
