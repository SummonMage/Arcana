//! Pair the live input readout with the starter's physical button indicators.
use serde_json::{json, Value};

pub(super) fn starter(id: &str) -> Option<Value> {
    let mut operations = Vec::new();
    let indicator = |operations: &mut Vec<Value>,
                     x: f32,
                     y: f32,
                     size: [f32; 3],
                     color: [f32; 3],
                     controls: Value| {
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
    let (input, text) = match id {
        "keyboard_input_events" => {
            for (i, key) in ["KeyD", "KeyF", "KeyJ", "KeyK"].iter().enumerate() {
                indicator(
                    &mut operations,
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
            ("keyboard_events", "D  F  J  K   |   Press to lower each key, release to lift it. All keys appear below.")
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
            indicator(&mut operations, -1., 0., needle, cyan, json!({"bindings":preview}));
            indicator(&mut operations, 1., 0., needle, amber, json!({"bindings":shortcut}));
            ("modifiers", "Shift + A turns blue. Ctrl + Shift + A also turns gold.")
        }
        "mouse_input" => {
            indicator(
                &mut operations,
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
            ("mouse", "Left mouse: press to enlarge, hold to spin, release to shrink. Move and scroll to see deltas.")
        }
        "mouse_input_events" => {
            for (i, key) in ["MouseLeft", "MouseMiddle", "MouseRight"]
                .iter()
                .enumerate()
            {
                for (trigger, y, color) in [("pressed", 0.85, cyan), ("released", -0.85, amber)] {
                    indicator(
                        &mut operations,
                        (i as f32 - 1.) * 1.6,
                        y,
                        needle,
                        color,
                        json!({"bindings":[{"key":key,"trigger":trigger,"rotate":[0,0,-30]}]}),
                    );
                }
            }
            ("mouse_events", "Left / middle / right mouse: blue needles count presses, gold needles count releases. Move, scroll or use trackpad gestures.")
        }
        "char_input_events" => ("characters", "Type characters to inspect logical key presses, including repeats. Non-character keys are ignored."),
        "mouse_grab" => ("mouse_grab", "Space: lock and hide the cursor. Escape: release and show it."),
        "touch_input" => ("touch", "Touch and drag with one or more fingers to track each contact. Lift to see releases."),
        "touch_input_events" => ("touch_events", "Touch, drag and lift. Each event shows the contact ID, phase and position."),
        "gamepad_input" => ("gamepad", "Connect a gamepad. Press and release South, move the left stick horizontally or squeeze the right trigger."),
        "gamepad_input_events" => ("gamepad_events", "Connect or disconnect a gamepad, press buttons and move the sticks to see the event stream."),
        "gamepad_rumble" => ("gamepad_rumble", "For 5s: North adds 10% strong, East runs both at maximum, West runs 50% strong and 25% weak. South runs 25% weak for 0.5s. Start stops rumble."),
        _ => return None,
    };
    if operations.is_empty() {
        // Input-only monitors still live on a native mesh, like bound controls.
        indicator(&mut operations, 0., 0., [3.5, 0.06, 0.1], cyan, json!({}));
    }
    operations[0]["components"][2]["data"]["input"] = json!(input);
    operations.push(json!({"op":"createEntity","id":"demo-guide","components":[
        {"kind":"BevyHud","data":{"items":[{"text":text,"width":390,"font_size":18}]}}
    ]}));
    Some(Value::Array(operations))
}
