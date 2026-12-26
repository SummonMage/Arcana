pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "feathers_gallery" => "Try the buttons, checkbox, toggle switch and gain slider.",
        "feathers_system_fonts" => "Compare system UI, serif and monospace in Feathers labels.",
        "feathers_fallback_fonts" => "Compare the bundled font with a multilingual fallback list.",
        "feathers_counter" => "Use the Feathers buttons to subtract or add one.",
        "feathers_dock" => "Select a tab or drag it to the other pane header.",
        "feathers_number_input" => "Type a number, then use - or + to step by 1 or 0.01.",
        "testbed_feathers" => "Space cycles buttons, checkboxes, radios, switches and sliders, including disabled states.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
