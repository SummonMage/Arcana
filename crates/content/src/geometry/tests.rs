use super::*;
use crate::{validate, AssetInfo};

fn recipe(parts: Value) -> GeometryRecipe {
    serde_json::from_value(json!({"version":1,"shape":{"kind":"assembly","parts":parts}})).unwrap()
}

#[test]
fn assembly_serialization_is_strict() {
    let parsed = recipe(json!([
        {"shape":{"kind":"cylinder","radius":0.1,"height":0.5}},
        {"shape":{"kind":"cone","radius":0.2,"height":1.0}},
        {"shape":{"kind":"ellipsoid","radii":[0.2,0.3,0.4]}}
    ]));
    let GeometryShape::Assembly { parts } = &parsed.shape else {
        panic!("expected assembly");
    };
    assert_eq!(parts[0].translation, [0.0; 3]);
    assert_eq!(parts[0].rotation_degrees, [0.0; 3]);
    assert_eq!(parts[0].material, None);
    let value = serde_json::to_value(&parsed).unwrap();
    assert_eq!(value["shape"]["parts"][0]["shape"]["segments"], 24);
    assert_eq!(value["shape"]["parts"][1]["shape"]["segments"], 24);
    assert_eq!(value["shape"]["parts"][2]["shape"]["rings"], 12);
    assert_eq!(parsed, serde_json::from_value(value.clone()).unwrap());

    let mut invalid_recipes = Vec::new();
    for path in [
        "",
        "/shape",
        "/shape/parts/0",
        "/shape/parts/0/shape",
        "/material",
    ] {
        let mut invalid = value.clone();
        invalid.pointer_mut(path).unwrap()["unknown"] = json!(true);
        invalid_recipes.push(invalid);
    }
    for part in [
        json!({"shape":{"kind":"assembly","parts":[]}}),
        json!({"shape":{"kind":"crate","size":[1,1,1]}}),
        json!({"shape":{"kind":"box","size":[1,1]}}),
        json!({"shape":{"kind":"box","size":[1,1,1]},"material":{"roughness":0.5}}),
        json!({"shape":{"kind":"box","size":[1,1,1]},"translation":[0,0,0,0]}),
        json!({"shape":{"kind":"cone","radius":1,"height":1,"segments":3.5}}),
    ] {
        invalid_recipes.push(json!({"version":1,"shape":{"kind":"assembly","parts":[part]}}));
    }
    for invalid in invalid_recipes {
        assert!(
            serde_json::from_value::<GeometryRecipe>(invalid.clone()).is_err(),
            "accepted {invalid}"
        );
    }
    assert!(serde_json::from_str::<GeometryRecipe>(
        r#"{"version":1,"shape":{"kind":"assembly","parts":[{"shape":{"kind":"box","size":[1,1,1],"size":[2,2,2]}}]}}"#
    )
    .is_err());
}

#[test]
fn assembly_glb_has_baked_transforms_and_valid_materials_and_accessors() {
    let mut recipe = recipe(json!([
        {
            "shape":{"kind":"box","size":[2,3,4]},
            "rotation_degrees":[90,90,90],
            "translation":[1,2,3],
            "material":{"base_color":[1,0,0,0.5],"metallic":0.8,"roughness":0.2}
        },
        {
            "shape":{"kind":"cylinder","radius":1.5,"height":2,"segments":8},
            "translation":[3,2,0]
        },
        {
            "shape":{"kind":"cone","radius":0.5,"height":1,"segments":8},
            "translation":[-3,2,0]
        },
        {
            "shape":{"kind":"ellipsoid","radii":[2,1,0.5],"segments":8,"rings":4},
            "translation":[0,2,-4]
        }
    ]));
    recipe.material = PbrMaterial {
        base_color: [0.0, 0.2, 0.9, 1.0],
        metallic: 0.1,
        roughness: 0.9,
    };
    let baked = generate(&recipe).unwrap();
    assert_eq!(generate(&recipe).unwrap(), baked);
    assert_eq!(
        validate(ContentFormat::Glb, &baked.bytes).unwrap(),
        baked.info
    );
    assert!(matches!(baked.info, AssetInfo::Glb { triangles: 108, .. }));
    let glb = gltf::Gltf::from_slice(&baked.bytes).unwrap();
    assert_eq!(glb.nodes().len(), 1);
    assert_eq!(glb.meshes().len(), 1);
    assert_eq!(glb.images().len(), 0);
    assert_eq!(glb.buffers().len(), 1);
    assert!(matches!(
        glb.buffers().next().unwrap().source(),
        gltf::buffer::Source::Bin
    ));
    let blob = glb.blob.as_deref().unwrap();
    for view in glb.views() {
        assert_eq!(view.offset() % 4, 0);
        assert!(view.offset() + view.length() <= blob.len());
    }

    let expected = [
        (12, [-1.0, 2.0, 2.0], [3.0, 5.0, 4.0]),
        (32, [1.5, 2.0, -1.5], [4.5, 4.0, 1.5]),
        (16, [-3.5, 2.0, -0.5], [-2.5, 3.0, 0.5]),
        (48, [-2.0, 2.0, -4.5], [2.0, 4.0, -3.5]),
    ];
    let mesh = glb.meshes().next().unwrap();
    assert_eq!(mesh.primitives().len(), expected.len());
    for (i, (primitive, (triangles, min, max))) in mesh.primitives().zip(expected).enumerate() {
        let bounds = primitive.bounding_box();
        approx(bounds.min, min);
        approx(bounds.max, max);
        let pbr = primitive.material().pbr_metallic_roughness();
        let (color, metallic, roughness, alpha_mode) = if i == 0 {
            (
                [1.0, 0.0, 0.0, 0.5],
                0.8,
                0.2,
                gltf::material::AlphaMode::Blend,
            )
        } else {
            (
                [0.0, 0.2, 0.9, 1.0],
                0.1,
                0.9,
                gltf::material::AlphaMode::Opaque,
            )
        };
        assert_eq!(pbr.base_color_factor(), color);
        assert_eq!(pbr.metallic_factor(), metallic);
        assert_eq!(pbr.roughness_factor(), roughness);
        assert_eq!(primitive.material().alpha_mode(), alpha_mode);
        assert!(primitive.material().index().is_some());

        let reader = primitive.reader(|_| Some(blob));
        let points: Vec<_> = reader.read_positions().unwrap().collect();
        let normals: Vec<_> = reader.read_normals().unwrap().collect();
        let uvs: Vec<_> = reader.read_tex_coords(0).unwrap().into_f32().collect();
        let indices: Vec<_> = reader.read_indices().unwrap().into_u32().collect();
        assert_eq!(indices.len(), triangles * 3);
        assert_eq!(points.len(), normals.len());
        assert_eq!(points.len(), uvs.len());
        assert!(uvs.iter().flatten().all(|uv| (0.0..=1.0).contains(uv)));
        let mut actual_min = [f32::INFINITY; 3];
        let mut actual_max = [f32::NEG_INFINITY; 3];
        for p in &points {
            for axis in 0..3 {
                actual_min[axis] = actual_min[axis].min(p[axis]);
                actual_max[axis] = actual_max[axis].max(p[axis]);
            }
        }
        assert_eq!(bounds.min, actual_min);
        assert_eq!(bounds.max, actual_max);
        assert!(normals.iter().all(|&n| (dot(n, n) - 1.0).abs() < 1e-5));
        if i == 0 {
            // +Z is the first cuboid face; rotating about X, then Y, then Z makes it +X.
            approx(normals[0], [1.0, 0.0, 0.0]);
        }
        for face in indices.chunks_exact(3) {
            let [a, b, c] = [face[0], face[1], face[2]].map(|index| points[index as usize]);
            let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
            let cross = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            assert!(face
                .iter()
                .all(|&index| dot(cross, normals[index as usize]) > 0.0));
        }
    }
}

#[test]
fn assembly_rejects_invalid_and_over_budget_recipes() {
    let unit_box = json!({"shape":{"kind":"box","size":[1,1,1]}});
    let max_parts = recipe(json!(vec![unit_box.clone(); MAX_PARTS]));
    assert!(generate(&max_parts).is_ok());
    let GeometryShape::Assembly { mut parts } = max_parts.shape else {
        panic!("expected assembly");
    };
    parts.push(parts[0].clone());
    let too_many = GeometryRecipe {
        shape: GeometryShape::Assembly { parts },
        ..max_parts
    };
    assert!(matches!(generate(&too_many), Err(ContentError::Limit(_))));
    assert!(
        serde_json::from_value::<GeometryRecipe>(serde_json::to_value(too_many).unwrap()).is_err()
    );

    let dense_part = json!({"shape":{"kind":"ellipsoid","radii":[1,1,1],"segments":64,"rings":32}});
    let mut dense = vec![dense_part; 63];
    dense.push(unit_box.clone());
    assert!(matches!(
        generate(&recipe(json!(dense))).unwrap().info,
        AssetInfo::Glb {
            triangles: 249_996,
            ..
        }
    ));
    dense.push(unit_box);
    assert!(matches!(
        generate(&recipe(json!(dense))),
        Err(ContentError::Limit(_))
    ));

    assert!(generate(&recipe(json!([]))).is_err());
    for part in [
        json!({"shape":{"kind":"box","size":[0,1,1]}}),
        json!({"shape":{"kind":"cylinder","radius":101,"height":1}}),
        json!({"shape":{"kind":"cone","radius":1,"height":0.04}}),
        json!({"shape":{"kind":"ellipsoid","radii":[1,1,1],"segments":65}}),
        json!({"shape":{"kind":"cylinder","radius":1,"height":1,"segments":2}}),
        json!({"shape":{"kind":"ellipsoid","radii":[1,1,1],"rings":1}}),
        json!({"shape":{"kind":"ellipsoid","radii":[1,1,1],"rings":33}}),
        json!({"shape":{"kind":"box","size":[1,1,1]},"translation":[1001,0,0]}),
        json!({"shape":{"kind":"box","size":[1,1,1]},"rotation_degrees":[0,-361,0]}),
        json!({"shape":{"kind":"box","size":[1,1,1]},"material":{"base_color":[0,0,0,1],"metallic":2,"roughness":0}}),
    ] {
        assert!(generate(&recipe(json!([part]))).is_err());
    }

    let mut invalid = recipe(json!([{"shape":{"kind":"box","size":[1,1,1]}}]));
    let GeometryShape::Assembly { parts } = &mut invalid.shape else {
        panic!("expected assembly");
    };
    parts[0].rotation_degrees[0] = f32::NAN;
    assert!(generate(&invalid).is_err());
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn approx(actual: [f32; 3], expected: [f32; 3]) {
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-5),
        "{actual:?} != {expected:?}"
    );
}
