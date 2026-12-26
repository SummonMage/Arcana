pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "bloom_2d" => "Space toggles bloom • Q/A intensity, W/S boost, E/D curvature, R/F high-pass, \
                       T/G mode, Y/H threshold, U/J softness, I/K horizontal scale, O tonemapping",
        "cpu_draw" => "A CPU-drawn spiral paints a fading disc pixel by pixel",
        "text2d" => "World-space text: transforms, wrapping, anchors and shadows",
        "multi_window_text" => "Text shared across two windows at different scale factors",
        "mesh2d_repeated_texture" => "Compare repeating and clamped UVs on textured meshes",
        "pixel_grid_snap" => "Resize to compare the 160×90 pixel grid above with the full-resolution bird below",
        "dynamic_mip_generation" => "GPU mipmaps • M toggles, R recolors, arrows resize",
        _ => return None,
    };
    Some(super::lab(id, caption))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bloom_caption_lists_all_controls() {
        let ops = starter("bloom_2d").unwrap();
        let caption = ops[0]["components"][0]["data"]["caption"].as_str().unwrap();
        for control in ["Space", "Q/A", "W/S", "E/D", "R/F", "T/G", "Y/H", "U/J", "I/K", "O tonemapping"] {
            assert!(caption.contains(control), "{control}");
        }
    }

    #[test]
    fn only_handles_the_extra_flat_examples() {
        assert!(starter("text2d").is_some());
        assert!(starter("texture_atlas").is_none());
        assert!(starter("unknown").is_none());
    }
}
