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
        "mutation_by_reflection" => "T: select height · S: select opacity · hold Up / Down to edit the same sprite through reflection.",
        "auto_register_static" => "Look up a derived type in Bevy’s automatic startup registry.",
        "world_serialization" => "Left / Right: edit the amber mesh's X in a temporary RON save · Enter: reload both meshes in place.",
        "bsn" => "Click OK or Cancel in the Bevy Scene Notation dialog to print and display the action.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
