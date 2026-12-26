pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "alter_mesh" => "Stretch a shared mesh by editing its vertex positions.",
        "alter_sprite" => "Space: change one image handle | Enter: edit the shared image.",
        "asset_decompression" => "Expand a run-length encoded RON asset into a nested loader (RLE, not gzip).",
        "asset_loading" => "Load the same PNG twice and compare cached handles.",
        "asset_processing" => "Change a local source file and watch Bevy regenerate the processed value.",
        "asset_saving" => "Left/right drag: paint/erase | 1–9: color | F5: save PNG | R: reload.",
        "asset_saving_with_subassets" => "Click to add boxes, drag to move, hold right to recolor. F5 saves a new scene; R reloads it with labeled images.",
        "asset_settings" => "Compare default and nearest sampling on two in-memory PNGs.",
        "custom_asset" => "Deserialize a custom RON asset through Bevy’s asset server.",
        "custom_asset_loader" => "Read one RON file as a typed asset and as raw bytes.",
        "custom_asset_reader" => "Count reads through a custom memory-backed asset reader.",
        "embedded_asset" => "Load a compiled-in RON value from the embedded source.",
        "extra_asset_source" => "Resolve identical paths in two independent memory sources.",
        "generated_assets" => "Generate a texture asynchronously without a source file.",
        "hot_asset_reloading" => "Set ARCANA_HOT_GLTF to a local asset path and edit the model to reload it.",
        "multi_asset_sync" => "Release a shared completion guard after two PNG loads.",
        "repeated_texture" => "Pair a repeating image sampler with tiled material UVs.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
