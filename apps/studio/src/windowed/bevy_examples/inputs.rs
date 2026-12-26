//! Visualize button states and edges instead of printing them to a console.
use serde_json::{json, Value};

pub(super) fn starter(id: &str) -> Option<Value> {
    let mut operations = Vec::new();
    let mut indicator = |x: f32, y: f32, size: [f32; 3], color: [f32; 3], controls: Value| {
        let index = operations.len();
        operations.push(
            json!({"op":"createEntity","id":format!("demo-{index}"),"components":[
                {"kind":"Transform","data":{"translation":[x,y,0],"scale":size}},
                {"kind":"BevyMesh","data":{"shape":"cuboid","color":color,"unlit":true}},
                {"kind":"BevyControls","data":controls}
            ]}),
        );
    };
    let cyan = [0.18, 0.82, 1.0];
    let amber = [1.0, 0.58, 0.12];
    let needle = [0.18, 1.3, 0.18];
    let text = match id {
        "keyboard_input_events" => {
            for (i, key) in ["KeyD", "KeyF", "KeyJ", "KeyK"].iter().enumerate() {
                indicator(
                    i as f32 - 1.5,
                    0.0,
                    [0.85, 1.25, 0.4],
                    if i < 2 { cyan } else { amber },
                    json!({"bindings":[
                        {"key":key,"trigger":"pressed","translate":[0,-0.5,0]},
                        {"key":key,"trigger":"released","translate":[0,0.5,0]}
                    ],"translation_bounds":{"min":[-2,-0.5,0],"max":[2,0,0]}}),
                );
            }
            "D  F  J  K   |   Press to lower each key, release to lift it."
        }
        "keyboard_modifiers" => {
            let mut preview = Vec::new();
            let mut shortcut = Vec::new();
            for shift in ["ShiftLeft", "ShiftRight"] {
                preview.push(
                    json!({"key":"KeyA","chord":[shift],"trigger":"pressed","rotate":[0,0,-30]}),
                );
                for ctrl in ["ControlLeft", "ControlRight"] {
                    shortcut.push(json!({"key":"KeyA","chord":[ctrl,shift],"trigger":"pressed","rotate":[0,0,30]}));
                }
            }
            indicator(-1., 0., needle, cyan, json!({"bindings":preview}));
            indicator(1., 0., needle, amber, json!({"bindings":shortcut}));
            "Shift + A turns blue. Ctrl + Shift + A also turns gold in the player (Studio reserves Ctrl)."
        }
        "mouse_input" => {
            indicator(
                0.,
                0.,
                [0.5, 1.5, 0.5],
                cyan,
                json!({"bindings":[
                    {"key":"MouseLeft","trigger":"pressed","scale":0.5},
                    {"key":"MouseLeft","trigger":"held","rotate":[0,0,-120]},
                    {"key":"MouseLeft","trigger":"released","scale":-0.5}
                ],"scale_bounds":[0.5,2.2]}),
            );
            "Left mouse: press to enlarge, hold to spin, release to shrink."
        }
        "mouse_input_events" => {
            for (i, key) in ["MouseLeft", "MouseMiddle", "MouseRight"]
                .iter()
                .enumerate()
            {
                for (trigger, y, color) in [("pressed", 0.85, cyan), ("released", -0.85, amber)] {
                    indicator(
                        (i as f32 - 1.) * 1.6,
                        y,
                        needle,
                        color,
                        json!({"bindings":[{"key":key,"trigger":trigger,"rotate":[0,0,-30]}]}),
                    );
                }
            }
            "Left / middle / right mouse: blue needles count presses, gold needles count releases."
        }
        _ => return None,
    };
    operations.push(json!({"op":"createEntity","id":"demo-guide","components":[
        {"kind":"BevyHud","data":{"items":[{"text":text,"width":390,"font_size":18}]}}
    ]}));
    Some(Value::Array(operations))
}
