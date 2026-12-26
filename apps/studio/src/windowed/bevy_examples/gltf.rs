pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "load_gltf" => "Load a textured, folded glider from an embedded GLB.",
        "load_gltf_extras" => "Read scene, node, mesh and material extras from the glider.",
        "query_gltf_primitives" => "Inspect the loaded glider's primitives and vertex counts.",
        "edit_material_on_gltf" => "Repaint the glider's named wing material after loading.",
        "update_gltf_scene" => "Press Space to switch the loaded wings between opaque and translucent.",
        "gltf_skinned_mesh" => "Drive the imported glider's wing joint with a sine wave.",
        "custom_gltf_vertex_attribute" => "Shade the folds using a custom glTF vertex attribute.",
        "gltf_extension_mesh_2d" => "A glTF loader extension converts the glider to 2D meshes.",
        "gltf_extension_blend_graph" => "Blend two imported wing animations using a glTF extension.",
        "scene_viewer" => "GLB viewer: Tab changes scene, arrows orbit, +/- zoom, Space pauses.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_claims_gltf_examples() {
        assert!(super::starter("load_gltf").is_some());
        assert!(super::starter("scene_viewer").is_some());
        assert!(super::starter("mipmap_generator:load_gltf").is_none());
    }
}
