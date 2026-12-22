// Arcana SunShafts live fragment. scene_depth(pixel) is supplied by the renderer
// for either a single-sampled or a multisampled reverse-Z depth texture.
struct SunShafts {
    // Pixel-space viewport: origin (xy) and size (zw).
    viewport: vec4<f32>,
    // Direction projected into viewport UV (xy), radius and intensity.
    sun: vec4<f32>,
    tint: vec4<f32>,
}

@group(0) @binding(0) var<uniform> shafts: SunShafts;

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = (position.xy - shafts.viewport.xy) / shafts.viewport.zw;
    let toward_sun = shafts.sun.xy - uv;
    let aspect = shafts.viewport.z / shafts.viewport.w;
    let distance = length(toward_sun * vec2<f32>(aspect, 1.0));
    let falloff = 1.0 - smoothstep(0.0, shafts.sun.z, distance);
    if falloff <= 0.0 {
        return vec4<f32>(0.0);
    }

    // Integrate sky visibility along the ray to the apparent sun. Opaque geometry
    // writes nonzero reverse-Z depth; the clear value (0) is the sky.
    const taps = 24u;
    var visibility = 0.0;
    for (var tap = 0u; tap < taps; tap += 1u) {
        let t = (f32(tap) + 0.5) / f32(taps);
        let sample_uv = uv + toward_sun * t;
        if all(sample_uv >= vec2<f32>(0.0)) && all(sample_uv < vec2<f32>(1.0)) {
            let pixel = vec2<i32>(shafts.viewport.xy + sample_uv * shafts.viewport.zw);
            let sky = select(0.0, 1.0, scene_depth(pixel) == 0.0);
            visibility += sky * mix(0.55, 1.45, t);
        }
    }
    let scatter = falloff * falloff * visibility * shafts.sun.w / f32(taps);
    return vec4<f32>(shafts.tint.rgb * scatter, 0.0);
}
