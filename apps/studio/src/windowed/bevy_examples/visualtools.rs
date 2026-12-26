pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "custom_render_phase" => "A separate pass stripes only the two tagged meshes.",
        "custom_phase_item" => "A custom draw command adds colored geometry to the camera pass.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
