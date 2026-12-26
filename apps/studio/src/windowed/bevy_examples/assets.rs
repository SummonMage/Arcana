pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "alter_mesh" => "Stretch a shared mesh by editing its vertex positions.",
        "alter_sprite" => "Recolor a sprite pixel through its image handle.",
        "asset_decompression" => "Expand a run-length encoded RON asset into a nested loader (RLE, not gzip).",
        "asset_loading" => "Load the same PNG twice and compare cached handles.",
        "asset_processing" => "Transform a scratch image and encode the result as PNG in memory.",
        "asset_saving" => "Save a procedural image to PNG and load it back from memory.",
        "asset_saving_with_subassets" => "Save a labeled child in RON and recover its handle on load.",
        "asset_settings" => "Compare default and nearest sampling on two in-memory PNGs.",
        "custom_asset" => "Deserialize a custom RON asset through Bevy’s asset server.",
        "custom_asset_loader" => "Read one RON file as a typed asset and as raw bytes.",
        "custom_asset_reader" => "Count reads through a custom memory-backed asset reader.",
        "embedded_asset" => "Load a compiled-in RON value from the embedded source.",
        "extra_asset_source" => "Resolve identical paths in two independent memory sources.",
        "generated_assets" => "Generate a texture asynchronously without a source file.",
        "hot_asset_reloading" => "Replace in-memory RON and request a reload on the original handle.",
        "multi_asset_sync" => "Release a shared completion guard after two PNG loads.",
        "repeated_texture" => "Pair a repeating image sampler with tiled material UVs.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
