pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "two_passes" => "A second camera draws the gold ring without clearing the first pass.",
        "blur" => "Gaussian blur softens the fixed grid, then returns it to sharp focus.",
        "camera_sub_view" => "The camera alternates between the full grid and a magnified crop.",
        "rotate_environment_map" => "The sky and the sphere's reflections rotate together.",
        "mirror" => "A reflected camera tracks the moving cube in the framed mirror.",
        "light_probe_blending" => "The sphere crosses overlapping warm and cool reflection probes.",
        "pccm" => "Watch the room's reflections shift as the camera moves past the sphere.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
