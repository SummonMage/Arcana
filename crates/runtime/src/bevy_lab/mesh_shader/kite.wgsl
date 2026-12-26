// The first field of Bevy's GlobalsUniform is the clock in seconds.
@group(0) @binding(0) var<uniform> seconds: f32;

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) color: vec3f,
}

fn kite(id: u32, corner: u32) -> Corner {
    let phase = f32(id) * (6.2831853 / 24.0);
    let angle = phase + seconds * 0.18;
    let wave = 0.5 + 0.5 * sin(phase * 5.0 - seconds * 2.0);
    let radius = array<f32, 4>(0.17, 0.52, 0.70 + wave * 0.27, 0.52);
    let width = array<f32, 4>(0.0, -0.060, 0.0, 0.060);
    let axis = vec2f(cos(angle), sin(angle));
    let point = axis * radius[corner] + vec2f(-axis.y, axis.x) * width[corner];
    let tint = mix(vec3f(0.04, 0.74, 0.95), vec3f(0.99, 0.22, 0.38), wave);
    let light = array<f32, 4>(0.17, 0.42, 1.0, 0.82);
    return Corner(vec4f(point * vec2f(0.625, 1.0), 0.0, 1.0), tint * light[corner]);
}

@fragment
fn shade(@location(0) color: vec3f) -> @location(0) vec4f {
    return vec4f(color, 1.0);
}
