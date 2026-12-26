pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    (id == "web_asset")
        .then(|| super::lab(id, "Load a public-domain NASA photo over HTTPS on demand."))
}
