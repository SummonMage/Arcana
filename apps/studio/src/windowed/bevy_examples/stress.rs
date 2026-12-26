pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "bevymark" => "1,024 sprites bouncing under gravity",
        "bevymark_3d" => "512 bouncing cubes sharing a mesh and palette",
        "many_animated_sprites" => "640 moving sprites on an eight-frame atlas",
        "many_buttons" => "Hover over a grid of 288 native buttons",
        "many_gradients" => "288 individually angled gradients",
        "many_cameras_lights" => "Four orbiting views of a ring of point lights",
        "many_components" => "512 sprites with ten ECS data channels each",
        "many_cubes" => "1,024 rotating cubes in a traveling wave",
        "many_gizmos" => "Eight spinning bundles of gradient gizmo lines",
        "many_morph_targets" => "128 meshes blending four morph targets",
        "many_glyphs" => "4,096 glyphs in a single text block",
        "many_sprites" => "2,048 sprites moving in a wave field",
        "many_text2d" => "256 floating Text2d labels",
        "many_text" => "A grid of 96 UI text blocks",
        "transform_hierarchy" => "32 articulated chains, each 24 transforms deep",
        "text_pipeline" => "Mixed-size text spans reflow as the column changes width",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
