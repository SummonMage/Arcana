pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    if id != "render_recovery" {
        return None;
    }
    Some(super::lab(
        id,
        "R: rebuild this view | D: lose and recover an isolated GPU device",
    ))
}
