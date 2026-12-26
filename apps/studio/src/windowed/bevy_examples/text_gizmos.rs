//! Editable Simplex strokes. Flat examples face a fixed camera in the XY plane.
use serde_json::{json, Value};

fn at(position: [f32; 3]) -> Value {
    json!({"kind":"Transform","data":{"translation":position}})
}

fn label(text: &str, size: f32, anchor: [f32; 2], color: [f32; 3]) -> Value {
    json!({"kind":"BevyGizmo","data":{
        "kind":"text","text":text,"size":size,"anchor":anchor,"color":color
    }})
}

fn glyphs() -> String {
    (32u8..=126).collect::<Vec<_>>().chunks(11)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect::<Vec<_>>().join("\n")
}

pub(super) fn starter(id: &str) -> Option<Value> {
    let mut ops = Vec::new();
    let mut spawn = |components: Value| {
        ops.push(json!({"op":"createEntity","id":format!("stroke-{}",ops.len()),
            "components":components}));
    };
    let white = [1.; 3];
    let center = [0.; 2];
    let eye = match id {
        "anchored_text_gizmos" => {
            for (name, x, y, color) in [
                ("left", -0.5, 0., [1., 0., 0.]),
                ("right", 0.5, 0., [1., 0.65, 0.]),
                ("center", 0., 0., [1., 1., 0.]),
                ("top", 0., 0.5, [0., 1., 0.]),
                ("bottom", 0., -0.5, [0., 0., 1.]),
            ] {
                let pivot = at([3.5 * x, 3.5 * y, 0.]);
                spawn(json!([pivot, label("+", 0.12, center, white)]));
                spawn(json!([pivot, label(name, 0.25, [x, y], color),
                    {"kind":"BevyMotion","data":{"spin":{
                        "axis":[0,0,1],"degrees_per_second":1_f32.to_degrees()
                    }}}]));
            }
            [0., 0., 6.]
        }
        "text_gizmos_font" => {
            spawn(json!([at([0.; 3]), label(&glyphs(), 0.4, center, white)]));
            [0., 0., 7.5]
        }
        "2d_text_gizmos" => {
            let colors = [[1.,0.,0.], [0.,1.,0.], [0.,0.,1.], [1.,1.,0.]];
            for i in 0..50 {
                let x = -8. + (i % 5) as f32 * 2.5;
                let y = 2. - (i / 5) as f32 * 0.5;
                let mut pose = at([x, y, 0.]);
                pose["data"]["rotation"] = json!(bevy::prelude::Quat::from_rotation_z(
                    2_f32.to_radians()).to_array());
                spawn(json!([pose,label(&format!("label {i}"),0.25,center,colors[i%4])]));
            }
            spawn(json!([at([-3.,4.,0.]),label("lxgh",1.5,center,white)]));
            spawn(json!([at([-3.,-4.,0.]),label("a\tb\tcd\tef",0.5,center,white)]));
            spawn(json!([at([6.,0.,0.]),label(&glyphs(),0.3,center,white)]));
            [0., 0., 13.1]
        }
        "3d_text_gizmos" => {
            for (name, y, angle, speed, color) in [
                ("Hello", 1.5, 0., -0.2_f32, [1.,0.,0.]),
                ("Text", 0., 0.25, 0.2, [1.,0.65,0.]),
                ("Gizmos", -1.5, -0.5, -0.2, [1.,1.,0.]),
            ] {
                let mut pose = at([0., y, 0.]);
                pose["data"]["rotation"] = json!(bevy::prelude::Quat::from_rotation_y(angle).to_array());
                spawn(json!([pose,label(name,1.,center,color),
                    {"kind":"BevyMotion","data":{"spin":{
                        "axis":[0,1,0],"degrees_per_second":speed.to_degrees()
                    }}}]));
            }
            [0., 0., 7.]
        }
        _ => return None,
    };
    spawn(json!([at(eye),{"kind":"BevyCamera","data":{"rig":"look_at_origin"}}]));
    Some(Value::Array(ops))
}
