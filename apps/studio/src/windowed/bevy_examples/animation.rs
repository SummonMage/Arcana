pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    Some(super::lab(
        id,
        match id {
            "animation_events" => "Animation events • timed text and color cues",
            "animated_mesh" => "Animated mesh • procedural walking robot",
            "animated_mesh_control" => "Space pause • Enter switch gait • arrows speed / seek",
            "animated_mesh_events" => "Footstep events • sparks on ground contact",
            "blend_graph" => "Blend graph • 1 / 2 / 3 cycle idle, walk and run weights",
            "morph_targets" => "Morph targets • animated squash and twist weights",
            "color_animation" => "Color animation • compare interpolation spaces",
            "custom_skinned_mesh" => "Vertex weights • two-joint flexible columns",
            "animation_masks" => "Animation masks • 1 arms • 2 legs • 3 torso",
            "animated_material" => "Animated material • golden-angle hue offsets",
            _ => return None,
        },
    ))
}
