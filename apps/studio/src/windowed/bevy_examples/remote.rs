pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "client" => "Query transforms and roots, update the base, and exit the scratch server",
        "server" | "remote_inspector" => "R: refresh | N: spawn | Tab: select | Left / Right: edit X",
        "app_under_test" => return Some(super::lab(id, "Click the moving button, then press Space or Enter to finish.")),
        "integration_test" => "Discover a moving button and verify click and keyboard activation",
        _ => return None,
    };
    let protocol = if id == "client" && cfg!(not(target_arch = "wasm32")) {
        "Bevy Remote Protocol, private loopback HTTP"
    } else {
        "Bevy Remote Protocol, in-memory only"
    };
    Some(super::lab(id, &format!("{caption} | {protocol}")))
}
