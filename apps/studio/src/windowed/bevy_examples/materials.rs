pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "generate_custom_mesh" => "Space swaps UVs · hold X/Y/Z to rotate · R resets orientation",
        "billboard" => "Orbiting cards face the camera as they pass behind the wall",
        "decal" => "Forward decal · a moving seal wraps over raised panels",
        "parallax_mapping" => "Parallax · 1/2 depth · 3/4 layers · Space cycles mapping methods",
        "texture" => "One texture · original, red and blue tints",
        "vertex_colors" => "RGB vertex colors interpolate across the cube",
        "visibility_range" => "WASD/arrows orbit & zoom · wheel zoom · 1 auto 2 high 3 low · Space prepass",
        "anisotropy" => "Enter brushed metal · Q rotate grain · Space point/directional light",
        "clustered_decals" => "Clustered decals · two projectors sweep the panels",
        "clustered_decal_maps" => "Clustered decal · normal, metal, roughness and glow maps",
        "light_textures" => "A rotating mask shapes the spotlight",
        _ => return None,
    };
    Some(super::lab(id, caption))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_material_starters() {
        assert!(super::starter("texture").is_some());
        assert!(super::starter("textures").is_none());
    }
}
