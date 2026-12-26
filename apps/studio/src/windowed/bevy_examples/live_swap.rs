pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    if id != "hotpatching_systems" {
        return None;
    }
    Some(super::lab(id, "Edit the label to swap its system live"))
}
