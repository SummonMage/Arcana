//! Multi-entity demonstrations of the native components. Deliberately use
//! scene operations rather than a special renderer for these examples.
use serde_json::{json, Value};

pub(super) fn starter(id: &str) -> Option<Value> {
    let mut ops = Vec::new();
    let mut spawn = |components: Value| {
        ops.push(json!({"op":"createEntity","id":format!("example-{}",ops.len()),"components":components}));
    };
    let at = |x: f32, y: f32, z: f32| json!({"kind":"Transform","data":{"translation":[x,y,z]}});
    let ball = json!({"kind":"BevyMesh","data":{"shape":"sphere","metallic":0.65,"roughness":0.2}});
    match id {
        "depth_of_field" | "custom_post_processing" | "anti_aliasing" | "post_processing" => {
            let camera = match id {
                "depth_of_field" => {
                    json!({"focus_distance":5,"aperture_f_stops":1.4})
                }
                "anti_aliasing" => json!({"fxaa":true}),
                "custom_post_processing" => json!({"chromatic_aberration":0.008}),
                _ => json!({"vignette_intensity":0.35,"sharpen_strength":0.65,"tonemapping":"agx"}),
            };
            spawn(json!([{"kind":"BevyCamera","data":camera}]));
            for i in -2..=2 {
                let x = i as f32;
                spawn(json!([at(x*1.1,0.,-x*1.25),{"kind":"BevyMesh","data":{
                    "shape":"rectangle_frame","color":[0.88,0.94,1],"unlit":true}},
                    {"kind":"BevyMotion","data":{"spin":{"axis":[0,0,1],"degrees_per_second":12}}}]));
            }
        }
        "many_lights" | "rect_light" | "spherical_area_lights" | "shadow_biases" => {
            spawn(
                json!([{"kind":"Transform","data":{"translation":[0,-0.6,0],"scale":[10,1,8]}},
                {"kind":"BevyMesh","data":{"shape":"plane","color":[0.45,0.45,0.45]}}]),
            );
            for x in [-1.5, 0., 1.5] {
                spawn(json!([at(x, 0., 0.), ball]));
            }
            match id {
                "rect_light" => spawn(json!([at(0.,1.,2.),{"kind":"BevyLight","data":{
                    "kind":"rect","width":3.5,"height":0.4,"intensity":50000}}])),
                "shadow_biases" => spawn(json!([at(0.,3.,1.),{"kind":"BevyLight","data":{
                    "kind":"point","shadow_maps_enabled":true,"shadow_normal_bias":1.8,"shadow_depth_bias":0.02}}])),
                "spherical_area_lights" => {
                    for (x, r) in [(-1.5, 0.01), (0., 0.25), (1.5, 0.6)] {
                        spawn(json!([at(x,1.,1.5),{"kind":"BevyLight","data":{
                        "kind":"point","range":2.5,"intensity":12000,"radius":r}}]));
                    }
                }
                _ => {
                    let count = arcana_project::bevy_light::MAX_LIGHTS;
                    for i in 0..count {
                        let (s, c) = (std::f32::consts::TAU * i as f32 / count as f32).sin_cos();
                        spawn(json!([at(2.7*c,0.7,2.7*s),{"kind":"BevyLight","data":{
                        "kind":"point","range":2.4,"intensity":12000,"color":[0.5+0.5*c,0.5+0.5*s,0.6]}}]));
                    }
                }
            }
        }
        "many_materials" | "random_sampling" => {
            for i in 0..25 {
                let t = i as f32 / 24.;
                let (x, y) = if id == "many_materials" {
                    ((i % 5) as f32 - 2., (i / 5) as f32 - 2.)
                } else {
                    // Deterministic disk sample: uniform area, not uniform radius.
                    let (s, c) = (i as f32 * 2.399963).sin_cos();
                    (2. * t.sqrt() * s, 2. * t.sqrt() * c)
                };
                let size = if id == "many_materials" { 0.85 } else { 0.14 };
                spawn(
                    json!([{"kind":"Transform","data":{"translation":[x,y,0],"scale":[size,size,size]}},
                    {"kind":"BevyMesh","data":{"shape":"sphere","color":[t,1.-t,0.74],"roughness":t}}]),
                );
            }
        }
        "eased_motion" => spawn(json!([ball,{"kind":"BevyMotion","data":{
            "path":{"points":[[-2,0,0],[2,0,0]],"seconds":1.5,"ease":"cubic_in_out"}}}])),
        "2d_gizmos" | "wireframe_2d" => {
            let points = [[0., 1.2, 0.], [-1., -0.8, 0.], [1., -0.8, 0.]];
            for (i, start) in points.iter().enumerate() {
                for end in [points[(i + 1) % 3], [0., 0., 0.]] {
                    let mut components = vec![json!({"kind":"BevyGizmo","data":{"kind":"line",
                        "start":start,"end":end,"color":[0.2,0.9,1],"end_color":[1,0.35,0.1],"width":3}})];
                    if id == "2d_gizmos" {
                        components.push(json!({"kind":"BevyMotion","data":{"spin":{"axis":[0,0,1],"degrees_per_second":30}}}));
                    }
                    spawn(Value::Array(components));
                }
            }
        }
        "sprite_sheet" | "sprite_flipping" | "sprite_animation" => {
            for i in 0..2 {
                let mut data = json!({"size":[128,128],"position":[if i==0 {-82} else {82},0],
                    "flipbook":{"flip_x":i==1,"palette":[[0,0,0,0],[1,0.79,0.15,1],[0.05,0.12,0.23,1]],
                    "frames":[{"rows":["0011100","0111210","1111111","0111100","0100100"],"ms":180},
                        {"rows":["0011100","0111210","1111111","0111100","0011000"],"ms":120},
                        {"rows":["0011100","0111210","1111111","0111100","1000010"],"ms":150}]}});
                if id == "sprite_flipping" {
                    data["flipbook"]["paused"] = json!(true);
                }
                if id == "sprite_animation" {
                    data["flipbook"]["repeat"] = json!(false);
                }
                spawn(json!([{"kind":"BevySprite","data":data}]));
            }
        }
        "stacked_gradients" | "z_index" => {
            for i in 0..3 {
                let offset = (i - 1) * 48;
                let mut data = json!({"size":[220,150],"position":[offset,offset],
                    "color":[if i==0 {1.} else {0.},if i==1 {1.} else {0.},if i==2 {1.} else {0.},1.]});
                if id == "stacked_gradients" {
                    data["gradient"] = json!([1, 1, 1, 0]);
                    data["rotation"] = json!(45 * i);
                }
                spawn(json!([{"kind":"BevySprite","data":data}]));
            }
        }
        "anchor_layout" => {
            let items: Vec<_> = [
                "top_left",
                "top_center",
                "top_right",
                "center",
                "bottom_left",
                "bottom_right",
            ]
            .iter()
            .map(|anchor| {
                json!({"anchor":anchor,"text":anchor,"font_size":18,
                    "padding":8,"background":[0.1,0.25,0.4,0.9]})
            })
            .collect();
            spawn(json!([{"kind":"BevyHud","data":{"items":items}}]));
        }
        _ => return None,
    }
    Some(Value::Array(ops))
}
