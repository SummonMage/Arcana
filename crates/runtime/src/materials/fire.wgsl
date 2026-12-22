// Fire particles • return linear RGB (may exceed 1 for HDR) and straight alpha.
// uv is [0,1] on each billboard; age is [0,1], and seed is stable per particle.
fn shade_material(uv: vec2<f32>, world: vec3<f32>, camera: vec3<f32>,
                  time: f32, age: f32, seed: f32) -> vec4<f32> {
    let p = (uv - vec2(0.5)) * 2.0;
    let flicker = sin(p.y * 7.0 + time * 16.0 + seed * 12.0) * 0.14;
    let outline = length(vec2((p.x + flicker) * (1.13 + p.y * 0.30), p.y * 0.91));
    let opacity = (1.0 - smoothstep(0.24, 0.91, outline)) * (1.0 - smoothstep(0.53, 1.0, age));
    let heat = (1.0 - age * 0.61) * (1.0 - smoothstep(0.0, 0.65, outline));
    let rgb = mix(vec3(1.21, 0.055, 0.004), vec3(2.30, 1.16, 0.19), heat);
    return vec4(rgb, opacity * (0.63 + seed * 0.19));
}
