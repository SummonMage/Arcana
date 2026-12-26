pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "ime_support" => "Compose with your system IME and watch preedit and commit events",
        "text_input" => "Tab between fields and press Enter to submit",
        "editable_text_filter" => "Enter up to eight hexadecimal digits",
        "multiline_text_input" => "Edit, select and scroll through wrapped lines",
        "multiple_text_inputs" => "Tab through aligned fields and compare their live values",
        "virtual_keyboard" => "Type with the on-screen keys or your physical keyboard",
        "viewport_node" => "Drag the cube to spin it or right-drag the viewport to move it",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
