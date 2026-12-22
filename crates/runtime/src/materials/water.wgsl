// WaterSurface • return linear RGB and straight alpha.
// uv is [0,1] across the surface; time is in seconds. Particle age/seed are zero.
fn shade_material(uv: vec2<f32>, world: vec3<f32>, camera: vec3<f32>,
                  time: f32, age: f32, seed: f32) -> vec4<f32> {
    let p = world.xz;
    let a = sin(dot(p, vec2(2.6, 1.7)) + time * 2.1);
    let b = sin(dot(p, vec2(-1.1, 3.9)) - time * 1.45);
    let c = sin(dot(p, vec2(5.1, 3.6)) + b * 1.4 + time * 2.9);
    let n = normalize(vec3(a * 0.17 + c * 0.06, 1.0, b * 0.15 + c * 0.04));
    let view = normalize(camera - world + vec3(0.0, 0.0001, 0.0));
    let fresnel = pow(1.0 - abs(dot(view, n)), 3.0);
    let glint = pow(max(dot(n, normalize(view + vec3(0.35, 0.8, 0.42))), 0.0), 72.0);
    let ripples = smoothstep(1.10, 1.92, a + b * 0.7 + c * 0.45);
    let edge = min(min(uv.x, uv.y), min(1.0 - uv.x, 1.0 - uv.y));
    let base = mix(vec3(0.012, 0.15, 0.22), vec3(0.11, 0.43, 0.53), fresnel);
    let rgb = base + ripples * vec3(0.032, 0.13, 0.16) + glint * vec3(0.55, 0.48, 0.35);
    return vec4(rgb, (0.67 + fresnel * 0.22) * smoothstep(0.0, 0.027, edge));
}
