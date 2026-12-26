pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "headless_renderer" => "Offscreen GPU readback · Space to capture again",
        "externally_driven_headless_renderer" => "Space to step the scene and read back a frame",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
