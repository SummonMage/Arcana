pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "simple_picking" => "Click to add cubes. Drag a cube to rotate it.",
        "mesh_picking" => "Hover a mesh for surface normals. Drag to rotate.",
        "custom_hit_data" => "Point at the sphere to inspect its triangles and barycentric coordinates.",
        "debug_picking" => "F3 cycles normal, noisy and disabled picking diagnostics. Click a shape to select it.",
        "dragdrop_picking" => "Drag across the two targets. Release to place a dot, then click it to remove it.",
        "draggable_slider" => "Drag across the buttons with pointer capture on and off.",
        "sprite_picking" => "Drag the overlapping rings. Pick through transparent pixels.",
        "mesh_ray_cast" => "Aim at the mirrors to trace reflected mesh rays.",
        "3d_viewport_to_world" => "Move the pointer to intersect the ground plane.",
        "2d_viewport_to_world" => "Arrows pan; =/- or ./, zoom. WASD moves the viewport; IJKL resizes it.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
