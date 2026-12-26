enable wgpu_mesh_shader;

struct Face {
    @builtin(triangle_indices) indices: vec3u,
}

struct Meshlet {
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
    @builtin(vertices) vertices: array<Corner, 4>,
    @builtin(primitives) faces: array<Face, 2>,
}

var<workgroup> output_mesh: Meshlet;

@mesh(output_mesh) @workgroup_size(4)
fn emit(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) lane: u32) {
    output_mesh.vertices[lane] = kite(group.x, lane);
    if lane == 0u {
        output_mesh.vertex_count = 4u;
        output_mesh.primitive_count = 2u;
        output_mesh.faces[0].indices = vec3u(0, 1, 2);
        output_mesh.faces[1].indices = vec3u(0, 2, 3);
    }
}
