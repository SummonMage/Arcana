pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "meshlet" => "CPU cluster LOD · Sealed patch edges · T: toggle native meshlets if supported",
        "many_meshlet_materials" => "576 fixed materials · T: toggle native meshlets if supported",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
