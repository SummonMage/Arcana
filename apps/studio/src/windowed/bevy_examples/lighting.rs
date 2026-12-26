pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "lightmaps" => "Baked amber and blue light on a second UV channel",
        "mixed_lighting" => "Moving point light over a baked lightmap",
        "irradiance_volumes" => "Drag to place model · Space: indirect light · Tab: model · Backspace: voxels · Enter: orbit",
        "skybox" => "Sunset cubemap and a polished sphere",
        "reflection_probes" => "Space: local probes / generated / baked map · ↑/↓: roughness · Enter: orbit",
        "split_screen" => "Resize the window to compare four views of the same spinning cube",
        "render_to_texture" => "A second camera paints a spinning cube onto a screen",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
