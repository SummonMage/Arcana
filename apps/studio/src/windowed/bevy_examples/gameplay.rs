pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "alien_cake_addict" => "Move the little visitor with the arrows to collect slices of cake.",
        "breakout" => "Press Space to launch. Steer with Left and Right to harvest the canopy.",
        "contributors" => "Click a moving badge to meet a member of the fictional flight crew.",
        "desk_toy" => "Move the pointer inside the transparent window to attract the firefly.",
        "game_menu" => "Open Settings, change the signal color, then return and play.",
        "loading_screen" => "Press 1 or 2 to load an island. Walk to the beacon with the arrows.",
        "mines" => "Click to scan, right-click to flag a mine. Press R to restart.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}

#[cfg(test)]
mod tests {
    #[test]
    fn routes_only_game_starters() {
        for id in [
            "alien_cake_addict",
            "breakout",
            "contributors",
            "desk_toy",
            "game_menu",
            "loading_screen",
            "mines",
        ] {
            assert!(super::starter(id).is_some(), "{id}");
        }
        assert!(super::starter("other").is_none());
    }
}
