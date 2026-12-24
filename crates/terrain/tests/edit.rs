use arcana_project::{
    terrain::{
        HeightmapImport, TerrainBrush, TerrainEditRecipe, TerrainFalloff, TerrainHeightDelta,
        TerrainLayout, TerrainMaskBlend, TerrainMaskSource, TerrainOperation, TerrainRecipe,
        TerrainShape, TerrainSource, TerrainSplinePoint, TerrainStamp, TerrainStampBlend,
        TerrainValidationError, TerrainWaterBody, MAX_CELLS_PER_AXIS, MAX_HEIGHT_MM,
        MAX_TERRAIN_EXTENT_MM, MAX_TERRAIN_ITERATIONS, TERRAIN_EDIT_VERSION, TERRAIN_VERSION,
    },
    AssetId,
};
use arcana_terrain::{ChunkCoord, Heightfield, TerrainBake, TerrainError, TerrainVisualBake};

const GRID: TerrainLayout = TerrainLayout {
    version: TERRAIN_VERSION,
    cells_x: 8,
    cells_z: 4,
    chunk_cells: 4,
    spacing_mm: 1000,
};

fn brush(x: i32, z: i32, radius_mm: u32, falloff: TerrainFalloff) -> TerrainBrush {
    TerrainBrush {
        center_mm: [x, z],
        radius_mm,
        falloff,
    }
}

fn flat(operations: Vec<TerrainOperation>) -> TerrainEditRecipe {
    TerrainEditRecipe {
        version: TERRAIN_EDIT_VERSION,
        source: TerrainSource::Generated {
            recipe: TerrainRecipe {
                version: TERRAIN_VERSION,
                seed: 0,
                shape: TerrainShape::Flat,
                base_mm: 0,
            },
        },
        operations,
    }
}

fn at(bake: &TerrainBake, x: usize, z: usize) -> i32 {
    bake.heightfield.samples_mm()[z * GRID.sample_dimensions()[0] + x]
}

#[test]
fn ordered_brush_edits_are_local_and_deltas_recreate_the_final_bake() {
    let edit = flat(vec![
        TerrainOperation::Sculpt {
            brush: brush(4000, 2000, 2000, TerrainFalloff::Linear),
            delta_mm: 1000,
        },
        TerrainOperation::Flatten {
            brush: brush(4000, 2000, 10, TerrainFalloff::Constant),
            target_mm: 1500,
            strength: 1000,
        },
        TerrainOperation::Smooth {
            brush: brush(4000, 2000, 10, TerrainFalloff::Constant),
            strength: 1000,
            iterations: 1,
        },
        TerrainOperation::Sculpt {
            brush: brush(4000, 2000, 10, TerrainFalloff::Constant),
            delta_mm: -100,
        },
    ]);
    let bake = TerrainBake::bake(GRID, &edit, |_| None).unwrap();
    assert_eq!(at(&bake, 4, 2), 600);
    assert_eq!(at(&bake, 3, 2), 500);
    assert_eq!(at(&bake, 5, 2), 500);
    assert_eq!(at(&bake, 2, 2), 0);
    assert_eq!(
        bake.changed_height_chunks(),
        [ChunkCoord { x: 0, z: 0 }, ChunkCoord { x: 1, z: 0 }]
    );
    assert!(bake.source.samples_mm().iter().all(|&y| y == 0));
    let source_bytes = bake.source.to_bytes();
    let source_id = AssetId("source".into());
    let compact = TerrainEditRecipe {
        source: TerrainSource::Baked {
            asset: source_id.clone(),
        },
        operations: vec![TerrainOperation::SculptDelta {
            deltas: bake.height_deltas().collect(),
        }],
        ..edit
    };
    assert!(matches!(
        TerrainBake::bake(GRID, &compact, |_| None),
        Err(TerrainError::SourceAsset(_))
    ));
    let resolve = |asset: &AssetId| (asset == &source_id).then_some(source_bytes.as_slice());
    assert_eq!(TerrainBake::bake(GRID, &compact, resolve).unwrap(), bake);
    assert!(matches!(
        TerrainBake::bake(
            TerrainLayout {
                spacing_mm: 2000,
                ..GRID
            },
            &compact,
            resolve
        ),
        Err(TerrainError::SourceLayout)
    ));
}

#[test]
fn normal_dependency_marks_the_chunk_across_an_unmodified_seam() {
    let bake = TerrainBake::bake(
        GRID,
        &flat(vec![TerrainOperation::SculptDelta {
            deltas: vec![TerrainHeightDelta {
                sample: [3, 2],
                delta_mm: 1,
            }],
        }]),
        |_| None,
    )
    .unwrap();
    assert_eq!(at(&bake, 4, 2), 0);
    assert_eq!(
        bake.changed_height_chunks(),
        [ChunkCoord { x: 0, z: 0 }, ChunkCoord { x: 1, z: 0 }]
    );
}

#[test]
fn png_stamp_and_spline_produce_known_heights() {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 9, 5);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[255; 90]).unwrap();
    }
    let edit = TerrainEditRecipe {
        source: TerrainSource::Heightmap {
            asset: AssetId("heightmap".into()),
            options: HeightmapImport {
                min_mm: 100,
                max_mm: 200,
            },
        },
        ..flat(vec![
            TerrainOperation::Stamp {
                brush: brush(4000, 2000, 1000, TerrainFalloff::Constant),
                stamp: TerrainStamp {
                    dimensions: [2, 2],
                    samples_mm: [100, 300, 500, 700].into(),
                },
                blend: TerrainStampBlend::Add,
                strength: 1000,
            },
            TerrainOperation::Spline {
                points: [
                    TerrainSplinePoint {
                        position_mm: [0, 0],
                        height_mm: -200,
                    },
                    TerrainSplinePoint {
                        position_mm: [8000, 0],
                        height_mm: 600,
                    },
                ]
                .into(),
                radius_mm: 900,
                falloff: TerrainFalloff::Constant,
                strength: 1000,
            },
        ])
    };
    let bake = TerrainBake::bake(GRID, &edit, |_| Some(&png)).unwrap();
    assert_eq!(at(&bake, 4, 2), 600);
    assert_eq!(at(&bake, 3, 2), 500);
    assert_eq!(at(&bake, 3, 1), 200);
    assert_eq!(at(&bake, 0, 0), -200);
    assert_eq!(at(&bake, 4, 0), 200);
    assert_eq!(at(&bake, 8, 0), 600);
    assert!(bake.source.samples_mm().iter().all(|&y| y == 200));
}

#[test]
fn mask_gates_paint_and_scatter_and_scatter_reprojects_after_later_edits() {
    let full = brush(4000, 2000, 10000, TerrainFalloff::Constant);
    let edit = flat(vec![
        TerrainOperation::Mask {
            name: "planting".into(),
            source: TerrainMaskSource::Brush {
                brush: brush(0, 2000, 3000, TerrainFalloff::Constant),
                weight: 1000,
            },
        },
        TerrainOperation::Mask {
            name: "flat".into(),
            source: TerrainMaskSource::Slope {
                min_permille: 0,
                max_permille: 0,
                invert: false,
            },
        },
        TerrainOperation::Mask {
            name: "planting".into(),
            source: TerrainMaskSource::Combine {
                left: "planting".into(),
                right: "flat".into(),
                blend: TerrainMaskBlend::Multiply,
            },
        },
        TerrainOperation::Paint {
            brush: full,
            layer: "dirt".into(),
            weight: 999,
            mask: Some("flat".into()),
        },
        TerrainOperation::Paint {
            brush: full,
            layer: "grass".into(),
            weight: 490,
            mask: Some("planting".into()),
        },
        TerrainOperation::Scatter {
            assets: vec![AssetId("tree".into()), AssetId("flower".into())],
            seed: 93,
            spacing_mm: 500,
            density: 1000,
            min_height_mm: 0,
            max_height_mm: 0,
            max_slope_permille: 0,
            mask: Some("planting".into()),
        },
        TerrainOperation::Flatten {
            brush: full,
            target_mm: 9000,
            strength: 1000,
        },
        TerrainOperation::Water {
            body: TerrainWaterBody {
                min_mm: [1000, 1000],
                max_mm: [3000, 2000],
                level_mm: 9250,
            },
        },
        TerrainOperation::Biome {
            name: "woodland".into(),
            mask: "planting".into(),
        },
    ]);
    let bake = TerrainBake::bake(GRID, &edit, |_| None).unwrap();
    assert_eq!(bake, TerrainBake::bake(GRID, &edit, |_| None).unwrap());
    assert!(bake.masks["flat"].iter().all(|&weight| weight == 1000));
    assert_eq!(bake.paint["grass"][0], 490);
    assert_eq!(bake.paint["grass"][8], 0);
    assert!((0..bake.heightfield.samples_mm().len())
        .all(|sample| { bake.paint.values().map(|layer| layer[sample]).sum::<u16>() == 1000 }));
    assert!(!bake.scatter.is_empty());
    for (i, instance) in bake.scatter.iter().enumerate() {
        let [x, y, z] = instance.position_mm;
        let sample = ((z + 500) / 1000 * 9 + (x + 500) / 1000) as usize;
        assert_eq!(bake.masks["planting"][sample], 1000);
        assert_eq!(y, 9000);
        for other in &bake.scatter[..i] {
            let [ox, _, oz] = other.position_mm;
            assert!((x - ox).pow(2) + (z - oz).pow(2) >= 500 * 500);
        }
    }

    let bytes = bake.to_visual_bytes().unwrap();
    assert!(bytes.starts_with(b"ARTV"));
    assert_eq!(
        bytes,
        TerrainBake::bake(GRID, &edit, |_| None)
            .unwrap()
            .to_visual_bytes()
            .unwrap()
    );
    let decoded = TerrainVisualBake::from_bytes(&bytes).unwrap();
    assert_eq!(decoded, bake.visual_bake());
    assert_eq!(decoded.to_bytes().unwrap(), bytes);
    assert_eq!(decoded.water[0].level_mm, 9250);
    assert_eq!(decoded.biomes["woodland"], "planting");
    let from_bake = TerrainEditRecipe {
        source: TerrainSource::Baked {
            asset: AssetId("terrain".into()),
        },
        operations: Vec::new(),
        ..edit
    };
    assert_eq!(
        TerrainBake::bake(GRID, &from_bake, |_| Some(bytes.as_slice()))
            .unwrap()
            .visual_bake(),
        decoded
    );
    for length in 0..bytes.len() {
        assert!(
            TerrainVisualBake::from_bytes(&bytes[..length]).is_err(),
            "accepted truncated bake of {length} bytes"
        );
    }
    let mut malformed = bytes;
    malformed.push(0);
    assert!(TerrainVisualBake::from_bytes(&malformed).is_err());
    let mut invalid = decoded.clone();
    invalid.paint.get_mut("dirt").unwrap()[0] = 1001;
    assert!(invalid.to_bytes().is_err());
    let mut invalid = decoded.clone();
    invalid.scatter[0].position_mm[1] += 1;
    assert!(invalid.to_bytes().is_err());
    let mut invalid = decoded;
    invalid.masks.remove("planting");
    assert!(invalid.to_bytes().is_err());
}

#[test]
fn legacy_height_only_bakes_remain_readable_and_byte_compatible() {
    let bake = TerrainBake::bake(GRID, &flat(Vec::new()), |_| None).unwrap();
    let bytes = bake.to_visual_bytes().unwrap();
    assert_eq!(bytes, bake.heightfield.to_bytes());
    let decoded = TerrainVisualBake::from_bytes(&bytes).unwrap();
    assert_eq!(decoded.heightfield, bake.heightfield);
    assert!(!decoded.has_paint());
    assert_eq!(decoded.to_bytes().unwrap(), bytes);
}

#[test]
fn conservative_erosion_transfers_material_across_a_chunk_boundary() {
    let bake = TerrainBake::bake(
        GRID,
        &flat(vec![
            TerrainOperation::Sculpt {
                brush: brush(4000, 2000, 1, TerrainFalloff::Constant),
                delta_mm: 1200,
            },
            TerrainOperation::Erode {
                iterations: 4,
                talus_mm: 100,
                strength: 1000,
            },
        ]),
        |_| None,
    )
    .unwrap();
    let samples = bake.heightfield.samples_mm();
    assert_eq!(samples.iter().sum::<i32>(), 1200);
    assert!(samples.iter().all(|&sample| (0..1200).contains(&sample)));
    assert!(at(&bake, 3, 2) > 0);
    assert!(at(&bake, 5, 2) > 0);
}

#[test]
fn invalid_drafts_and_excessive_work_return_errors() {
    let wrap = |op| flat(vec![op]);
    let invalid_delta = TerrainHeightDelta {
        sample: [4, 2],
        delta_mm: 1,
    };
    assert!(matches!(
        TerrainBake::bake(
            GRID,
            &wrap(TerrainOperation::SculptDelta {
                deltas: vec![invalid_delta; 2]
            }),
            |_| None
        ),
        Err(TerrainError::Validation(TerrainValidationError::Edit(_)))
    ));
    let full = brush(0, 0, MAX_TERRAIN_EXTENT_MM, TerrainFalloff::Smooth);
    assert!(matches!(
        TerrainBake::bake(
            GRID,
            &wrap(TerrainOperation::Paint {
                brush: full,
                layer: "grass".into(),
                weight: 1,
                mask: Some("missing".into()),
            }),
            |_| None
        ),
        Err(TerrainError::MissingMask { index: 0, .. })
    ));
    let broad = TerrainLayout {
        cells_x: MAX_CELLS_PER_AXIS,
        cells_z: MAX_CELLS_PER_AXIS,
        ..GRID
    };
    assert!(matches!(
        TerrainBake::bake(
            broad,
            &wrap(TerrainOperation::Erode {
                iterations: MAX_TERRAIN_ITERATIONS,
                talus_mm: 100,
                strength: 1000,
            }),
            |_| None
        ),
        Err(TerrainError::EditBudget { index: 0, .. })
    ));
    let wide_spacing = TerrainLayout {
        spacing_mm: MAX_TERRAIN_EXTENT_MM / u32::from(MAX_CELLS_PER_AXIS),
        ..GRID
    };
    let max_radius = TerrainBake::bake(
        wide_spacing,
        &wrap(TerrainOperation::Sculpt {
            brush: brush(
                MAX_TERRAIN_EXTENT_MM as i32 - 800_000,
                0,
                MAX_TERRAIN_EXTENT_MM,
                TerrainFalloff::Smooth,
            ),
            delta_mm: MAX_HEIGHT_MM,
        }),
        |_| None,
    )
    .unwrap();
    assert!(!max_radius.changed_height_chunks().is_empty());
    assert_eq!(
        max_radius.heightfield,
        Heightfield::from_bytes(&max_radius.heightfield.to_bytes()).unwrap()
    );
}
