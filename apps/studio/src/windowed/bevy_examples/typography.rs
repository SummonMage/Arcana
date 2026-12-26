pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "text_debug" => "Type to inspect the shaped glyphs, lines and bounds of a text block.",
        "strikethrough_and_underline" => "Compare colored decorations on whole lines and spans.",
        "letter_spacing" => "Compare tracking in pixels and rem on the same phrase.",
        "text_wrap_debug" => "Use the arrow keys to compare four line-breaking rules.",
        "font_query" => "Compare style, width and weight requests within one installed family.",
        "font_weights" => "Compare weight requests from thin to black in one family.",
        "font_variations" => "Sample the axis range of an installed variable font.",
        "font_atlas_debug" => "Type to add glyphs and inspect their live texture atlas.",
        "generic_font_families" => "See how generic families resolve on this system.",
        "system_fonts" => "Page through installed families with the left and right arrows.",
        "inline_image" => "Images sit between text spans and wrap with the sentence.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
