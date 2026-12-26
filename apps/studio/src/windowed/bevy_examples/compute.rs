pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "compute_shader_game_of_life" => "Game of Life · GPU generations on a wrapping grid",
        "gpu_readback" => "GPU readback · buffer, range and texture · Space: snapshot buffer",
        "compute_mesh" => "Compute mesh · vertices and indices generated on the GPU",
        "fallback_image" => "Fallback images · 1D, 2D, array, cube, cube array and 3D",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
