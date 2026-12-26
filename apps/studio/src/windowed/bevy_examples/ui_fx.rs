pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "ui_texture_atlas" => "Space or click: advance the sprite atlas",
        "ui_texture_slice" => "Hover and press the nine-sliced buttons",
        "ui_texture_slice_flip_and_tile" => "Nine-slice: compare flips, stretch and tile",
        "ui_texture_atlas_slice" => "Hover and press nine-sliced atlas buttons",
        "ui_material" => "Animated shader: rainbow fill and border",
        "ui_target_camera" => "Space: swap the UI between the two camera targets",
        "render_ui_to_texture" => "Drag to rotate the cube painted with live UI",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
