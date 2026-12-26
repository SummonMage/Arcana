pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    (id == "many_foxes").then(|| super::lab(id, "Space pause • Enter gait • arrows speed / seek • 1–3 repeats • L loop"))
}
