pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "generate_custom_mesh" => "Indexed cube · Space swaps the UV atlas",
        "billboard" => "Orbiting cards face the camera as they pass behind the wall",
        "decal" => "Forward decal · a moving seal wraps over raised panels",
        "parallax_mapping" => "Relief mapping · depth and normals on a flat surface",
        "texture" => "One texture · original, red and blue tints",
        "vertex_colors" => "RGB vertex colors interpolate across the cube",
        "visibility_range" => "Distance fades · gold sphere to blue low-detail cube",
        "anisotropy" => "Moving highlight · smooth metal vs brushed metal",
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
