pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "bevy_city" => "Bevy City • ARCANA_BEVY_CITY or procedural skyline fallback",
        "bistro" => "Bistro • ARCANA_BISTRO or procedural café fallback",
        "caldera_hotel" => "Caldera Hotel • ARCANA_CALDERA_HOTEL or procedural resort fallback",
        "zero_day" => "Zero Day • ARCANA_ZERO_DAY or procedural hangar fallback",
        "mipmap_generator" => "CPU mipmaps • base level only (left) vs trilinear filtering (right)",
        "mipmap_generator:load_gltf" => {
            "Generated mip texture on ARCANA_MIPMAP_GLTF or procedural UV study fallback"
        }
        "mipmap_generator:test_compression" => {
            "Mipmaps • original (left) vs in-memory RGB565 round trip (right)"
        }
        "mipmap_generator:test_image" => "Generated test image • false color by mip level (right)",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
