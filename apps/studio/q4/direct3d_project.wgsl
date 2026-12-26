// A workgroup streams one 32-wide Q4_0 block for each of 64 outputs.
// Unpack once per 64 inputs; each lane accumulates an 8 x 8 register tile.
struct Shape { rows: u32, inputs: u32, outputs: u32, pad: u32 }
@group(0) @binding(0) var<uniform> shape: Shape;
@group(0) @binding(1) var<storage, read> x: array<vec4f>;
@group(0) @binding(2) var<storage, read> w: array<u32>;
@group(0) @binding(3) var<storage, read_write> out: array<vec4f>;
var<workgroup> xx: array<f32, 2048>;
var<workgroup> ww: array<f32, 2048>;

@compute @workgroup_size(8,8)
fn main(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_id) id: vec3u,
        @builtin(local_invocation_index) lane: u32) {
    let r = group.y * 64;
    let col = group.x * 64;
    var sums: array<vec4f, 16>;
    for (var base = 0u; base < shape.inputs; base += 32) {
        let block = ((col + lane) * shape.inputs + base) / 32;
        let start = block * 9 / 2;
        let scale = unpack2x16float(w[start])[block & 1];
        for (var i = 0u; i < 4; i++) {
            let a = w[start+i];
            let b = w[start+i+1];
            let digits = select((a >> 16) | (b << 16), b, (block & 1) != 0);
            for (var j = 0u; j < 4; j++) {
                let d = digits >> (8*j);
                let at = (4*i+j)*64 + lane;
                ww[at] = (f32(d & 15) - 8.0) * scale;
                ww[at + 1024] = (f32((d >> 4) & 15) - 8.0) * scale;
            }
        }
        for (var i = 0u; i < 8; i++) {
            let row = i * 8 + id.y;
            let index = (min(r + row, shape.rows - 1) * shape.inputs + base) / 4 + id.x;
            let a = x[index];
            for (var j = 0u; j < 4; j++) {
                xx[(4*id.x+j)*64 + row] = a[j];
            }
        }
        workgroupBarrier();
        for (var d = 0u; d < 32; d++) {
            let at = d*64 + id.x*8;
            let lo = vec4f(ww[at], ww[at+1], ww[at+2], ww[at+3]);
            let hi = vec4f(ww[at+4], ww[at+5], ww[at+6], ww[at+7]);
            for (var i = 0u; i < 8; i++) {
                let a = xx[d*64 + 8*i + id.y];
                sums[i*2] += a * lo;
                sums[i*2+1] += a * hi;
            }
        }
        workgroupBarrier();
    }
    for (var i = 0u; i < 8; i++) {
        let row = r + 8*i + id.y;
        if row < shape.rows {
            let at = (row*shape.outputs + col) / 4 + id.x*2;
            out[at] = sums[2*i];
            out[at+1] = sums[2*i+1];
        }
    }
}
