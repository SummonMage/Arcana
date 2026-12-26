pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "client" => "Query transforms and roots",
        "server" => "Edit a moving cube",
        "app_under_test" => "Activate a scratch button",
        "integration_test" => "Check pointer and keyboard activation",
        "remote_inspector" => "Mirror a hierarchy and edit a child",
        _ => return None,
    };
    Some(super::lab(
        id,
        &format!("{caption} | Local JSON-RPC subset, no network or BRP plugin"),
    ))
}
