struct ArcanaDraw {
    clip_from_world: mat4x4<f32>,
    world_from_local: mat4x4<f32>,
    camera_position: vec4<f32>,
    camera_right: vec4<f32>,
    camera_up: vec4<f32>,
    settings: vec4<f32>,
    clock: vec4<f32>,
}

@group(0) @binding(0) var<uniform> arcana_draw: ArcanaDraw;

struct ArcanaVertex {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_position: vec3<f32>,
    @location(2) @interpolate(flat) age: f32,
    @location(3) @interpolate(flat) seed: f32,
}

@vertex
fn arcana_vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> ArcanaVertex {
    let corners = array(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
    );
    var out: ArcanaVertex;
    out.uv = corners[vertex];
    let centered = out.uv - vec2(0.5);
    let settings = arcana_draw.settings;
    let clock = arcana_draw.clock;
    if settings.w == 0.0 {
        out.world_position = (arcana_draw.world_from_local *
            vec4(centered.x * settings.x, 0.0, centered.y * settings.y, 1.0)).xyz;
        out.age = 0.0;
        out.seed = 0.0;
    } else {
        let index = f32(instance);
        let cycle = ceil(settings.x / clock.z) * clock.z;
        let elapsed = fract((clock.y + index * clock.z) / cycle) * cycle;
        out.age = elapsed / settings.x;
        out.seed = fract(sin(index * 17.89 + 9.124) * 7354.19);
        let theta = out.seed * 6.2831853;
        let spread = (0.18 + out.seed * 0.27) * elapsed + settings.y * 0.13;
        let local = vec3(cos(theta) * spread, settings.z * elapsed, sin(theta) * spread);
        let center = (arcana_draw.world_from_local * vec4(local, 1.0)).xyz;
        let smoke_scale = 0.78 + out.age * 1.18;
        let fire_scale = 1.03 - out.age * 0.62;
        let size = settings.y * clock.w * select(smoke_scale, fire_scale, settings.w > 1.5);
        out.world_position = center + size *
            (arcana_draw.camera_right.xyz * centered.x + arcana_draw.camera_up.xyz * centered.y);
    }
    out.clip_position = arcana_draw.clip_from_world * vec4(out.world_position, 1.0);
    return out;
}

@fragment
fn arcana_fragment(in: ArcanaVertex) -> @location(0) vec4<f32> {
    if in.age >= 1.0 {
        discard;
    }
    return shade_material(in.uv, in.world_position, arcana_draw.camera_position.xyz,
        arcana_draw.clock.x, in.age, in.seed);
}
