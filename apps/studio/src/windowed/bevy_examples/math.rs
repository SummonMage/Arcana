pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "bounding_2d" => "Bounds turn pink on contact. Space switches boxes and circles.",
        "render_primitives" => "Compare 2D and 3D primitives. Up and Down cycle pairs.",
        "custom_primitives" => "A custom heart and its extrusion. B switches bounds.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
