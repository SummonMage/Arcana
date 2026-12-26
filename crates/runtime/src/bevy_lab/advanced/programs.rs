use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

pub(super) fn pattern(index: usize) -> Image {
    let ink = [[21, 217, 203], [249, 107, 73], [239, 191, 75], [162, 127, 253]][index];
    let mut pixels = Vec::with_capacity(128 * 128 * 4);
    for y in 0..128_i32 {
        for x in 0..128_i32 {
            let mark = match index {
                0 => (x / 16 + y / 16) % 2 == 0,
                1 => (x + y) % 32 < 14,
                2 => (x % 32 - 16).pow(2) + (y % 32 - 16).pow(2) < 120,
                _ => (x - 64).abs().max((y - 64).abs()) % 16 < 9,
            };
            pixels.extend_from_slice(if mark { &ink } else { &[15, 28, 54] });
            pixels.push(255);
        }
    }
    Image::new(
        Extent3d { width: 128, height: 128, depth_or_array_layers: 1 },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

pub(super) const SOURCES: [&str; 5] = [
    r#"
@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var<uniform> phase: vec4<f32>;

@fragment fn fragment(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let delta = uv - vec2<f32>(0.5);
    let radius = length(delta * vec2<f32>(1.778, 1.0));
    let wave = 0.10 * cos(32.0 * radius - 2.0 * phase.x);
    let p = uv + delta * wave;
    let fringe = 0.021 * delta;
    let r = textureSample(scene, scene_sampler, p + fringe).r;
    let g = textureSample(scene, scene_sampler, p).g;
    let b = textureSample(scene, scene_sampler, p - fringe).b;
    return vec4<f32>(r, g, b, 1.0);
}
"#,
    r#"
import bevy_pbr::{
    prepass::io::VertexOutput,
    render::{mesh_view_bindings::view, pbr_types::pbr_input_new},
    deferred::functions::deferred_gbuffer_from_pbr_input,
};
import bevy_render::globals::Globals;
@group(0) @binding(1) var<uniform> globals: Globals;
@group(3) @binding(0) var<uniform> tint: vec4<f32>;

fn field(p: vec3<f32>) -> f32 {
    let t = globals.time;
    let ring = length(vec2<f32>(length(p.xy) - 1.14, p.z)) - 0.30;
    let orb = length(p - vec3<f32>(0.68 * cos(t), 0.68 * sin(t), 0.16)) - 0.61;
    let blend = max(0.46 - abs(ring - orb), 0.0);
    return min(ring, orb) - blend * blend / 1.84;
}
struct Hit {
    @location(2) packed: vec4<u32>,
    @location(3) pass_id: u32,
    @builtin(frag_depth) depth: f32,
}
@fragment fn fragment(in: VertexOutput) -> Hit {
    let ray = normalize(in.world_position.xyz - view.world_position);
    var p = in.world_position.xyz;
    for (var i = 0; i < 72; i += 1) {
        let d = field(p);
        if (d < 0.001 || p.z < -1.9) { break; }
        p += ray * d;
    }
    if (field(p) > 0.001) { discard; }
    let e = vec2<f32>(0.001, 0.0);
    let n = normalize(vec3<f32>(
        field(p + e.xyy) - field(p - e.xyy),
        field(p + e.yxy) - field(p - e.yxy),
        field(p + e.yyx) - field(p - e.yyx)));
    var surface = pbr_input_new();
    surface.material.base_color = tint;
    surface.material.perceptual_roughness = 0.28;
    surface.material.metallic = 0.3;
    surface.N = n;
    surface.world_normal = n;
    surface.world_position = vec4<f32>(p, 1.0);
    let clip = view.clip_from_world * surface.world_position;
    return Hit(deferred_gbuffer_from_pbr_input(surface), 1u, clip.z / clip.w);
}
"#,
    r#"
import bevy_pbr::render::forward_io::VertexOutput;
@group(3) @binding(0) var paint: texture_2d<f32>;
@group(3) @binding(1) var paint_sampler: sampler;
@fragment fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(paint, paint_sampler, in.uv);
    let light = max(0.0, dot(normalize(in.world_normal), normalize(vec3<f32>(0.7, 1.0, 0.45))));
    return vec4<f32>(texel.rgb * (0.35 + light), 1.0);
}
"#,
    r#"
import bevy_pbr::render::forward_io::VertexOutput;
enable wgpu_binding_array;
@group(3) @binding(0) var palette: binding_array<texture_2d<f32>, 4>;
@group(3) @binding(1) var tex_sampler: sampler;
@fragment fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let tile = in.uv * vec2<f32>(4.0, 2.0);
    let index = (u32(tile.x) + 2u * u32(tile.y)) % 4u;
    return textureSampleLevel(palette[index], tex_sampler, fract(tile), 0.0);
}
"#,
    r#"
import bevy_render::view::View;
@group(0) @binding(0) var<uniform> view: View;
struct GalleryVertex {
    @if(PACKED) @location(0) packed: vec4<f32>,
    @else @location(0) local: vec3<f32>,
    @if(VERTEX_COLORS) @location(1) color: vec4<f32>,
    @location(2) transform: vec4<f32>,
    @location(3) tint: vec4<f32>,
}
struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
}
@vertex fn vertex(input: GalleryVertex) -> Out {
    @if(PACKED) let position = input.packed.xyz;
    @else let position = input.local;
    @if(VERTEX_COLORS) let color = input.color.rgb * input.tint.rgb;
    @else let color = input.tint.rgb;
    let world = position * input.transform.w + input.transform.xyz;
    return Out(view.clip_from_world * vec4<f32>(world, 1.0), color);
}
@fragment fn fragment(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
"#,
];
