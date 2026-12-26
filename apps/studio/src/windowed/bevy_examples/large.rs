pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "bevy_city" => "Bevy City • ARCANA_BEVY_CITY or procedural skyline fallback",
        "bistro" => "Bistro • ARCANA_BISTRO • Space tour • 1–3 views • B benchmark • I log pose",
        "caldera_hotel" => "Hotel • ARCANA_CALDERA_HOTEL • 1–3 views • B benchmark • I log pose",
        "zero_day" => "Zero Day • ARCANA_ZERO_DAY • C flythrough / free • raster (no Solari)",
        "mipmap_generator" => "CPU mipmaps • base level only (left) vs trilinear filtering (right)",
        "mipmap_generator:load_gltf" => {
            "Model texture mips • ARCANA_MIPMAP_GLTF or procedural UV fallback"
        }
        "mipmap_generator:test_compression" => "Mipmaps • RGBA8 left vs BC1 or RGB565 right",
        "mipmap_generator:test_image" => "Generated test image • false color by mip level (right)",
        _ => return None,
    };
    let controls = "Hover • WASD move • QE height • Shift fast • right drag look • R reset";
    Some(super::lab(id, &format!("{caption}\n{controls}")))
}
