use serde_json::{json, Value};

pub(super) fn starter(id: &str) -> Option<Value> {
    let caption = match id {
        "atmospheric_fog" => "Atmospheric distance fog • compare the near and distant columns.",
        "atmosphere" => "Earth scattering medium and a directional sun • look up at the sky.",
        "fog" => "Linear distance fog • the columns fade into blue with depth.",
        "auto_exposure" => "Automatic exposure responds to a pulsing point light.",
        "contact_shadows" => "Screen-space contact shadows • this sun uses no shadow map.",
        "ssao" => "Screen-space ambient occlusion • inspect the bases of the columns.",
        "deferred_rendering" => "Two deferred spheres above a forward-shaded floor.",
        "motion_blur" => "Motion-vector blur on a spinning orange bar.",
        "order_independent_transparency" => "Overlapping translucent shells with OIT.",
        "orthographic" => "Orthographic projection • equal columns keep their size with depth.",
        "shadow_caster_receiver" => "−X sphere casts no shadow; +X sphere receives none.",
        "transmission" => "Screen-space refraction through a glass sphere.",
        "color_grading" => "Warm temperature, increased saturation and stronger shadow contrast.",
        "volumetric_fog" => "Volumetric sunlight scattered by a fog box around the columns.",
        "fog_volumes" => "Two local fog volumes tinted blue and orange.",
        "scrolling_fog" => "A repeating 3D density texture moves through the fog volume.",
        "pcss" => "Soft sun shadows • compare edges near and far from the columns.",
        "occlusion_culling" => "A wall hides blocks for GPU culling on supported devices.",
        "ssr" => "Screen-space reflections of two spheres on a smooth metallic floor.",
        _ => return None,
    };
    let mut starter = super::lab(id, caption);
    let ops = starter.as_array_mut()?;
    let mut mesh = |position: [f32; 3], scale: [f32; 3], material: Value| {
        let id = format!("postfx-{}", ops.len());
        ops.push(json!({"op":"createEntity","id":id,"components":[
            {"kind":"Transform","data":{"translation":position,"scale":scale}},
            {"kind":"BevyMesh","data":material}
        ]}));
    };
    if id != "ssr" {
        mesh(
            [0., -1.05, -4.],
            [24., 0.1, 24.],
            json!({"shape":"cuboid","color":[0.58,0.64,0.72],"roughness":0.85}),
        );
    }
    match id {
        "deferred_rendering" | "shadow_caster_receiver" | "ssr" => {}
        "motion_blur" => {
            mesh(
                [0.; 3],
                [4., 0.45, 0.45],
                json!({"shape":"cuboid","color":[1,0.32,0.08]}),
            );
            ops.last_mut()?["components"].as_array_mut()?.push(json!({
                "kind":"BevyMotion","data":{"spin":{"axis":[0,1,0],"degrees_per_second":540}}
            }));
        }
        "order_independent_transparency" => {
            for (x, color) in [
                (-0.75, [1., 0.25, 0.1]),
                (0., [0.2, 1., 0.4]),
                (0.75, [0.1, 0.4, 1.]),
            ] {
                mesh(
                    [x, 0., 0.],
                    [2.; 3],
                    json!({
                        "shape":"sphere","color":color,"alpha":0.45,"alpha_mode":"blend","double_sided":true
                    }),
                );
            }
        }
        "occlusion_culling" => {
            mesh(
                [0., 0.5, 1.],
                [5., 3., 0.25],
                json!({"shape":"cuboid","color":[0.2,0.32,0.44]}),
            );
            for x in -3..=3 {
                for z in 0..4 {
                    mesh(
                        [x as f32 * 0.6, -0.5, -(z as f32)],
                        [0.45, 1., 0.45],
                        json!({"shape":"cuboid","color":[0.98,0.5,0.12]}),
                    );
                }
            }
        }
        _ => {
            for z in [0., -3., -7., -12.] {
                for (x, color) in [(-1.4, [0.95, 0.34, 0.1]), (1.4, [0.1, 0.56, 0.95])] {
                    mesh(
                        [x, 0., z],
                        [0.85, 2., 0.85],
                        json!({"shape":"cuboid","color":color}),
                    );
                }
            }
        }
    }
    Some(starter)
}
