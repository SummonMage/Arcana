pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    (id == "many_foxes").then(|| super::lab(id, "A crowd of skinned foxes • live FPS"))
}
