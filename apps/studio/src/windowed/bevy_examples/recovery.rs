pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    if id != "render_recovery" {
        return None;
    }
    Some(super::lab(
        id,
        "R • simulated target loss; device remains live • the hand resumes after rebuild",
    ))
}
