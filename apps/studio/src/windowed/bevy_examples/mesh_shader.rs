pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "mesh_shader_intro" => "GPU rosette · native mesh shader or vertex-index fallback",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
