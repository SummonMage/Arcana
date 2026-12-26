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
        "align" => {
            use bevy::prelude::{Transform, Vec3};

            // First two Dir3 samples from the example's ChaCha8 seed 19878367467712.
            // Keep the second arrow unprojected: X aligns to its projection, not to it.
            let first = Vec3::new(-0.2588389, 0.30497244, 0.916512);
            let second = Vec3::new(-0.6787573, -0.46761543, -0.566237);
            let target = Transform::IDENTITY.aligned_by(Vec3::NEG_Z, first, Vec3::X, second);
            // BevyControls applies a local scaled axis in degrees, not Euler angles.
            let turn = target.rotation.to_scaled_axis().map(f32::to_degrees);
            let arrow = |end: Vec3, color: [f32; 3]| {
                json!({"kind":"BevyGizmo","data":{"kind":"arrow","start":[0,0,0],
                    "end":end.to_array(),"color":color,"width":3}})
            };
            // The hull and wings share a pivot. Compensate for their mesh scales
            // so both local arrows reach 1.5 world units, even while turning.
            spawn(json!([
                {"kind":"Transform","data":{"translation":[0,0,0],"scale":[0.25,0.25,1]}},
                {"kind":"BevyMesh","data":{"shape":"sphere","color":[0.8,0.85,0.9],"metallic":0.4}},
                {"kind":"BevyControls","data":{"bindings":[
                    {"key":"KeyT","trigger":"pressed","rotate":turn.to_array()},
                    {"key":"KeyT","trigger":"released","rotate":(-turn).to_array()}
                ]}},
                arrow(Vec3::NEG_Z * 1.5, [1.,0.,0.])
            ]));
            let parent = json!({"kind":"BevyMeshParent","data":{"id":"example-0"}});
            spawn(json!([
                {"kind":"Transform","data":{"translation":[0,0,0],"scale":[4,0.2,0.25]}},
                parent, {"kind":"BevyMesh","data":{"shape":"cuboid","color":[0.32,0.46,0.63]}},
                arrow(Vec3::X * 1.5, [0.65,0.,0.])
            ]));
            spawn(json!([
                {"kind":"Transform","data":{"translation":[0,0.4,-0.16],"scale":[0.65,0.7,0.32]}},
                parent, {"kind":"BevyMesh","data":{"shape":"sphere","color":[0.07,0.19,0.3]}}
            ]));
            spawn(json!([at(0.,0.,0.), arrow(first * 1.5, [1.;3])]));
            spawn(json!([at(0.,0.,0.), arrow(second * 1.5, [0.5;3])]));
            spawn(json!([
                {"kind":"Transform","data":{"translation":[0,-2,0],"scale":[100,1,100]}},
                {"kind":"BevyMesh","data":{"shape":"plane","color":[0.3,0.5,0.3]}}
            ]));
            spawn(json!([
                at(4.,7.,-4.),
                {"kind":"BevyLight","data":{"kind":"point","intensity":1000000,
                    "range":20,"shadow_maps_enabled":true}}
            ]));
            spawn(json!([at(3.,2.5,4.),{"kind":"BevyCamera","data":{"rig":"look_at_origin"}}]));
            spawn(json!([{"kind":"BevyHud","data":{"items":[{
                "offset":[12,12],"width":360,"padding":12,"background":[0.04,0.07,0.12,0.9],
                "text":"Hold T to align: -Z points at white, +X turns toward gray. Release to reset."
            }]}}]));
        }
        "parenting" => {
            let cube = json!({"kind":"BevyMesh","data":{"shape":"cuboid","color":[0.8,0.7,0.6]}});
            spawn(json!([
                {"kind":"Transform","data":{"translation":[0,0,1],"scale":[2,2,2]}},
                {"kind":"BevyMotion","data":{"spin":{"axis":[1,0,0],"degrees_per_second":3_f32.to_degrees()}}},
                cube
            ]));
            // The native cube is a unit mesh: the parent's scale also applies
            // to the child's local offset and size.
            spawn(json!([at(0.,0.,1.5), {"kind":"BevyMeshParent","data":{"id":"example-0"}}, cube]));
            spawn(json!([at(4.,5.,-4.),
                {"kind":"BevyLight","data":{"kind":"point","intensity":1000000,"range":20,"shadow_maps_enabled":false}}]));
            spawn(json!([at(5.,10.,10.),{"kind":"BevyCamera","data":{"rig":"look_at_origin"}}]));
        }
        "camera_orbit" | "projection_zoom" => {
            let orbit = id == "camera_orbit";
            let rig = if orbit { "orbit" } else { "projection_zoom" };
            spawn(json!([{"kind":"BevyCamera","data":{"rig":rig}}]));
            spawn(json!([
                {"kind":"Transform","data":{"translation":[0,0,0],"scale":[5,1,5]}},
                {"kind":"BevyMesh","data":{"shape":"plane","color":[0.3,0.5,0.3],"double_sided":true}}
            ]));
            if orbit {
                spawn(json!([at(1.5,0.51,1.5),
                    {"kind":"BevyMesh","data":{"shape":"cuboid","color":[0.8,0.7,0.6]}}
                ]));
            } else {
                // The external Fox glTF is not bundled with a new project.
                spawn(json!([
                    {"kind":"Transform","data":{"translation":[0,0.5,0],"scale":[1.8,1,0.8]}},
                    {"kind":"BevyMesh","data":{"shape":"cuboid","color":[0.9,0.32,0.12]}}
                ]));
                spawn(json!([at(0.7,1.1,0.),{"kind":"BevyMesh","data":{"shape":"sphere","color":[1,0.65,0.22]}}]));
            }
            spawn(json!([at(3.,8.,5.),{"kind":"BevyLight","data":{
                "kind":"point","intensity":1000000,"range":20,"shadow_maps_enabled":false}}]));
            let text = if orbit {
                "Mouse up or down: pitch\nMouse left or right: yaw\nMouse buttons: roll"
            } else {
                "Scroll mouse wheel to zoom in/out\nSpace: switch between orthographic and perspective projections"
            };
            spawn(json!([{"kind":"BevyHud","data":{"items":[{
                "offset":[12,12],"width":if orbit {320} else {800},"padding":0,
                "font_size":20,"text":text
            }]}}]));
        }
        "3d_scene" => {
            spawn(json!([
                {"kind":"Transform","data":{"translation":[0,0,0],"rotation":[-1,0,0,1],"scale":[8,8,8]}},
                {"kind":"BevyMesh","data":{"shape":"circle","color":[1,1,1]}}
            ]));
            spawn(json!([at(0.,0.5,0.),
                {"kind":"BevyMesh","data":{"shape":"cuboid","color":[124.0/255.0,144.0/255.0,1.0]}}]));
            spawn(json!([at(4.,8.,4.),{"kind":"BevyLight","data":{
                "kind":"point","intensity":1000000,"range":20,"shadow_maps_enabled":true}}]));
            spawn(json!([at(-2.5,4.5,9.),{"kind":"BevyCamera","data":{"rig":"look_at_origin"}}]));
        }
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

#[cfg(test)]
mod tests {
    use arcana_project::{
        bevy_light::Light,
        bevy_mesh::{MeshSpec, Shape},
    };
    use arcana_runtime::scene::parse_transform;
    use bevy::prelude::*;

    #[test]
    fn parenting_inherits_the_parent_spin_and_rejects_invalid_links() {
        use arcana_project::{validate_scene, Scene};
        use std::time::Duration;
        let ops = super::starter("parenting").unwrap();
        let mut scene = Scene {
            name: "nested".into(),
            entities: ops.as_array().unwrap().iter().map(|op| {
                serde_json::from_value(serde_json::json!({
                    "id": op["id"], "components": op["components"]
                })).unwrap()
            }).collect(),
        };
        assert!(validate_scene(&scene).is_valid());
        let mut app = App::new();
        app.add_plugins(TransformPlugin);
        let mut time = Time::<()>::default();
        time.advance_by(Duration::from_secs(1));
        app.insert_resource(time).add_systems(Update, arcana_runtime::bevy_motion::animate);
        let stats = arcana_runtime::scene::spawn_scene(app.world_mut(), &scene);
        assert_eq!(stats.skipped_components, 0);
        app.update();
        let world = app.world_mut();
        let child = world.query_filtered::<&GlobalTransform, With<ChildOf>>()
            .single(world).unwrap().compute_transform();
        let rotation = Quat::from_rotation_x(3.);
        assert!(child.translation.abs_diff_eq(Vec3::Z + rotation * Vec3::Z * 3., 1e-5));
        assert!(child.rotation.abs_diff_eq(rotation, 1e-5));
        assert!(child.scale.abs_diff_eq(Vec3::splat(2.), 1e-5));
        for id in ["example-1", "example-2", "missing"] {
            scene.entities[1].components.iter_mut()
                .find(|c| c.kind == arcana_project::bevy_mesh::PARENT).unwrap().data["id"] = id.into();
            assert!(!validate_scene(&scene).is_valid());
        }
    }

    #[test]
    fn three_d_scene_cube_rests_on_disk_under_shadow_casting_point_light() {
        let ops = super::super::starter("3d_scene").unwrap();
        let components = |i: usize| &ops[i]["components"];
        let transform = |i| parse_transform(&components(i)[0]["data"]).unwrap();
        let mesh = |i| MeshSpec::parse(&components(i)[1]["data"]).unwrap();

        let disk = transform(0);
        let cube = transform(1);
        assert_eq!(mesh(0).shape, Shape::Circle);
        assert_eq!(mesh(0).color, [1.; 3]);
        assert_eq!((disk.scale.x, disk.scale.y), (8., 8.));
        assert_eq!(disk.translation, Vec3::ZERO);
        assert!((disk.rotation * Vec3::Z).abs_diff_eq(Vec3::Y, 1e-6));
        assert_eq!(mesh(1).shape, Shape::Cuboid);
        assert_eq!(mesh(1).color, [124. / 255., 144. / 255., 1.]);
        assert_eq!(cube.scale, Vec3::ONE);
        assert_eq!(cube.transform_point(Vec3::NEG_Y * 0.5), Vec3::ZERO);

        let light = Light::from_data(&components(2)[1]["data"]).unwrap();
        let Light::Point {
            shadow_maps_enabled,
            intensity,
            range,
            ..
        } = light
        else {
            panic!("expected a point light");
        };
        assert!(shadow_maps_enabled);
        assert_eq!(transform(2).translation, Vec3::new(4., 8., 4.));
        assert_eq!(intensity as f32, PointLight::default().intensity);
        assert_eq!(range as f32, PointLight::default().range);
    }
}
