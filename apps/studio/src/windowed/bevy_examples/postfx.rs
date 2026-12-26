use serde_json::{json, Value};

pub(super) fn starter(id: &str) -> Option<Value> {
    let caption = match id {
        "bloom_3d" => "Bouncing emissive spheres. Space toggles bloom; hold the displayed keys to adjust.",
        "atmospheric_fog" => "Space toggles the haze; S toggles sunlight scattered through it.",
        "atmosphere" => "Enter pauses the sun. 1/2 change sky rendering. Up/Down adjust exposure.",
        "fog" => "1–3 change falloff. A/S adjust start or density, Z/X adjust the end.",
        "auto_exposure" => "Left/right orbit. C toggles compensation, M toggles center metering. Hold V to see the mask.",
        "contact_shadows" => "Space toggles screen-space contact shadows.",
        "ssao" => "1 disables occlusion; 2–5 select quality. Arrows tune radius and thickness; Space toggles jitter.",
        "deferred_rendering" => "Two deferred spheres above a forward-shaded floor.",
        "motion_blur" => "Space switches track/chase cameras. 1/2 change shutter angle, 3/4 change samples.",
        "order_independent_transparency" => "T toggles OIT, D toggles depth prepass. A/S cycle scenes. Drag to orbit. Up/Down adjust sorted layers.",
        "orthographic" => "Orthographic projection • equal columns keep their size with depth.",
        "shadow_caster_receiver" => "C toggles casting, R toggles receiving, L switches light sources.",
        "transmission" => "Screen-space refraction through a glass sphere.",
        "color_grading" => "Left/Right select a channel. Up/Down adjust it. R resets grading.",
        "volumetric_fog" => "WASD or arrows steer the sun. P/L toggle scattering from the moving point light and spotlight.",
        "fog_volumes" => "Two local fog volumes tinted blue and orange.",
        "scrolling_fog" => "A repeating 3D density texture moves through the fog volume.",
        "pcss" => "Soft sun shadows • compare edges near and far from the columns.",
        "occlusion_culling" => "A wall hides blocks for GPU culling on supported devices.",
        "ssr" => "Space toggles reflections. A/D orbit, W/S zoom. Up/Down adjust roughness cutoff.",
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
    if !matches!(id, "ssr" | "order_independent_transparency" | "bloom_3d") {
        mesh(
            [0., -1.05, -4.],
            [24., 0.1, 24.],
            json!({"shape":"cuboid","color":[0.58,0.64,0.72],"roughness":0.85}),
        );
    }
    match id {
        "deferred_rendering" | "shadow_caster_receiver" | "ssr" | "motion_blur"
        | "order_independent_transparency" | "bloom_3d" => {}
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
