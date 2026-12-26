pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    Some(super::lab(
        id,
        match id {
            "animation_events" => "Animation events • timed text and color cues",
            "animated_mesh" => "Animated mesh • walking fox",
            "animated_mesh_control" => "Space pause • Enter gait • arrows speed / seek • 1–3 repeats • L loop",
            "animated_mesh_events" => "Footstep events • sparks at each paw contact",
            "blend_graph" => "Blend graph • 1 / 2 / 3 cycle run, walk and survey weights",
            "morph_targets" => "Morph targets • animated squash and twist weights",
            "color_animation" => "Color animation • compare interpolation spaces",
            "custom_skinned_mesh" => "Vertex weights • two-joint flexible columns",
            "animation_masks" => "Animation masks • 1 head • 2 tail • 3 / 4 front legs • 5 / 6 back legs",
            "animated_material" => "Animated material • golden-angle hue offsets",
            _ => return None,
        },
    ))
}
