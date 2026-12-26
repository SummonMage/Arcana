// One invocation per 32-channel query head. Sixteen consecutive heads share KV.
struct Shape { rows: u32, count: u32, first: u32, pad: u32 }
@group(0) @binding(0) var<uniform> shape: Shape;
@group(0) @binding(1) var<storage, read> q: array<vec4f>;
@group(0) @binding(2) var<storage, read> k: array<vec4f>;
@group(0) @binding(3) var<storage, read> v: array<vec4f>;
@group(0) @binding(4) var<storage, read> compressed: array<vec4f>;
@group(0) @binding(5) var<storage, read> gates: array<f32>;
@group(0) @binding(6) var<storage, read> groups: array<u32>;
@group(0) @binding(7) var<storage, read_write> out: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let row = id.x / 32u;
    if row >= shape.rows { return; }
    let head = (id.x % 32u) / 16u;
    let base = id.x * 8u;
    let index = (row + shape.first) * (2u * shape.count + 1u);
    var query: array<vec4f, 8>;
    var result: array<vec4f, 8>;
    for (var c = 0u; c < 8u; c++) {
        query[c] = q[base + c];
        result[c] = compressed[base + c] * gates[row * 3u];
    }
    // One denominator across all selected groups, another for the local window.
    for (var branch = 0u; branch < 2u; branch++) {
        let first = index + select(head * shape.count, 2u * shape.count, branch == 1u);
        let count = select(shape.count, 1u, branch == 1u);
        var sum: array<vec4f, 8>;
        var maximum = -3.402823e38;
        var norm = 0.0;
        for (var i = 0u; i < count; i++) {
            let group = groups[first + i];
            let len = groups[group];
            for (var t = 0u; t < len; t++) {
                let key = (groups[group + 1u + t] * 2u + head) * 8u;
                var score = 0.0;
                for (var c = 0u; c < 8u; c++) {
                    score += dot(query[c], k[key + c]);
                }
                score *= inverseSqrt(32.0);
                let next = max(maximum, score);
                let keep = exp(maximum - next);
                let p = exp(score - next);
                maximum = next;
                norm = norm * keep + p;
                for (var c = 0u; c < 8u; c++) {
                    sum[c] = sum[c] * keep + v[key + c] * p;
                }
            }
        }
        for (var c = 0u; c < 8u; c++) {
            result[c] += sum[c] / norm * gates[row * 3u + 1u + branch];
        }
    }
    for (var c = 0u; c < 8u; c++) {
        out[base + c] = result[c];
    }
}
