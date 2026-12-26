pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "button" => "Hover, press or focus the button to count activations.",
        "ui_drag_and_drop" => "Drag a numbered tile to an empty slot or onto another tile to swap them.",
        "vertical_slider" => "Drag the sliders or click their tracks to snap to whole percentages.",
        "scroll" => "Scroll a list to its edge to scroll the panel. Ctrl + wheel moves sideways.",
        "drag_to_scroll" => "Drag the list up or down. Use Up / Down to change the UI scale.",
        "scrollbars" => "Drag the thumb, click the track to page or use the wheel over the list.",
        "headless_tree" => "Expand folders and select entries in the scene tree.",
        "headless_split_pane" => "Drag the divider to resize the two panes.",
        "headless_tabs" => "Switch tabs by clicking or using the arrow keys.",
        "dock" => "Drop tabs at an edge to split or center to merge. Drag dividers. N note, S split, W close, R reset.",
        "standard_widgets" => "Choose Drag, Step or Snap for slider track clicks. D toggles all controls.",
        "standard_widgets_observers" => "Click the button or checkbox, or drag the slider to see events. D toggles all controls.",
        "tab_navigation" => "Use Tab and Shift+Tab to cycle past a disabled control.",
        "directional_navigation" => "Move with arrows or the D-pad; activate with Space or the south button.",
        "directional_navigation_overrides" => "Use arrows or the D-pad to follow custom routes across the grid edges.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
