pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "system_stepping" => {
            "Space steps one local system • run conditions, not Bevy debug stepping"
        }
        "auto_register_static:main" => {
            "Local startup registry • explicit static list, not automatic discovery"
        }
        _ => return None,
    };
    Some(super::lab(id, caption))
}
