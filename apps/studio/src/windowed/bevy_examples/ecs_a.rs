pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "ecs_guide" => "Players earn points each round until one reaches the winning score.",
        "change_detection" => "Compare score and round changes after equal and unequal writes.",
        "callbacks" => "Two popups carry different registered callbacks for the same trigger.",
        "component_hooks" => "Adding and removing a key binding updates an index through hooks.",
        "custom_executor" => "A tracing executor records the boundaries of an ordered system run.",
        "custom_schedule" => "Insert a custom startup stage and a scoring stage after Update.",
        "extraction" => "Extract a position into a second world without copying game state.",
        "custom_query_param" => "Derived query data and a filter select players for a bonus.",
        "dynamic" => "Register a score by layout, insert values and query by runtime component ID.",
        "message" => "Damage messages pass through armor before two independent readers see them.",
        "entity_disabling" => "Click a shape to disable it and remove it from the ordinary query. Space restores all shapes.",
        "generic_system" => "Reuse one cleanup system with separate menu and level markers.",
        "hierarchy" => "A child follows a moving parent and despawns with it.",
        "immutable_components" => "Replacing an immutable position updates a spatial index.",
        "iter_combinations" => "Each pair of bodies exchanges equal and opposite impulses once.",
        "one_shot_systems" => "Press A or B to run its registered system once per press.",
        "parallel_query" => "Watch the sprites update in parallel and bounce off the edges.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
