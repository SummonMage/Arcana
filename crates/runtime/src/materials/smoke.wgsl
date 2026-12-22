// Smoke particles • return linear RGB and straight alpha.
// uv is [0,1] on each billboard; age is [0,1], and seed is stable per particle.
fn shade_material(uv: vec2<f32>, world: vec3<f32>, camera: vec3<f32>,
                  time: f32, age: f32, seed: f32) -> vec4<f32> {
    let theta = seed * 6.28 + age * (seed - 0.5) * 2.0;
    let p = (uv - vec2(0.5)) * 2.0;
    let q = vec2(dot(p, vec2(cos(theta), sin(theta))), dot(p, vec2(-sin(theta), cos(theta))));
    let turb = sin(q.x * 8.0 + q.y * 3.3 + age * 4.0) *
        cos(q.y * 7.1 - q.x * 2.0 - seed * 7.0);
    let density = 1.0 - smoothstep(0.20, 0.94, length(p) + turb * 0.13);
    let opacity = density * smoothstep(0.0, 0.17, age) * (1.0 - smoothstep(0.27, 1.0, age));
    let rgb = mix(vec3(0.12, 0.13, 0.15), vec3(0.54, 0.56, 0.60), density * 0.55 + turb * 0.11);
    return vec4(rgb, opacity * 0.48);
}
