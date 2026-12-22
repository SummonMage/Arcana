// Prefix of Bevy's ViewUniform through the last field used by the sky.
// Binding 0 still supplies the full uniform. Keep this shader standalone WGSL
// so both the bundled pipeline and the live preview can compile it.
struct View {
    clip_from_world: mat4x4<f32>,
    unjittered_clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    world_from_view: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    view_from_clip: mat4x4<f32>,
    world_position: vec3<f32>,
    exposure: f32,
}

struct Sky {
    tint_exposure: vec4<f32>,
    cloud_tint_opacity: vec4<f32>,
    // Coverage, scale, altitude, softness.
    cloud_shape: vec4<f32>,
    // Drift in shape space, then an offset around a continuous evolution cycle.
    cloud_motion: vec4<f32>,
    // Detail, billow, seed, reserved.
    cloud_detail: vec4<f32>,
    // Rows of the 2D rotation/anisotropy transform in the XZ plane.
    cloud_axes: vec4<f32>,
    // Mode (0 = layer, 1 = volume), thickness, shadow, reserved.
    cloud_volume: vec4<f32>,
    // World-space direction toward the scene's sun.
    sun: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> sky: Sky;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) direction: vec3<f32>,
    @location(1) origin_offset: vec3<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> VertexOut {
    let clip = vec2(f32(index & 1u), f32((index >> 1u) & 1u)) * 4.0 - 1.0;
    // Use the near plane to avoid infinity with reverse-Z perspective, and rotate
    // rather than translating, so orbiting or moving does not swim the sky.
    let projected = view.view_from_clip * vec4(clip, 1.0, 1.0);
    let orthographic = view.clip_from_view[3].w == 1.0;
    let ray = select(projected.xyz / projected.w, vec3(0.0, 0.0, -1.0), orthographic);
    let direction = (view.world_from_view * vec4(ray, 0.0)).xyz;
    let offset = select(vec2(0.0), projected.xy / projected.w, orthographic);
    let origin_offset = (view.world_from_view * vec4(offset, 0.0, 0.0)).xyz;
    return VertexOut(vec4(clip, 0.0, 1.0), direction, origin_offset);
}

fn srgb_to_linear(srgb: vec3<f32>) -> vec3<f32> {
    return select(
        pow((srgb + 0.055) / 1.055, vec3(2.4)),
        srgb / 12.92,
        srgb <= vec3(0.04045),
    );
}

fn hash(cell: vec2<i32>) -> f32 {
    // Enforce a repeat period for the bounded f64 wind offset from Rust.
    let wrapped = vec2<u32>(cell & vec2(255));
    var n = wrapped.x * 0x9e3779b9u + wrapped.y * 0x85ebca77u;
    n = (n ^ (n >> 16u)) * 0x7feb352du;
    n = (n ^ (n >> 15u)) * 0x846ca68bu;
    return f32((n ^ (n >> 16u)) & 0xffffu) / 65535.0;
}

fn noise(p: vec2<f32>) -> f32 {
    let cell = vec2<i32>(floor(p));
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash(cell), hash(cell + vec2(1, 0)), w.x),
        mix(hash(cell + vec2(0, 1)), hash(cell + vec2(1, 1)), w.x),
        w.y,
    );
}

// Integer rotation/dilation preserves exact tiling while avoiding aligned octaves.
fn octave(p: vec2<f32>) -> vec2<f32> {
    return vec2(p.x + p.y * 2.0, p.y - p.x * 2.0);
}

fn cloud_field(p: vec2<f32>, morph: vec2<f32>, footprint: f32) -> f32 {
    let q = octave(p);
    let r = octave(q);
    let s = octave(r);
    // Evolution shifts each octave differently, reshaping details rather than
    // just sliding the whole layer. Distant detail is filtered near the horizon.
    let bands = 1.0 - smoothstep(vec4(0.22), vec4(0.85), footprint * vec4(1.0, 2.24, 5.0, 11.18));
    let broad = mix(0.5, noise(p + morph * 0.36), bands.x) * 0.52
        + mix(0.5, noise(q - morph.yx * 0.83 + vec2(43.7, 18.3)), bands.y) * 0.26;
    let fine = mix(0.5, noise(r + morph * 1.73 + vec2(11.1, 57.8)), bands.z) * 0.14
        + mix(0.5, noise(s + morph.yx * 2.89 + vec2(81.6, 19.5)), bands.w) * 0.08;
    let contrasted = 0.5 + (broad + 0.11 - 0.5) * mix(0.6, 1.4, sky.cloud_detail.y);
    return contrasted + (fine - 0.11) * (2.0 * sky.cloud_detail.x);
}

fn shape_space(xz: vec2<f32>) -> vec2<f32> {
    let seed = sky.cloud_detail.z;
    return vec2(dot(sky.cloud_axes.xy, xz), dot(sky.cloud_axes.zw, xz))
        - sky.cloud_motion.xy + seed * vec2(53.19, 37.63);
}

fn hash3(cell: vec3<i32>) -> f32 {
    let wrapped = vec3<u32>(cell & vec3(255));
    var n = wrapped.x * 0x9e3779b9u + wrapped.y * 0x85ebca77u + wrapped.z * 0xc2b2ae3du;
    n = (n ^ (n >> 16u)) * 0x7feb352du;
    n = (n ^ (n >> 15u)) * 0x846ca68bu;
    return f32((n ^ (n >> 16u)) & 0xffffu) / 65535.0;
}

fn noise3(p: vec3<f32>) -> f32 {
    let c = vec3<i32>(floor(p));
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let near = mix(
        mix(hash3(c), hash3(c + vec3(1, 0, 0)), w.x),
        mix(hash3(c + vec3(0, 1, 0)), hash3(c + vec3(1, 1, 0)), w.x),
        w.y,
    );
    let d = c + vec3(0, 0, 1);
    let far = mix(
        mix(hash3(d), hash3(d + vec3(1, 0, 0)), w.x),
        mix(hash3(d + vec3(0, 1, 0)), hash3(d + vec3(1, 1, 0)), w.x),
        w.y,
    );
    return mix(near, far, w.z);
}


fn cloud_body(xz: vec2<f32>, h: f32, height_scale: f32, billow: f32, morph: vec2<f32>) -> f32 {
    let weather = noise(xz + morph * 0.36);
    let q = octave(xz);
    let r = octave(q);
    let lobes = noise3(vec3(q.x - morph.y, h * height_scale + 7.1, q.y + morph.x));
    let tufts = noise3(vec3(r.x + morph.y, h * height_scale * 2.1 + 13.7, r.y - morph.x));
    // Weather defines distinct banks; 3D lobes carve their silhouettes. Keep
    // cumulus bases low and broad and taper their tops, not their entire slab.
    let bottom = 1.0 - smoothstep(0.0, mix(0.19, 0.10, billow), h);
    let top = smoothstep(mix(0.72, 0.43, billow), 1.0, h);
    return weather + (lobes - 0.5) * mix(0.25, 0.70, billow)
        + (tufts - 0.5) * mix(0.04, 0.24, billow)
        - 0.36 * bottom - mix(0.34, 0.53, billow) * top;
}

fn cloud_mask(body: f32, h: f32, threshold: f32, edge: f32) -> f32 {
    if h <= 0.0 || h >= 1.0 {
        return 0.0;
    }
    return smoothstep(threshold - edge, threshold + edge, body)
        * smoothstep(0.0, 0.08, h) * (1.0 - smoothstep(0.90, 1.0, h));
}

// Front-to-back integration through a world-anchored volume. It fills a
// bounded altitude band, so an elevated camera can fly through or above it.
// RGB is premultiplied; alpha is the accumulated Beer–Lambert opacity.
fn volume_clouds(
    direction: vec3<f32>, world_origin: vec3<f32>, cloud: vec3<f32>, sunward: f32, pixel: vec2<f32>,
) -> vec4<f32>
{
    let origin = world_origin * 0.01;
    let altitude = sky.cloud_shape.z;
    let thickness = sky.cloud_volume.y;
    let max_distance = 24.0;
    var entry = 0.0;
    var exit = max_distance;
    if abs(direction.y) > 0.0001 {
        let floor_hit = (altitude - origin.y) / direction.y;
        let ceiling_hit = (altitude + thickness - origin.y) / direction.y;
        entry = max(entry, min(floor_hit, ceiling_hit));
        exit = min(exit, max(floor_hit, ceiling_hit));
    } else if origin.y < altitude || origin.y > altitude + thickness {
        return vec4(0.0);
    }
    if entry >= exit {
        return vec4(0.0);
    }

    let scale = 1.8 / sky.cloud_shape.y;
    // Wrap after transforming, so translations stay continuous at the noise period
    // even when a user stretches or rotates the clouds.
    let start_xz = shape_space((origin.xz + direction.xz * entry) * scale);
    let horizontal = fract(start_xz / 256.0) * 256.0;
    let heading = direction.xz * scale;
    let stride_xz = vec2(dot(sky.cloud_axes.xy, heading), dot(sky.cloud_axes.zw, heading));
    let edge = mix(0.012, 0.12, sky.cloud_shape.w);
    let coverage = sky.cloud_shape.x;
    let threshold = mix(1.0 + edge, 0.43, min(coverage * 2.0, 1.0))
        - (1.07 + edge) * pow(max(coverage * 2.0 - 1.0, 0.0), 1.65);
    let billow = sky.cloud_detail.y;
    let detail = sky.cloud_detail.x;
    let morph = sky.cloud_motion.zw;
    let height_scale = sqrt(thickness) * mix(1.0, 3.2, billow);
    let light_xz = sky.sun.xz * scale;
    let light_stride = vec2(dot(sky.cloud_axes.xy, light_xz), dot(sky.cloud_axes.zw, light_xz));
    let extinction = sky.cloud_tint_opacity.a * 6.5;
    let shadow = sky.cloud_volume.z;
    // Keep the original near-cloud sampling and detail filter. Distant rays
    // cross more of the slab at shallow angles, so integrate them more finely.
    let path_length = exit - entry;
    let base_step = path_length / 48.0;
    let distant = smoothstep(1.5, 4.5, entry);
    let step_size = mix(base_step, min(base_step, max_distance / 384.0), distant);
    let sample_span = base_step * length(vec2(length(stride_xz), direction.y * height_scale / thickness));
    let detail_weight = detail * (1.0 - smoothstep(0.14, 0.55, sample_span));
    // Decorrelate the ray grids of adjacent pixels so dense cloud edges don't
    // reveal the integration slices as stripes. Keep the offset fixed in time.
    let noise = fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
    let phase = mix(0.15, 0.85, noise);
    var result = vec4(0.0);
    for (var i = 0u; i < 384u; i += 1u) {
        let cell_start = f32(i) * step_size;
        let cell_length = min(step_size, path_length - cell_start);
        if cell_length <= 0.0 {
            break;
        }
        // Clip and weight the last cell rather than snapping the entire grid
        // when the number of samples changes between neighboring rays.
        let travel = cell_start + phase * cell_length;
        let h = clamp((origin.y + direction.y * (entry + travel) - altitude) / thickness, 0.0, 1.0);
        let xz = horizontal + stride_xz * travel;
        var body = cloud_body(xz, h, height_scale, billow, morph);
        if body <= threshold - edge {
            continue;
        }
        if detail_weight > 0.01 {
            let q = octave(octave(xz));
            let r = octave(q);
            let a = noise3(vec3(q.x + morph.y, h * height_scale * 2.4 + 23.4, q.y - morph.x));
            let b = noise3(vec3(r.x - morph.x, h * height_scale * 5.0 + 51.3, r.y + morph.y));
            let rim = 1.0 - smoothstep(threshold, threshold + 0.30, body);
            body -= mix(a, b, 0.30) * rim * detail_weight * (1.0 - coverage) * 0.36;
        }
        let mask = cloud_mask(body, h, threshold, edge);
        if mask < 0.001 {
            continue;
        }
        let fade = 1.0 - smoothstep(max_distance * 0.64, max_distance, entry + travel);
        let opacity = 1.0 - exp(-mask * fade * extinction * cell_length);
        var light_depth = 0.0;
        if shadow > 0.0 {
            // Three probes toward the light reveal sunlit rims and cast
            // shadows between lobes without a nested full ray march.
            let light_step = min(0.48, (1.0 - h) * thickness / (3.0 * sky.sun.y));
            for (var j = 0u; j < 3u; j += 1u) {
                let d = (f32(j) + 0.5) * light_step;
                let hh = h + sky.sun.y * d / thickness;
                let sample = cloud_body(xz + light_stride * d, hh, height_scale, billow, morph);
                light_depth += cloud_mask(sample, hh, threshold, edge) * light_step;
            }
        }
        let transmission = mix(1.0, exp(-light_depth * extinction * 1.8), shadow);
        let ambient = mix(vec3(0.26, 0.33, 0.47), vec3(0.48, 0.54, 0.64), h);
        let direct = vec3(0.65, 0.62, 0.53) * mix(0.76, 1.14, pow(sunward, 3.0));
        let rgb = cloud * (ambient + direct * transmission);
        let fraction = (1.0 - result.a) * opacity;
        result += vec4(rgb * fraction, fraction);
        if result.a > 0.995 {
            break;
        }
    }
    return result;
}

@fragment
fn fragment(in: VertexOut) -> @location(0) vec4<f32> {
    let direction = normalize(in.direction);
    let height = direction.y;
    let tint = sky.tint_exposure.rgb;
    let zenith = tint * vec3(0.72, 0.82, 0.97);
    let horizon = mix(tint, vec3(0.96, 0.96, 1.0), 0.55);
    let ground_mist = mix(horizon, tint * 0.62, 0.70);
    let sky_color = mix(ground_mist, horizon, smoothstep(-1.0, 0.0, height));
    var base = srgb_to_linear(mix(sky_color, zenith, pow(max(height, 0.0), 0.64)));
    let sun_alignment = dot(direction, sky.sun.xyz);
    let halo = smoothstep(0.97, 1.0, sun_alignment);
    let disk = smoothstep(0.9994, 0.99962, sun_alignment);
    base += vec3(0.48, 0.35, 0.18) * halo * halo;
    base += vec3(2.6, 2.35, 1.9) * disk;

    let coverage = sky.cloud_shape.x;
    let density = sky.cloud_tint_opacity.a;
    let cloud = srgb_to_linear(sky.cloud_tint_opacity.rgb);
    let sunward = sun_alignment * 0.5 + 0.5;
    if coverage > 0.0 && density > 0.0 && sky.cloud_volume.x > 0.5 {
        let volume = volume_clouds(direction, view.world_position + in.origin_offset, cloud, sunward, in.position.xy);
        base = base * (1.0 - volume.a) + volume.rgb;
    } else if coverage > 0.0 && density > 0.0 {
        let scale = sky.cloud_shape.y;
        let altitude = sky.cloud_shape.z;
        let softness = sky.cloud_shape.w;
        // Intersect a curved layer with radius 25 at the ground. Unlike a flat
        // plane, this stays finite at the horizon, and altitude adjusts the
        // amount of perspective compression independently of the feature scale.
        let ground_ray = 25.0 * max(height, 0.0);
        let gap = altitude * (50.0 + altitude);
        let distance = gap / (sqrt(ground_ray * ground_ray + gap) + ground_ray);
        let p = shape_space(direction.xz * (2.2 * distance / scale));
        let footprint = length(fwidth(p));
        // Positive wind carries features along the positive world axes.
        if height > 0.04 {
            let field = cloud_field(p, sky.cloud_motion.zw, footprint);
            let edge = mix(0.014, 0.14, softness);
            let threshold = mix(1.0 + edge, -edge, coverage);
            let mask = smoothstep(threshold - edge, threshold + edge, field);
            let light = mix(0.72, 1.0, smoothstep(0.35, 0.76, field));
            let cloud_color = cloud * light * mix(0.87, 1.0, sunward);
            base = mix(base, cloud_color, mask * density * smoothstep(0.04, 0.26, height));
        }
    }
    return vec4(base * sky.tint_exposure.a * view.exposure, 1.0);
}
