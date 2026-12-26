pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "solari" => "T: CPU / Solari (supported GPUs) • B: bounce • Solari: Space pause, 1 sun, 2 lamp",
        "solari_reflections" => {
            "T: CPU / Solari (supported GPUs) • Left / Right: roughness • Solari: Space pause, 1 metal, 3–7 presets"
        }
        _ => return None,
    };
    Some(super::lab(id, caption))
}
