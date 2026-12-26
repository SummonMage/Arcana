pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "alter_mesh" => "Space swaps the right shape. Enter doubles or halves the shared cube vertices.",
        "alter_sprite" => "Space: change one image handle | Enter: edit the shared image.",
        "asset_decompression" => "Decompress a gzip stream and render the PNG decoded by Bevy’s image loader.",
        "asset_loading" => "Load a scene from disk and render two objects sharing their mesh and material.",
        "asset_processing" => "Change a local source file and watch Bevy regenerate the processed value.",
        "asset_saving" => "Left/right drag: paint/erase | 1–9: color | F5: save PNG | R: reload.",
        "asset_saving_with_subassets" => "Click to add boxes, drag to move, hold right to recolor. F5 saves a new scene; F6 or R reloads it with labeled images.",
        "asset_settings" => "Compare nearest filtering on the left with linear filtering on the right.",
        "custom_asset" => "Deserialize a custom RON asset through Bevy’s asset server.",
        "custom_asset_loader" => "Read one RON file as a typed asset and as raw bytes.",
        "custom_asset_reader" => "Track the sprite’s image request through a custom asset reader.",
        "embedded_asset" => "Display a sprite from an embedded PNG.",
        "extra_asset_source" => "Load a sprite from a separate named asset source.",
        "generated_assets" => "Watch the asynchronous cone and the torus with a reserved mesh handle appear.",
        "hot_asset_reloading" => "Set ARCANA_HOT_GLTF to a local asset path and edit the model to reload it.",
        "multi_asset_sync" => "Wait for all three scene files before displaying the group.",
        "repeated_texture" => "One image repeats six times across and three times down on a single quad.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
