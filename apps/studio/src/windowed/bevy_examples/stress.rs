pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "bevymark" => "Hold the left mouse button to add bouncing sprites. Watch the count and FPS.",
        "bevymark_3d" => "Hold the left mouse button to add bouncing cubes. Watch the count and FPS.",
        "many_animated_sprites" => "640 moving sprites on an eight-frame atlas",
        "many_buttons" => "Hover over a grid of 288 native buttons",
        "many_gradients" => "288 individually angled gradients",
        "many_cameras_lights" => "Four orbiting views of a ring of point lights",
        "many_components" => "512 sprites with ten ECS data channels each",
        "many_cubes" => "1,024 rotating cubes in a traveling wave",
        "many_gizmos" => "Up/Down double or halve the line count. Space moves the lines offscreen or back.",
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

#[test]
fn bevymark_starters_explain_the_mouse_control_and_hud() {
    for (id, noun) in [("bevymark", "sprites"), ("bevymark_3d", "cubes")] {
        let ops = starter(id).unwrap();
        let data = &ops[0]["components"][0]["data"];
        assert_eq!(data["id"], id);
        let caption = data["caption"].as_str().unwrap();
        assert!(caption.contains("Hold the left mouse button"));
        assert!(caption.contains(noun) && caption.contains("FPS"));
    }
}
