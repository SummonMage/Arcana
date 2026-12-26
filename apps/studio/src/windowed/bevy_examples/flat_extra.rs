pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "bloom_2d" => "HDR shapes • Space toggles bloom, Q/A adjusts intensity",
        "cpu_draw" => "A CPU-drawn spiral paints a fading disc pixel by pixel",
        "text2d" => "World-space text: transforms, wrapping, anchors and shadows",
        "multi_window_text" => "Text shared across two windows at different scale factors",
        "mesh2d_repeated_texture" => "Compare repeating and clamped UVs on textured meshes",
        "pixel_grid_snap" => "Nearest-neighbor pixel grid beside full-resolution motion",
        "dynamic_mip_generation" => "GPU mipmaps • M toggles, R recolors, arrows resize",
        _ => return None,
    };
    Some(super::lab(id, caption))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_handles_the_extra_flat_examples() {
        assert!(starter("text2d").is_some());
        assert!(starter("texture_atlas").is_none());
        assert!(starter("unknown").is_none());
    }
}
