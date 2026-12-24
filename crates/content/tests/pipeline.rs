use arcana_content::{
    generate, place_prefab, thumbnail, validate, AssetInfo, AssetRights, CatalogEntry,
    CatalogQuery, ContentCatalog, ContentFormat, ContentSource, GeometryRecipe, GeometryShape,
    PbrMaterial, PlacementRecipe, PrefabPart, PrefabRecipe, ValidatedAsset, CONTENT_VERSION,
};
use arcana_project::AssetId;

fn png() -> Vec<u8> {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[0, 255, 0, 255, 255, 0, 0, 127])
            .unwrap();
        writer.finish().unwrap();
    }
    png
}

fn wav() -> Vec<u8> {
    let mut wav = b"RIFF".to_vec();
    wav.extend(44u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8_000u32.to_le_bytes());
    wav.extend(16_000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(8u32.to_le_bytes());
    for sample in [0i16, 32_000, 10_500, -31_000] {
        wav.extend(sample.to_le_bytes());
    }
    wav
}

fn recipe(shape: GeometryShape) -> GeometryRecipe {
    GeometryRecipe {
        version: CONTENT_VERSION,
        shape,
        material: PbrMaterial {
            base_color: [0.15, 0.95, 0.25, 1.0],
            roughness: 0.4,
            metallic: 0.5,
        },
    }
}

fn crate_recipe() -> GeometryRecipe {
    recipe(GeometryShape::Crate {
        size: [2.0, 3.0, 4.0],
    })
}

#[test]
fn validates_media_and_produces_thumbnails() {
    let png = ValidatedAsset::from_bytes(ContentFormat::Png, png()).unwrap();
    let wav = ValidatedAsset::from_bytes(ContentFormat::Wav, wav()).unwrap();
    let glb = generate(&crate_recipe()).unwrap();
    assert_eq!(
        png.info,
        AssetInfo::Png {
            width: 2,
            height: 1,
            channels: 4,
            bit_depth: 8
        }
    );
    assert_eq!(
        wav.info,
        AssetInfo::Wav {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            frames: 4
        }
    );
    for original in [&png, &wav, &glb] {
        let bytes = thumbnail(original).unwrap().unwrap();
        assert_eq!(
            validate(ContentFormat::Png, &bytes).unwrap(),
            AssetInfo::Png {
                width: 160,
                height: 112,
                channels: 4,
                bit_depth: 8
            }
        );
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut rgba).unwrap();
        assert!(rgba.chunks_exact(4).any(|pixel| pixel[3] != 0));
    }
}

#[test]
fn deterministic_meshes_have_ground_pivots_uvs_and_outward_normals() {
    let recipes = [
        (crate_recipe(), [2.0, 3.0, 4.0], 12),
        (
            recipe(GeometryShape::Shelter {
                width: 5.0,
                depth: 4.0,
                height: 3.0,
            }),
            [5.0, 3.0, 4.0],
            60,
        ),
        (
            recipe(GeometryShape::Stairs {
                width: 2.0,
                depth: 4.0,
                height: 2.0,
                steps: 8,
            }),
            [2.0, 2.0, 4.0],
            68,
        ),
    ];
    for (r, [x, y, z], expected_triangles) in recipes {
        let baked = generate(&r).unwrap();
        assert_eq!(baked, generate(&r).unwrap());
        assert!(
            matches!(baked.info, AssetInfo::Glb { triangles, .. } if triangles == expected_triangles)
        );
        let glb = gltf::Gltf::from_slice(&baked.bytes).unwrap();
        let mesh = glb.meshes().next().unwrap();
        let primitive = mesh.primitives().next().unwrap();
        assert_eq!(primitive.bounding_box().min, [-x / 2.0, 0.0, -z / 2.0]);
        assert_eq!(primitive.bounding_box().max, [x / 2.0, y, z / 2.0]);
        let pbr = primitive.material().pbr_metallic_roughness();
        assert_eq!(pbr.base_color_factor(), r.material.base_color);
        assert_eq!(pbr.metallic_factor(), r.material.metallic);
        assert_eq!(pbr.roughness_factor(), r.material.roughness);
        let reader = primitive.reader(|_| glb.blob.as_deref());
        let points: Vec<_> = reader.read_positions().unwrap().collect();
        let normals: Vec<_> = reader.read_normals().unwrap().collect();
        assert_eq!(
            reader.read_tex_coords(0).unwrap().into_f32().count(),
            points.len()
        );
        let indices: Vec<_> = reader
            .read_indices()
            .unwrap()
            .into_u32()
            .map(|i| i as usize)
            .collect();
        for t in indices.chunks_exact(3) {
            let a = points[t[0]];
            let b = points[t[1]];
            let c = points[t[2]];
            let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            assert!((0..3).map(|i| n[i] * normals[t[0]][i]).sum::<f32>() > 0.0);
        }
    }
}

fn alter_glb(original: &[u8], change: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let json_len = u32::from_le_bytes(original[12..16].try_into().unwrap()) as usize;
    let mut json: serde_json::Value = serde_json::from_slice(&original[20..20 + json_len]).unwrap();
    change(&mut json);
    let mut json = serde_json::to_vec(&json).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let binary = &original[20 + json_len..];
    let mut result = original[..8].to_vec();
    result.extend(((20 + json.len() + binary.len()) as u32).to_le_bytes());
    result.extend((json.len() as u32).to_le_bytes());
    result.extend(b"JSON");
    result.extend(json);
    result.extend(binary);
    result
}

#[test]
fn rejects_malformed_assets_and_untrusted_references() {
    use serde_json::json;

    let glb = generate(&crate_recipe()).unwrap().bytes;
    for change in [
        (|j: &mut serde_json::Value| {
            j["meshes"][0]["primitives"][0]["attributes"]["POSITION"] = json!(9999)
        }) as fn(&mut serde_json::Value),
        |j| j["buffers"][0]["uri"] = json!("https://example.com/asset.bin"),
        |j| j["images"] = json!([{"uri":"../../passwords.png"}]),
        |j| j["images"] = json!([{"bufferView":0}]),
        |j| j["nodes"][0]["children"] = json!([0]),
        |j| j["bufferViews"][0]["byteLength"] = json!(1_000_000_000),
        |j| j["accessors"][0]["byteOffset"] = json!(u64::MAX - 3),
    ] {
        assert!(validate(ContentFormat::Glb, &alter_glb(&glb, change)).is_err());
    }
    let mut bad_index = glb.clone();
    let index_offset = bad_index.len() - 12 * 3 * 2;
    bad_index[index_offset..index_offset + 2].copy_from_slice(&u16::MAX.to_le_bytes());
    assert!(validate(ContentFormat::Glb, &bad_index).is_err());
    for (format, bytes) in [
        (ContentFormat::Png, png()),
        (ContentFormat::Wav, wav()),
        (ContentFormat::Glb, glb),
    ] {
        assert!(validate(format, &bytes[..bytes.len() - 1]).is_err());
        let mut trailing = bytes;
        trailing.push(0);
        assert!(validate(format, &trailing).is_err());
    }
    let mut corrupt = png();
    let idat = corrupt
        .windows(4)
        .position(|marker| marker == b"IDAT")
        .unwrap();
    corrupt[idat + 4] ^= 0xff;
    assert!(validate(ContentFormat::Png, &corrupt).is_err());
    assert!(generate(&recipe(GeometryShape::Crate {
        size: [1.0, f32::NAN, 1.0]
    }))
    .is_err());
    assert!(generate(&recipe(GeometryShape::Stairs {
        width: 1.0,
        depth: 1.0,
        height: 1.0,
        steps: 0
    }))
    .is_err());
}

#[test]
fn catalog_round_trip_search_and_prefab_placement() {
    let mut catalog = ContentCatalog::default();
    let asset = generate(&crate_recipe()).unwrap();
    let id = AssetId("prop-crate".into());
    let mut entry = CatalogEntry {
        asset_id: id.clone(),
        label: "Crate Prop".into(),
        relative_path: "assets/content/crate.glb".into(),
        format: asset.format,
        sha256: asset.sha256,
        info: asset.info,
        rights: AssetRights::Unverified,
        source: ContentSource::Procedural {
            recipe: crate_recipe(),
        },
        dependencies: vec![],
    };
    catalog.insert(entry.clone()).unwrap();
    let query = CatalogQuery {
        text: "CRATE".into(),
        redistributable_only: true,
        format: Some(ContentFormat::Glb),
        ..CatalogQuery::default()
    };
    assert!(catalog.search(&query).is_empty());
    entry.rights = AssetRights::Licensed {
        license: "CC-BY-4.0".into(),
        attribution: "Example Artist".into(),
        redistribution: true,
    };
    catalog.insert(entry.clone()).unwrap();
    let json = serde_json::to_string(&catalog).unwrap();
    let catalog: ContentCatalog = serde_json::from_str(&json).unwrap();
    catalog.validate().unwrap();
    assert_eq!(catalog.search(&query), vec![&entry]);
    let mut prefab = PrefabRecipe {
        version: CONTENT_VERSION,
        id: "stack".into(),
        parts: vec![
            PrefabPart {
                asset_id: id.clone(),
                offset: [0.0, 0.0, 0.0],
            },
            PrefabPart {
                asset_id: id.clone(),
                offset: [1.0, 3.0, 0.0],
            },
        ],
    };
    let at = PlacementRecipe {
        origin: [1.1, 4.0, 3.7],
        yaw_degrees: 90.0,
        snap: Some(0.5),
    };
    let parts = place_prefab(&prefab, &at, &catalog).unwrap();
    assert_eq!(parts[0].translation, [1.0, 4.0, 3.5]);
    assert_eq!(parts[1].translation, [1.0, 7.0, 2.5]);
    prefab.parts[1].asset_id = AssetId("missing".into());
    assert!(place_prefab(&prefab, &at, &catalog).is_err());
    for path in [
        "assets/../crate.glb",
        "assets\\crate.glb",
        "/assets/crate.glb",
        "assets/crate.png",
    ] {
        entry.relative_path = path.into();
        assert!(entry.validate().is_err());
    }
}
