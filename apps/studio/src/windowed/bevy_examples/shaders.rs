pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "shader_defs" => "Shader definitions · uniform blue versus compiled red",
        "pipeline_constants" => "Pipeline constants · 2, 4 and 8 levels",
        "shader_material" => "Custom material · procedural enamel",
        "shader_material_bindless" => "Bindless materials · indexed enamel finishes",
        "shader_material_2d" => "2D material · procedural textile",
        "shader_material_2d_bindless" => "Bindless 2D · indexed textile swatches",
        "extended_material" => "Extended PBR · quantized lighting",
        "extended_material_bindless" => "Bindless PBR · indexed lighting bands",
        "sprite_material" => "Sprite material · Space to dissolve or restore the filtered sprite",
        "shader_prepass" => "Prepass · Space cycles depth, normals, motion vectors and scene",
        "shader_material_screenspace_texture" => "Screen coordinates · fixed pattern on moving geometry",
        "automatic_instancing" => "Automatic instancing · one mesh and material, per-instance tags",
        "animate_shader" => "Shader time · flowing interference bands",
        "array_texture" => "Array texture · four layers selected by mesh tag",
        "storage_buffer" => "Shader buffer · animated color table",
        "gpu_component_array_buffer" => "GPU component array · per-entity colors",
        "custom_vertex_attribute" => "Custom vertex attribute · interpolated corner colors",
        "render_depth_to_texture" => "Depth texture · WASD to orbit the secondary camera",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
