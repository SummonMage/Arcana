pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    (id == "bevy_mobile_example").then(|| {
        super::lab(
            id,
            "Tap Play tone or press Space to bounce the cube and hear a short tone.",
        )
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_portable_scene_has_a_starter() {
        let scene = super::starter("bevy_mobile_example").unwrap();
        assert_eq!(
            scene[0]["components"][0]["data"]["id"],
            "bevy_mobile_example"
        );
        assert!(super::starter("bevy_mobile_example:bin").is_none());
    }
}
