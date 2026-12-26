pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "bevy_mobile_example" => "Tap Play tone or press Space to bounce the cube and hear a short tone.",
        "bevy_mobile_example:bin" => "Standalone mobile entry preview • Tap Play tone. Native iOS launch requires an Apple target.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}

#[cfg(test)]
mod tests {
    #[test]
    fn both_entry_points_keep_their_catalogue_ids() {
        for id in ["bevy_mobile_example", "bevy_mobile_example:bin"] {
            let scene = super::starter(id).unwrap();
            assert_eq!(scene[0]["components"][0]["data"]["id"], id);
        }
    }
}
