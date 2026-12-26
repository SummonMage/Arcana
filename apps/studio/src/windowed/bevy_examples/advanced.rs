pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "specialized_mesh_pipeline" => "Mesh specialization · solid and line pipelines",
        "custom_shader_instancing" => "Custom instancing · one draw for a field of tiles",
        "texture_binding_array" => "Binding array · four textures indexed per pixel",
        "manual_material" => "Manual material · GPU texture and sampler bindings",
        "fullscreen_material" => "Press T to toggle the animated fullscreen color separation.",
        "deferred_raymarch" => "Deferred raymarch · signed distances in the G-buffer",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
