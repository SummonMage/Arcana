//! Allowlisted in-process examples. No paths, shell commands or arbitrary scripts.
use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyLab";
pub const DESCRIBE: &str = r#"BevyLab (one per scene): {"id":"hello_world","caption":"A startup system greets you."}. Use the ID from an installed starter and a caption of 1–256 bytes. For many_lights and many_materials only, grid_size (16–40, default 24) sets the square root of the object count."#;

pub const DEFAULT_GRID_SIZE: u32 = 24;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lab<'a> {
    pub id: &'a str,
    pub caption: &'a str,
    pub grid_size: Option<u32>,
}

pub const IDS: &[&str] = &[
    "hello_world", "custom_loop", "empty", "headless", "plugin", "plugin_group", "without_winit",
    "ecs_guide", "change_detection", "callbacks", "component_hooks", "custom_executor",
    "custom_schedule", "extraction", "custom_query_param", "dynamic", "message", "entity_disabling",
    "generic_system", "hierarchy", "immutable_components", "iter_combinations", "one_shot_systems",
    "parallel_query", "relationships", "removal_detection", "run_conditions", "fallible_params",
    "error_handling", "startup_system", "delayed_commands", "system_piping", "state_scoped",
    "system_closure", "system_param", "nondeterministic_system_order", "observers",
    "observer_propagation", "contiguous_query",
    "states", "sub_states", "computed_states", "custom_transitions", "log_diagnostics",
    "custom_diagnostic", "enabling_disabling_diagnostic", "async_compute", "async_channel_pattern",
    "external_source_external_thread", "reflection", "serialization", "custom_attributes",
    "annotations", "dynamic_types", "function_reflection", "generic_reflection", "reflection_types",
    "type_data", "mutation_by_reflection", "auto_register_static", "world_serialization", "bsn",
    "alter_mesh", "alter_sprite", "asset_decompression", "asset_loading", "asset_processing",
    "asset_saving", "asset_saving_with_subassets", "asset_settings", "custom_asset",
    "custom_asset_loader", "custom_asset_reader", "embedded_asset", "extra_asset_source",
    "generated_assets", "hot_asset_reloading", "repeated_texture", "multi_asset_sync",
    "box_shadow", "display_and_visibility", "overflow", "overflow_clip_margin", "overflow_debug",
    "overflow_transform", "size_constraints", "flex_layout", "fixed_node", "ghost_nodes", "grid",
    "named_grid", "ui_scaling", "ui_transform", "image_node_resizing",
    "font_atlas_debug", "font_query", "font_variations", "font_weights", "generic_font_families",
    "inline_image", "letter_spacing", "strikethrough_and_underline", "system_fonts", "text_debug",
    "text_wrap_debug", "button", "ui_drag_and_drop", "vertical_slider", "scroll", "drag_to_scroll",
    "scrollbars", "headless_tree", "headless_split_pane", "headless_tabs", "dock",
    "standard_widgets", "standard_widgets_observers", "tab_navigation", "directional_navigation",
    "directional_navigation_overrides",
    "animation_events", "animated_mesh", "animated_mesh_control", "animated_mesh_events",
    "blend_graph", "morph_targets", "color_animation", "custom_skinned_mesh", "animation_masks",
    "animated_material", "bounding_2d", "render_primitives", "custom_primitives",
    "bevymark", "bevymark_3d", "many_animated_sprites", "many_buttons", "many_gradients",
    "many_cameras_lights", "many_components", "many_cubes", "many_gizmos", "many_morph_targets",
    "many_lights", "many_materials",
    "many_glyphs", "many_sprites", "many_text2d", "many_text", "transform_hierarchy", "text_pipeline",
    "rotation", "2d_top_down_camera", "custom_projection", "first_person_view_model", "free_camera_controller",
    "2d_screen_shake", "2d_on_ui", "pan_orbit_camera_minimal", "pan_orbit_camera_cad",
    "pan_orbit_camera_ortho", "pan_camera_controller", "clear_color", "multiple_windows",
    "scale_factor_override", "screenshot", "transparent_window", "window_settings",
    "window_drag_move", "window_resizing", "monitor_info", "mesh_picking", "custom_hit_data",
    "simple_picking", "sprite_picking", "debug_picking", "dragdrop_picking", "draggable_slider",
    "mesh_ray_cast", "3d_viewport_to_world", "2d_viewport_to_world",
    "bloom_2d", "cpu_draw", "text2d", "multi_window_text", "mesh2d_repeated_texture",
    "pixel_grid_snap", "dynamic_mip_generation",
    "ui_texture_atlas", "ui_texture_slice", "ui_texture_slice_flip_and_tile",
    "ui_texture_atlas_slice", "ui_material", "ui_target_camera", "render_ui_to_texture",
    "generate_custom_mesh", "billboard", "decal", "parallax_mapping", "texture", "vertex_colors",
    "visibility_range", "anisotropy", "clustered_decals", "clustered_decal_maps", "light_textures",
    "atmospheric_fog", "atmosphere", "fog", "auto_exposure", "bloom_3d", "contact_shadows", "ssao",
    "deferred_rendering", "motion_blur", "order_independent_transparency", "orthographic",
    "shadow_caster_receiver", "transmission", "color_grading", "volumetric_fog", "fog_volumes",
    "scrolling_fog", "pcss", "occlusion_culling", "ssr",
    "lighting", "lightmaps", "mixed_lighting", "irradiance_volumes", "skybox", "reflection_probes",
    "split_screen", "render_to_texture", "audio", "audio_control", "decodable", "soundtrack",
    "spatial_audio_2d", "spatial_audio_3d", "pitch", "play_sound_effect",
    "alien_cake_addict", "breakout", "contributors", "desk_toy", "game_menu", "loading_screen",
    "mines", "context_menu", "fuzzy_search", "debug_frustum_culling", "character_creation",
    "cooldown", "clipboard", "fps_overlay", "diagnostics_overlay", "schedule_data", "infinite_grid",
    "infinite_grid_2d", "custom_inspector_panel", "local_inspector", "testbed_2d", "testbed_3d",
    "testbed_ui", "testbed_text", "shader_defs", "pipeline_constants", "shader_material",
    "shader_material_bindless", "shader_material_2d", "shader_material_2d_bindless",
    "extended_material", "extended_material_bindless", "sprite_material", "shader_prepass",
    "shader_material_screenspace_texture", "automatic_instancing", "animate_shader",
    "array_texture", "storage_buffer", "gpu_component_array_buffer", "custom_vertex_attribute",
    "render_depth_to_texture",
    "ime_support", "text_input", "editable_text_filter", "multiline_text_input",
    "multiple_text_inputs", "virtual_keyboard", "viewport_node",
    "drag_and_drop", "empty_defaults", "logs", "log_layers", "log_layers_ecs", "return_after_run",
    "thread_pool_resources", "no_renderer", "settings", "persisting_window_settings", "two_passes",
    "blur", "camera_sub_view", "rotate_environment_map", "mirror", "light_probe_blending", "pccm",
    "client", "server", "app_under_test", "integration_test", "remote_inspector",
    "headless_renderer", "externally_driven_headless_renderer",
    "system_stepping", "auto_register_static:main",
    "no_std_library", "framepace", "low_power", "window_fallthrough",
    "load_gltf", "load_gltf_extras", "query_gltf_primitives", "edit_material_on_gltf",
    "update_gltf_scene", "gltf_skinned_mesh", "scene_viewer",
    "gltf_extension_blend_graph", "gltf_extension_mesh_2d", "custom_gltf_vertex_attribute",
    "compute_shader_game_of_life", "gpu_readback", "compute_mesh", "fallback_image",
    "bevy_mobile_example", "compressed_image_saver",
    "bevy_mobile_example:bin",
    "many_foxes",
    "specialized_mesh_pipeline", "custom_shader_instancing", "texture_binding_array",
    "manual_material", "fullscreen_material", "deferred_raymarch",
    "feathers_counter", "feathers_number_input",
    "feathers_gallery", "feathers_system_fonts", "feathers_fallback_fonts", "feathers_dock",
    "testbed_feathers",
    "meshlet", "many_meshlet_materials", "hotpatching_systems", "solari", "solari_reflections",
    "render_recovery", "web_asset", "custom_phase_item", "custom_render_phase",
    "mesh_shader_intro",
    "bevy_city", "bistro", "caldera_hotel", "zero_day", "mipmap_generator",
    "mipmap_generator:load_gltf", "mipmap_generator:test_image", "mipmap_generator:test_compression",
];

pub fn parse(data: &Value) -> Option<Lab<'_>> {
    let lab = Lab::deserialize(data).ok()?;
    if data.get("grid_size").is_some()
        && !(matches!(lab.id, "many_lights" | "many_materials")
            && matches!(lab.grid_size, Some(16..=40)))
    {
        return None;
    }
    (IDS.contains(&lab.id) && !lab.caption.trim().is_empty() && lab.caption.len() <= 256)
        .then_some(lab)
}

pub fn valid(data: &Value) -> bool {
    parse(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scene_stress_budget_is_bounded_and_scoped() {
        for id in ["many_lights", "many_materials"] {
            let mut data = json!({"id": id, "caption": "stress"});
            assert!(valid(&data));
            for side in [16, DEFAULT_GRID_SIZE, 40] {
                data["grid_size"] = json!(side);
                assert_eq!(parse(&data).unwrap().grid_size, Some(side));
            }
            for side in [json!(null), json!(15), json!(41), json!(1.5), json!(u64::MAX)] {
                data["grid_size"] = side;
                assert!(!valid(&data));
            }
        }
        assert!(!valid(&json!({"id":"hello_world","caption":"test","grid_size":24})));
    }

    #[test]
    fn only_registered_examples_with_bounded_captions_are_accepted() {
        assert!(valid(&json!({"id":"system_stepping","caption":"Next"})));
        for bad in [
            json!({"id":"unknown","caption":"Next"}),
            json!({"id":"grid","caption":"   "}),
            json!({"id":"grid","caption":"a".repeat(257)}),
            json!({"id":"grid","caption":"Next","command":"run"}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
        let mut scene: crate::Scene = serde_json::from_value(json!({
            "name":"demo", "entities":[{"id":"one","components":[
                {"kind":KIND,"data":{"id":"grid","caption":"Layout"}}
            ]}]
        })).unwrap();
        assert!(crate::validate_scene(&scene).is_valid());
        let mut other = scene.entities[0].clone();
        other.id.0 = "two".into();
        scene.entities.push(other);
        assert!(!crate::validate_scene(&scene).is_valid());
    }
}
