pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "reflection" => "Read and edit a field by its reflected path.",
        "serialization" => "Round-trip a reflected pilot through JSON without serde derives.",
        "custom_attributes" => "Check a fuel value against its reflected range.",
        "annotations" => "Read custom tooltip and step annotations for a speed control.",
        "dynamic_types" => "Patch just the fuel field with a DynamicStruct.",
        "function_reflection" => "Call a reflected function and test invalid arguments.",
        "generic_reflection" => "Inspect a generic parameter and its concrete field type.",
        "reflection_types" => "Walk a reflected struct and list its field types.",
        "type_data" => "Construct a default pilot through registered type data.",
        "mutation_by_reflection" => "Change an ECS component through its type ID and field path.",
        "auto_register_static" => "Look up a derived type in Bevy’s automatic startup registry.",
        "world_serialization" => "Save an ECS world to RON and restore it into a fresh world.",
        "bsn" => "Spawn two BSN buttons and simulate pointer presses on their observers.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
