pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "lightmaps" => "Baked amber and blue light on a second UV channel",
        "mixed_lighting" => "Moving point light over a baked lightmap",
        "irradiance_volumes" => "A white sphere crosses warm and cool indirect light",
        "skybox" => "Sunset cubemap and a polished sphere",
        "reflection_probes" => "A chrome sphere crosses from warm reflections into cool ones",
        "split_screen" => "Resize the window to compare four views of the same spinning cube",
        "render_to_texture" => "A second camera paints a spinning cube onto a screen",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
