pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "feathers_gallery" => "Try the buttons, checkbox, toggle switch and gain slider.",
        "feathers_system_fonts" => "Compare system UI, serif and monospace in Feathers labels.",
        "feathers_fallback_fonts" => "Compare the bundled font with a multilingual fallback list.",
        "feathers_counter" => "Use the Feathers buttons to subtract or add one.",
        "feathers_dock" => "Select a tab or drag it to the other pane header.",
        "feathers_number_input" => "Drag the values or type a number to compare decimal precision.",
        "testbed_feathers" => "Compare normal, selected and disabled controls with Tab.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
