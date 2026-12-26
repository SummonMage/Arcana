@group(0) @binding(0) var<storage, read_write> values: array<u32>;
@group(0) @binding(1) var output_image: texture_storage_2d<r32uint, write>;

@compute @workgroup_size(16)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let value = (values[id.x] + id.x + 1u) % 1000u;
    values[id.x] = value;
    textureStore(output_image, id.xy, vec4u(value * 2u, 0u, 0u, 0u));
}
