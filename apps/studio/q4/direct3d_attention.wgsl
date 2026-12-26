// One wave walks the same K/V rows for adjacent token-major queries.
// Scale and normalize online; neither scores nor transposes hit device memory.
struct Shape { queries: u32, keys: u32, heads: u32, windowed: u32 }
const WIDTH: u32 = 16u;
@group(0) @binding(0) var<uniform> shape: Shape;
@group(0) @binding(1) var<storage, read> q: array<vec4f>;
@group(0) @binding(2) var<storage, read> k: array<vec4f>;
@group(0) @binding(3) var<storage, read> v: array<vec4f>;
@group(0) @binding(4) var<storage, read> ranges: array<vec2u>;
@group(0) @binding(5) var<storage, read_write> out: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= shape.queries { return; }
    let base = (id.x * shape.heads + id.y) * WIDTH;
    var query: array<vec4f, WIDTH>;
    var sum: array<vec4f, WIDTH>;
    for (var c = 0u; c < WIDTH; c++) {
        query[c] = q[base + c];
    }
    var maximum = -3.402823e38;
    var norm = 0.0;
    var span = vec2u(0u, shape.keys);
    if shape.windowed != 0u { span = ranges[id.x]; }
    for (var t = span.x; t < span.y; t++) {
        let key = (t * shape.heads + id.y) * WIDTH;
        var score = 0.0;
        for (var c = 0u; c < WIDTH; c++) {
            score += dot(query[c], k[key + c]);
        }
        score *= inverseSqrt(f32(WIDTH * 4u));
        let next = max(maximum, score);
        let keep = exp(maximum - next);
        let p = exp(score - next);
        maximum = next;
        norm = norm * keep + p;
        for (var c = 0u; c < WIDTH; c++) {
            sum[c] = sum[c] * keep + v[key + c] * p;
        }
    }
    for (var c = 0u; c < WIDTH; c++) {
        out[base + c] = sum[c] / norm;
    }
}
