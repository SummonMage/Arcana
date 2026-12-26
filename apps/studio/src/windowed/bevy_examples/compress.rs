pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    (id == "compressed_image_saver")
        .then(|| super::lab(id, "PNG mip atlas reloaded on a cube · F8 saves a copy"))
}
