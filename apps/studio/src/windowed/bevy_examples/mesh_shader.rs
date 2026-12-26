pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "mesh_shader_intro" => "Mesh shaders · a moving rosette generated entirely on the GPU",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
