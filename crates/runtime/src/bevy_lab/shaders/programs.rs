//! Material programs use the renderer's own vertex IO and binding tables.
pub(super) const SURFACE: usize = 0;
pub(super) const CORNERS: usize = 1;
pub(super) const LAYERS: usize = 2;
pub(super) const PALETTE: usize = 3;
pub(super) const MONITOR: usize = 4;
pub(super) const POSTER: usize = 5;
pub(super) const CLOTH: usize = 6;
pub(super) const SPRITE: usize = 7;
pub(super) const TOON: usize = 8;
pub(super) const INDEXED_3D: usize = 9;
pub(super) const INDEXED_2D: usize = 10;

pub(super) const DEPTH_TEXTURE: usize = 11;

pub(super) fn sources() -> [String; 12] {
    [
        ENAMEL.into(),
        GRADIENT.into(),
        TEXTURE_ARRAY.into(),
        BUFFER.into(),
        PREPASS.into(),
        POSTERIZE.into(),
        TEXTILE.into(),
        SCAN.into(),
        QUANTIZE.into(),
        indexed(false),
        indexed(true),
        SHOW_DEPTH.into(),
    ]
}

const SHOW_DEPTH: &str = r#"
import bevy_pbr::render::forward_io::VertexOutput;
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var depth_image: texture_depth_2d;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var depth_sampler: sampler_comparison;

@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(input.uv * vec2<f32>(textureDimensions(depth_image)));
    return vec4<f32>(vec3<f32>(textureLoad(depth_image, pixel, 0)), 1.0);
}
"#;

const ENAMEL: &str = r#"
import bevy_pbr::render::{
    forward_io::VertexOutput, mesh_view_bindings::globals, mesh_functions::get_tag
};
@group(3) @binding(0) var<uniform> tint: vec4<f32>;
@group(3) @binding(1) var pattern: texture_2d<f32>;
@group(3) @binding(2) var tex_sampler: sampler;

@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let uv = input.uv;
    var color = textureSample(pattern, tex_sampler, uv).rgb;
    @if(LAB_RED)
    color = vec3(1.0, 0.055, 0.023);
    @if(LAB_BLUE)
    color = tint.rgb;
    @if(LAB_SCREEN)
    color = textureSample(pattern, tex_sampler, fract(input.position.xy / 256.0)).rgb;
    @if(LAB_TIME) {
        let t = globals.time;
        let p = uv * 2.0 - 1.0;
        let wave = length(p + 0.24 * vec2(cos(t), sin(t))) * 18.0 - t * 3.0;
        color = 0.52 + 0.47 * cos(vec3(0.0, 2.1, 4.2) + wave + sin(7.0 * p.x + t));
    }
    @if(LAB_TAGS) {
        let id = get_tag(input.instance_index);
        let phase = f32(id % 15u) * 0.37 + f32(id / 15u) * 0.53;
        color = 0.54 + 0.46 * cos(vec3(0.0, 2.1, 4.2) + phase);
    }
    let light = 0.52 + 0.48 * dot(normalize(input.world_normal), normalize(vec3(0.4, 0.6, 0.8)));
    return vec4(color * light, 1.0);
}
"#;

const GRADIENT: &str = r#"
import bevy_pbr::render::mesh_functions::{get_world_from_local, mesh_position_local_to_clip};
@group(3) @binding(0) var<uniform> gain: vec4<f32>;
struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}
@vertex
fn vertex(@builtin(instance_index) id: u32, @location(0) position: vec3<f32>,
          @location(1) corner: vec4<f32>) -> Varyings {
    let clip = mesh_position_local_to_clip(get_world_from_local(id), vec4(position, 1.0));
    return Varyings(clip, corner);
}
@fragment
fn fragment(input: Varyings) -> @location(0) vec4<f32> {
    return input.color * gain;
}
"#;

const TEXTURE_ARRAY: &str = r#"
import bevy_pbr::render::{forward_io::VertexOutput, mesh_functions::get_tag};
@group(3) @binding(0) var patterns: texture_2d_array<f32>;
@group(3) @binding(1) var tex_sampler: sampler;
@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let layer = get_tag(input.instance_index);
    let c = textureSample(patterns, tex_sampler, input.uv, i32(layer)).rgb;
    return vec4(c * (0.55 + 0.45 * abs(input.world_normal.z)), 1.0);
}
"#;

const BUFFER: &str = r#"
import bevy_pbr::render::{forward_io::VertexOutput, mesh_functions::get_tag};
@group(3) @binding(0) var<storage, read> colors: array<vec4<f32>>;
@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let color = colors[get_tag(input.instance_index)].rgb;
    let light = 0.63 + 0.35 * dot(input.world_normal, vec3(0.0, 0.65, 0.74));
    return vec4(color * light, 1.0);
}
"#;

const PREPASS: &str = r#"
import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::globals;
import bevy_pbr::prepass::utils::{prepass_normal, prepass_depth};
@group(3) @binding(0) var<uniform> mode: u32;
@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    @if(DEPTH_PREPASS && NORMAL_PREPASS) {
        if mode == 4u { return vec4(0.0); }
        let depth = prepass_depth(input.position, 0u);
        if depth > 0.0 {
            @if(MOTION_VECTOR_PREPASS) {
                if mode == 3u {
                    let motion = bevy_pbr::prepass::utils::prepass_motion_vector(input.position, 0u);
                    return vec4(motion / max(globals.delta_time, 0.00001), 0.0, 1.0);
                }
            }
            let shade = clamp((depth - 0.009) * 94.0, 0.0, 1.0);
            let normal = prepass_normal(input.position, 0u) * 0.5 + 0.5;
            let show_depth = mode == 1u || (mode == 0u && input.uv.x > 0.5);
            return vec4(select(normal, vec3(shade), show_depth), 1.0);
        }
    }
    return vec4(0.0);
}
"#;

const POSTERIZE: &str = r#"
import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;
override LEVELS: f32 = 2.0;
@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let v = clamp(1.0 - length(input.uv - vec2(0.39, 0.34)) * 1.25, 0.0, 1.0);
    let shade = round(v * (LEVELS - 1.0)) / (LEVELS - 1.0);
    return vec4(mix(vec3(0.03, 0.1, 0.3), vec3(0.99, 0.65, 0.14), shade), 1.0);
}
"#;

const TEXTILE: &str = r#"
import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;
@group(2) @binding(0) var pattern: texture_2d<f32>;
@group(2) @binding(1) var tex_sampler: sampler;
@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let uv = abs(fract(input.uv * vec2(2.0, 1.0)) * 2.0 - 1.0);
    return textureSample(pattern, tex_sampler, uv);
}
"#;

const SCAN: &str = r#"
import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;
import bevy_sprite_render::sprite_mesh::functions::sample_final_color;
@group(2) @binding(100) var<uniform> settings: vec4<f32>;
@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let color = sample_final_color(input.uv, input.instance_index);
    let gain = settings.y + 0.34 * sin(input.position.y * 6.283185 / settings.x);
    if settings.z > 0.0 {
        let cell = floor(input.uv * 80.0);
        let noise = fract(sin(dot(cell, vec2(12.9898, 78.233))) * 43758.5453);
        if noise < settings.z { discard; }
        if noise < settings.z + 0.05 { return vec4(1.0, 0.45, 0.08, color.a); }
    }
    return vec4(color.gbr * gain, color.a);
}
"#;

const QUANTIZE: &str = r#"
import bevy_pbr::render::{
    forward_io::VertexOutput, mesh_bindings::mesh,
    pbr_fragment::pbr_input_from_standard_material, pbr_functions::apply_pbr_lighting
};
@if(BINDLESS) {
    @group(3) @binding(100) var<storage> lookup: array<u32>;
    @group(3) @binding(101) var<storage> settings: array<vec4<f32>>;
}
@else
    @group(3) @binding(50) var<uniform> settings: vec4<f32>;
@fragment
fn fragment(input: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let surface = pbr_input_from_standard_material(input, front);
    let lit = apply_pbr_lighting(surface);
    @if(BINDLESS)
    let slot = mesh[input.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    @if(BINDLESS)
    let levels = settings[lookup[slot]].x;
    @else
    let levels = settings.x;
    let bands = floor(lit.rgb * levels + 0.5) / levels;
    return vec4(bands + 0.07 * surface.material.base_color.rgb, lit.a);
}
"#;

fn indexed(flat: bool) -> String {
    let (io, group, slot) = if flat {
        (
            "import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, bindings::mesh};",
            "2",
            "mesh[input.instance_index].material_bind_group_slot",
        )
    } else {
        (
            "import bevy_pbr::render::{forward_io::VertexOutput, mesh_bindings::mesh};",
            "3",
            "mesh[input.instance_index].material_and_lightmap_bind_group_slot & 0xffffu",
        )
    };
    r#"
IO_IMPORT
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};
@if(BINDLESS) {
    struct Indices { tint: u32, image: u32, filtering: u32, }
    @group(GROUP) @binding(0) var<storage> lookup: array<Indices>;
    @group(GROUP) @binding(10) var<storage> tints: array<vec4<f32>>;
}
@else {
    @group(GROUP) @binding(0) var<uniform> tint: vec4<f32>;
    @group(GROUP) @binding(1) var pattern: texture_2d<f32>;
    @group(GROUP) @binding(2) var tex_sampler: sampler;
}
@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    var color: vec3<f32>;
    @if(BINDLESS) {
        let entry = lookup[SLOT];
        color = textureSample(bindless_textures_2d[entry.image],
                              bindless_samplers_filtering[entry.filtering], input.uv).rgb
                  * (0.35 + tints[entry.tint].rgb);
    }
    @else
    color = textureSample(pattern, tex_sampler, input.uv).rgb * (0.35 + tint.rgb);
    return vec4(color * (0.6 + 0.4 * abs(input.world_normal.z)), 1.0);
}
"#
    .replace("IO_IMPORT", io)
    .replace("GROUP", group)
    .replace("SLOT", slot)
}
