//! Mesh2d starters use native pixel-space meshes rather than flattened PBR geometry.
use bevy::prelude::*;
use serde_json::{json, Value};
use std::f32::consts::{FRAC_PI_2, PI};

pub(super) fn starter(id: &str) -> Option<Value> {
    let mut operations = Vec::new();
    let mut add = |position: [f32; 3], scale: [f32; 2], rotation: f32, data: Value| {
        let index = operations.len();
        operations.push(json!({"op":"createEntity","id":format!("flat-{index}"),"components":[
            {"kind":"Transform","data":{
                "translation":position,"scale":[scale[0],scale[1],1.],
                "rotation":Quat::from_rotation_z(rotation).to_array()
            }},
            {"kind":"BevyMesh2d","data":data}
        ]}));
    };
    let white = [1.; 4];
    match id {
        "mesh2d" => add([0.; 3], [128.; 2], 0., json!({
            "shape":"rectangle","color":[0.5019608,0.,0.5019608,1.]})),
        "mesh2d_manual" => add([0.; 3], [400.; 2], 0., json!({"shape":"star","color":white})),
        "mesh2d_vertex_color_texture" => {
            for x in [-96., 96.] {
                let texture = (x > 0.).then_some("branding/banner.png");
                add([x,0.,0.], [128.; 2], 0., json!({
                    "shape":"rectangle","color":white,"texture":texture,
                    "corners":[[1,0,0,1],[0,1,0,1],[0,0,1,1],white]}));
            }
        }
        "mesh2d_alpha_mode" => {
            for (x, mode, alpha) in [(-400., "opaque", 1.), (200., "blend", 0.7)] {
                let logo = if mode == "blend" { "mask" } else { mode };
                add([x,0.,0.], [256.; 2], 0., json!({"shape":"rectangle",
                    "texture":"branding/icon.png","color":white,"alpha_mode":logo}));
                for (dx,z,color) in [(100.,1.,[0.,0.,1.,alpha]), (200.,-1.,[0.,0.5019608,0.,alpha])] {
                    add([x+dx,0.,z], [256.; 2], 0., json!({
                        "shape":"rectangle","color":color,"alpha_mode":mode,
                        "texture":"branding/icon.png"}));
                }
            }
        }
        "mesh2d_arcs" => {
            for i in 0..8 {
                let turns = (i + 1) as f32 / 8.;
                for (shape, y, angle) in [("sector", 50., -PI * turns), ("segment",-50.,-FRAC_PI_2)] {
                    add([i as f32 * 100. - 350.,y,0.], [80.; 2], angle,
                        json!({"shape":shape,"turns":turns,"texture":"branding/icon.png","color":white}));
                }
            }
        }
        "2d_shapes" => {
            let shapes = ["circle","sector","segment","ellipse","annulus","capsule",
                "rhombus","rectangle","hexagon","triangle","line","polyline"];
            for (i, shape) in shapes.into_iter().enumerate() {
                let x = -500. + i as f32 / (shapes.len()-1) as f32 * 1000.;
                let width = if shape == "rectangle" { 50. } else { 100. };
                for y in [75., -75.] {
                    if i >= 10 && y < 0. { continue; }
                    let color = Color::hsl(360. * i as f32 / shapes.len() as f32, 0.95, 0.7)
                        .to_srgba().to_f32_array();
                    add([x,y,0.], [width,100.], 0., json!({
                        "shape":shape,"color":color,"ring":y < 0. && shape != "annulus"}));
                }
            }
        }
        _ => return None,
    }
    Some(Value::Array(operations))
}
