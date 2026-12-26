pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "button" => "Hover, press or focus the button to count activations.",
        "ui_drag_and_drop" => "Drag a numbered tile onto another to swap them.",
        "vertical_slider" => "Drag the sliders or click their tracks to set the levels.",
        "scroll" => "Roll the wheel over the list to scroll.",
        "drag_to_scroll" => "Grab the list and drag it up or down.",
        "scrollbars" => "Drag the scrollbar thumb or click the track to page.",
        "headless_tree" => "Expand folders and select entries in the scene tree.",
        "headless_split_pane" => "Drag the divider to resize the two panes.",
        "headless_tabs" => "Switch tabs by clicking or using the arrow keys.",
        "dock" => "Drag tabs between docks or resize them with the divider.",
        "standard_widgets" => "Try the button, checkbox, radio group and level slider.",
        "standard_widgets_observers" => "Change the controls and watch their widget events.",
        "tab_navigation" => "Use Tab and Shift+Tab to cycle past a disabled control.",
        "directional_navigation" => "Move focus with the arrows and press Space to activate.",
        "directional_navigation_overrides" => "Follow custom arrow-key routes across the grid edges.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
