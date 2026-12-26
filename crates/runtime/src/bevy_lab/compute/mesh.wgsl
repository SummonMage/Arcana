// Scalars keep Bevy's packed 24-byte vertex stride (vec3 fields would be padded).
@group(0) @binding(0) var<storage, read_write> vertices: array<f32>;
@group(0) @binding(1) var<storage, read_write> indices: array<u32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u, @builtin(num_workgroups) groups: vec3u) {
    let n = groups.x * 8u;
    let uv = vec2f(id.xy) * (6.283185307 / f32(n));
    let radial = vec3f(cos(uv.x), 0.0, sin(uv.x));
    let normal = cos(uv.y) * radial + vec3f(0.0, sin(uv.y), 0.0);
    let pos = radial + 0.43 * normal;
    let a = id.y * n + id.x;
    let b = ((id.y + 1u) % n) * n + id.x;
    let c = id.y * n + (id.x + 1u) % n;
    let d = ((id.y + 1u) % n) * n + (id.x + 1u) % n;
    let start = a * 6u;
    for (var i = 0u; i < 3u; i++) {
        vertices[start + i] = pos[i];
        vertices[start + 3u + i] = normal[i];
    }
    indices[start] = a;
    indices[start + 1u] = b;
    indices[start + 2u] = c;
    indices[start + 3u] = b;
    indices[start + 4u] = d;
    indices[start + 5u] = c;
}
