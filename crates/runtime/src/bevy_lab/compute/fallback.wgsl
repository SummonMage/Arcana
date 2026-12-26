@group(0) @binding(0) var line_image: texture_1d<f32>;
@group(0) @binding(1) var plane_image: texture_2d<f32>;
@group(0) @binding(2) var layers: texture_2d_array<f32>;
@group(0) @binding(3) var sky: texture_cube<f32>;
@group(0) @binding(4) var skies: texture_cube_array<f32>;
@group(0) @binding(5) var volume: texture_3d<f32>;
@group(0) @binding(6) var image_sampler: sampler;
@group(0) @binding(7) var output_image: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let uv = vec2f(id.xy) / vec2f(textureDimensions(output_image));
    let tile = uv * vec2f(3.0, 2.0);
    let p = fract(tile);
    let direction = vec3f(p - 0.5, 1.0);
    var color: vec4f;
    switch u32(tile.x) + 3u * u32(tile.y) {
        case 0u: { color = textureLoad(line_image, 0, 0); }
        case 1u: { color = textureLoad(plane_image, vec2i(0), 0); }
        case 2u: { color = textureLoad(layers, vec2i(0), 0, 0); }
        case 3u: { color = textureSampleLevel(sky, image_sampler, direction, 0.0); }
        case 4u: { color = textureSampleLevel(skies, image_sampler, direction, 0, 0.0); }
        default: { color = textureLoad(volume, vec3i(0), 0); }
    }
    let inset = all(abs(p - 0.5) < vec2f(0.43, 0.34));
    textureStore(output_image, id.xy, select(vec4f(0.025, 0.06, 0.12, 1.0), color, inset));
}
