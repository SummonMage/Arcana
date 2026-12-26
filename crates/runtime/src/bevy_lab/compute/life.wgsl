@group(0) @binding(0) var cells: texture_2d<f32>;
@group(0) @binding(1) var next_cells: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let p = vec2i(id.xy);
    let size = vec2i(textureDimensions(cells));
    var count = 0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            if (x != 0 || y != 0) {
                let q = (p + vec2i(x, y) + size) % size;
                count += select(0, 1, textureLoad(cells, q, 0).g > 0.5);
            }
        }
    }
    let old = textureLoad(cells, p, 0);
    let alive = count == 3 || (count == 2 && old.g > 0.5);
    let color = select(vec3f(0.015, 0.03, 0.094), vec3f(0.29, 1.0, 0.75), alive);
    textureStore(next_cells, p, vec4f(color, 1.0));
}
