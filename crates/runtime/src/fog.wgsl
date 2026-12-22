// Raster inputs, depth-load helper, and uniform bindings are supplied by Arcana.
@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let depth = scene_depth(vec2<i32>(position.xy));
    // Bevy's reversed-Z depth is zero where only the sky was rendered.
    if depth <= 0.0 {
        discard;
    }
    let uv = (position.xy - params.viewport.xy) / params.viewport.zw;
    let clip = vec4<f32>(2.0 * uv.x - 1.0, 1.0 - 2.0 * uv.y, depth, 1.0);
    let view = params.view_from_clip * clip;
    let distance = length(view.xyz / view.w);
    let optical_depth = params.density * max(distance - params.start_distance, 0.0);
    let opacity = 1.0 - exp(-optical_depth);
    return vec4<f32>(params.color, opacity);
}
