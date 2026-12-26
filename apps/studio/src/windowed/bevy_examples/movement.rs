//! Editable movement and timing examples, using the player's native playback tracks.
use serde_json::{json, Value};

pub(super) fn starter(id: &str) -> Option<Value> {
    let mut ops = Vec::new();
    let mut ball = |position: [f32; 3], track: Value| {
        let index = ops.len();
        let color = if index == 0 { [0.12, 0.6, 1.] } else { [1., 0.58, 0.08] };
        let size = if index == 0 { 0.8 } else { 0.6 };
        ops.push(json!({"op":"createEntity","id":format!("example-{index}"),"components":[
            {"kind":"Transform","data":{"translation":position,"scale":[size,size,size]}},
            {"kind":"BevyMesh","data":{"shape":"sphere","color":color}},
            {"kind":"BevyPlayback","data":track}
        ]}));
    };
    let caption = match id {
        "smooth_follow" => {
            ball([-2.,0.,0.], json!({"mode":"jump","seconds":2}));
            ball([2.,0.,0.], json!({"mode":"follow","target":"example-0","decay":2}));
            "Gold follows the blue target • Edit decay to change the response"
        }
        "timers" => {
            ball([-2.,0.85,0.], json!({"mode":"timer","seconds":5,"repeating":false}));
            ball([-2.,-0.85,0.], json!({"mode":"timer","seconds":2,"repeating":true}));
            "Blue: once after 5 s • Gold: repeats every 2 s"
        }
        "virtual_time" => {
            ball([0.,0.85,0.], json!({"mode":"clock","source":"real"}));
            ball([0.,-0.85,0.], json!({"mode":"clock","source":"virtual"}));
            "Blue: real • Gold: virtual (starts at 2×) • Space: pause • Up/Down: speed"
        }
        "time" => {
            ball([0.;3], json!({"mode":"clock","source":"comparison"}));
            "Real, virtual and fixed timestamps in the log"
        }
        "fixed_timestep" => {
            ball([0.;3], json!({"mode":"clock","source":"fixed"}));
            "FixedUpdate and frame timestamps in the log"
        }
        "physics_in_fixed_timestep" => {
            ball([0.;3], json!({"mode":"physics","speed":2}));
            "WASD: move • Fixed physics steps with interpolated rendering"
        }
        _ => return None,
    };
    ops.push(json!({"op":"createEntity","id":"example-caption","components":[
        {"kind":"BevyHud","data":{"items":[{"anchor":"top_center","text":caption,
            "font_size":18,"padding":10,"width":540,"align":"center","background":[0.02,0.04,0.08,0.8]}]}}
    ]}));
    Some(Value::Array(ops))
}
