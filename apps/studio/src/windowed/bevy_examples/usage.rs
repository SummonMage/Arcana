pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "context_menu" => "Right-click the tile to recolor it. Click outside to dismiss.",
        "fuzzy_search" => "Type a few letters in order (try bky). Esc clears the search.",
        "debug_frustum_culling" => "Green shapes are in the camera's visible set. Fly with WASD and right drag. 1/2 snap the observer.",
        "character_creation" => "Click each trait to cycle choices, then confirm your character.",
        "cooldown" => "Click Pulse or press Space. Wait for the charge to refill.",
        "clipboard" => "System clipboard (local fallback). Click to select all; Shift + arrows adjust selection.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
