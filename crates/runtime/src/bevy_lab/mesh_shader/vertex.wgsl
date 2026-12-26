@vertex
fn expand(@builtin(vertex_index) index: u32) -> Corner {
    let corners = array<u32, 6>(0, 1, 2, 0, 2, 3);
    return kite(index / 6u, corners[index % 6u]);
}
