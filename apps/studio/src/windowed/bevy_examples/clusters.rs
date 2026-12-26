pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "meshlet" => "CPU cluster LOD · Shared edges stay sealed as the camera pulls back",
        "many_meshlet_materials" => "CPU cluster LOD · 576 fixed materials across changing detail",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
