pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "solari" => "CPU ray tracing, not Solari • B toggles bounced light in moving shadows",
        "solari_reflections" => "CPU ray tracing, not Solari • Left / Right: mirror to rough floor",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
