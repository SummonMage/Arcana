//! Editable sprites. Referenced branding images are optional project assets.
use serde_json::{json, Value};

pub(super) fn starter(id: &str) -> Option<Value> {
    let mut ops = Vec::new();
    let mut spawn = |data: Value| {
        ops.push(
            json!({"op":"createEntity","id":format!("example-{}",ops.len()),
            "components":[{"kind":"BevySprite","data":data}]}),
        );
    };
    let palette = [
        [0.06, 0.11, 0.23, 1.0],
        [0.13, 0.29, 0.49, 1.0],
        [0.21, 0.78, 0.76, 1.0],
        [1.0, 0.71, 0.23, 1.0],
        [1.0, 0.96, 0.77, 1.0],
    ];
    match id {
        "custom_cursor_image" => {
            spawn(json!({
                "texture":"cursors/kenney_crosshairPack/Tilesheet/crosshairs_tilesheet_white.png",
                "cursor_grid":{"columns":20,"rows":10,"tile":64,"gap":5,"fps":4}
            }));
            ops.push(json!({"op":"createEntity","id":"instructions","components":[{"kind":"BevyHud","data":{"items":[{
                "offset":[12,12],"width":640,"font_size":20,"padding":0,
                "text":"T: toggle cursor atlas\nX / Y: flip cursor\nC: cycle quadrants"
            }]}}]}));
        }
        "gamepad_viewer" => {
            let mut labels = Vec::new();
            let mut label = |text: &str, position: [i32; 2], width: i32| {
                labels.push(json!({"anchor":"center","offset":position,"width":width,
                    "align":"center","font_size":14,"bold":true,"text":text}));
            };
            let dpad = [
                ("d_pad_up", "Up"),
                ("d_pad_right", "Right"),
                ("d_pad_down", "Down"),
                ("d_pad_left", "Left"),
            ];
            let face = [
                ("north", "North"),
                ("east", "East"),
                ("south", "South"),
                ("west", "West"),
            ];
            for (x, side, controls, shoulder, trigger) in [
                (-150, "left", dpad, "L1", "L2"),
                (150, "right", face, "R1", "R2"),
            ] {
                let offsets = [(0, -56), (56, 0), (0, 56), (-56, 0)];
                for ((input, text), (dx, dy)) in controls.into_iter().zip(offsets) {
                    let position = [x + dx, -72 + dy];
                    spawn(json!({"shape":"circle","size":[60,60],"position":position,
                        "color":palette[1],"gamepad":input}));
                    label(text, position, 60);
                }
                for (y, suffix, text) in [(-186, "trigger", shoulder), (-224, "trigger2", trigger)] {
                    spawn(json!({"size":[128,28],"position":[x,y],"color":palette[1],
                        "gamepad":format!("{side}_{suffix}")}));
                    label(text, [x, y], 128);
                }
                // Both axes can reach ±100 px independently. Leave room for the marker at the corners.
                let center = [x, 135];
                spawn(json!({"size":[224,224],"position":center,"color":palette[1]}));
                spawn(json!({"size":[220,220],"position":center,"color":palette[0]}));
                for size in [[200, 2], [2, 200]] {
                    spawn(json!({"size":size,"position":center,"color":palette[1]}));
                }
                spawn(json!({"shape":"circle","size":[32,32],"position":center,
                    "color":palette[1],"gamepad":format!("{side}_thumb")}));
                spawn(json!({"shape":"circle","size":[16,16],"position":center,
                    "color":palette[2],"gamepad":format!("{side}_stick")}));
            }
            for (x, input, text) in [(-33, "select", "Select"), (33, "start", "Start")] {
                spawn(json!({"size":[56,28],"position":[x,-72],"color":palette[1],"gamepad":input}));
                label(text, [x, -72], 56);
            }
            ops.push(json!({"op":"createEntity","id":"labels","components":[
                {"kind":"BevyHud","data":{"items":labels}}
            ]}));
        }
        "sprite_sheet" => spawn(json!({
            "texture":"textures/rpg/chars/gabe/gabe-idle-run.png",
            "scale":6,"size":[24,24],"color":[1,0.79,0.15,1],
            "texture_strip":{"cells":7,"first":1,"last":6,"fps":10}
        })),
        "sprite_animation" => {
            for (x, trigger, fps) in [(-70, "left", 10), (70, "right", 20)] {
                spawn(json!({
                    "texture":"textures/rpg/chars/gabe/gabe-idle-run.png",
                    "position":[x,0],"scale":6,"size":[24,24],"color":[1,0.79,0.15,1],
                    "texture_strip":{"cells":7,"first":1,"last":6,"fps":fps,"trigger":trigger}
                }));
            }
            ops.push(json!({"op":"createEntity","id":"instructions","components":[{"kind":"BevyHud","data":{"items":[{
                "offset":[12,12],"width":380,"font_size":20,"padding":0,
                "text":"Left Arrow: Animate Left Sprite\nRight Arrow: Animate Right Sprite"
            }]}}]}));
        }
        "rotate_to_cursor" => spawn(json!({
            "size":[64,64],"texture":"textures/simplespace/ship_C.png",
            "cursor":"rotate","rotation":90
        })),
        "image_node" => spawn(json!({
            "size":[256,256],"texture":"branding/icon.png",
            "texture_frame":{"border":5,"padding":10}
        })),
        "transparency_2d" => {
            for (x, tint) in [(-100, [1.,1.,1.,1.]), (0, [0.,0.,1.,0.7]), (100, [0.,1.,0.,0.3])] {
                spawn(json!({"size":[112,64],"position":[x,0],"texture":"branding/icon.png",
                    "texture_tint":tint,"color":tint}));
            }
        }
        "sprite" | "sprite_flipping" | "move_sprite" => {
            let mut data = json!({"size":[112,64],"color":[0.2,0.8,1,1]});
            if id != "move_sprite" {
                data["texture"] = json!("branding/bevy_bird_dark.png");
                data["texture_flip_x"] = json!(id == "sprite_flipping");
            } else {
                data["texture"] = json!("branding/icon.png");
                data["velocity"] = json!([150,0]);
                data["x_range"] = json!([-200,200]);
            }
            spawn(data);
        }
        "sprite_tile" => {
            // Neither dimension is a multiple of the 64px repeat.
            spawn(json!({"size":[426,238],"flipbook":{"palette":palette,
            "image_mode":{"kind":"tile","scale":8},
            "frames":[{"ms":500,"rows":[
                "00011000","00122100","01233210","12344321",
                "12344321","01233210","00122100","00011000"
            ]}]}}));
        }
        "sprite_slice" => {
            for (y, width, height) in [(-104, 128, 64), (-16, 268, 80), (96, 432, 112)] {
                spawn(json!({"position":[0,y],"size":[width,height],"flipbook":{
                "palette":palette,"image_mode":{"kind":"slice","border":3,"scale":8},
                "frames":[{"ms":500,"rows":[
                    ".33333.","3432234","3300033","3200023","3300033","4322234",".33333."
                ]}]}}));
            }
        }
        "sprite_scale" => {
            // Each row compares stretch, fit and fill in identical target boxes.
            for (y, texture, size) in [
                (-78, "textures/slice_square_2.png", [166, 106]),
                (78, "branding/banner.png", [146, 132]),
            ] {
                for (x, mode) in [(-184, "stretch"), (0, "fit_center"), (184, "fill_center")] {
                    spawn(json!({"position":[x,y],"size":[size[0]+4,size[1]+4],"color":palette[1]}));
                    spawn(json!({"position":[x,y],"size":size,"texture":texture,"texture_scale":mode}));
                }
            }
        }
        "texture_atlas" => {
            let paths = [
                "textures/rpg/chars/vendor/generic-rpg-vendor.png",
                "textures/rpg/props/generic-rpg-crate03.png",
                "textures/rpg/props/generic-rpg-tree02.png",
                "textures/rpg/props/generic-rpg-barrel01.png",
            ];
            // Padded vs unpadded sheets, each with two enlarged samples of the vendor.
            for (x, padding) in [(-148, 0), (148, 6)] {
                spawn(json!({"position":[x,-68],"size":[184,184],
                    "texture_atlas":{"paths":paths,"padding":padding}}));
                for (dx, sampler) in [(-65, "linear"), (65, "nearest")] {
                    spawn(json!({"position":[x+dx,98],"size":[124,124],
                        "texture_atlas":{"paths":paths,"padding":padding,"sampler":sampler,"index":0}}));
                }
            }
        }
        "tilemap_chunk" => {
            // Only the channel animates; surrounding cells hold their own atlas index.
            let bank = json!([
                {"ms":500,"rows":["22222","22212","21222","22222","22222"]},
                {"ms":500,"rows":["03330","34443","33333","33333","03330"]}
            ]);
            let water = json!([
                {"ms":400,"rows":["11111","14411","11111","11122","11111"]},
                {"ms":400,"rows":["11111","11122","11111","14411","11111"]}
            ]);
            for (y, row) in ["001~000", "000~010", "01~~000", "00~0010", "10~0000"]
                .iter()
                .enumerate()
            {
                for (x, cell) in row.bytes().enumerate() {
                    let book = if cell == b'~' {
                        json!({"palette":palette,"frames":water})
                    } else {
                        json!({"palette":palette,"frames":bank,"atlas_index":cell-b'0'})
                    };
                    spawn(json!({"position":[(x as i32-3)*60,(y as i32-2)*60],
                        "size":[60,60],"flipbook":book}));
                }
            }
        }
        "tilemap_chunk_orientation" => {
            for row in 0..2 {
                for col in 0..4 {
                    // Asymmetric stripe makes the reflected arrows distinct.
                    spawn(json!({"position":[col*96-144,row*96-48],"size":[84,84],
                    "rotation":col*90,"flipbook":{"palette":palette,"flip_y":row==1,
                    "frames":[{"ms":500,"rows":[
                        "0000000","0000300","0444430","0333333","0222230","0000300","0000000"
                    ]}]}}));
                }
            }
        }
        _ => return None,
    }
    Some(Value::Array(ops))
}
