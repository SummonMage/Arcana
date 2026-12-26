pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "lightmaps" => "Baked amber and blue light on a second UV channel",
        "mixed_lighting" => "Moving point light over a baked lightmap",
        "irradiance_volumes" => "A white sphere crosses warm and cool indirect light",
        "skybox" => "Sunset cubemap and a polished sphere",
        "reflection_probes" => "Two local reflections on matching chrome spheres",
        "split_screen" => "Four cameras looking at the same sculpture",
        "render_to_texture" => "A second camera paints a spinning cube onto a screen",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
