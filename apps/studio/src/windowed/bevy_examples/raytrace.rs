pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "solari" => "T: CPU / Solari (supported GPUs) • B: toggle bounced light",
        "solari_reflections" => "T: CPU / Solari (supported GPUs) • Left / Right: mirror to rough floor",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
