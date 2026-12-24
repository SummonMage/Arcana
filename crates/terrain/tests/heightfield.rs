use arcana_project::terrain::{
    HeightmapImport, TerrainLayout, TerrainRecipe, TerrainShape, TerrainValidationError,
    MAX_CELLS_PER_AXIS, MAX_HEIGHT_MM, TERRAIN_VERSION,
};
use arcana_terrain::{ChunkCoord, Heightfield, TerrainError};

const LAYOUT: TerrainLayout = TerrainLayout {
    version: TERRAIN_VERSION,
    cells_x: 3,
    cells_z: 2,
    chunk_cells: 2,
    spacing_mm: 1500,
};

#[test]
fn recipe_has_stable_v1_samples() {
    let recipe = TerrainRecipe {
        version: TERRAIN_VERSION,
        seed: 42,
        base_mm: 100,
        shape: TerrainShape::Hills {
            amplitude_mm: 1000,
            feature_cells: 2,
        },
    };
    let hills = Heightfield::bake(LAYOUT, recipe).unwrap();
    assert_eq!(
        hills.samples_mm(),
        [302, 306, 310, 483, 456, 296, 135, 293, 611, 286, -39, 103]
    );
    assert_ne!(
        hills,
        Heightfield::bake(LAYOUT, TerrainRecipe { seed: 43, ..recipe }).unwrap()
    );
    let ridges = Heightfield::bake(
        LAYOUT,
        TerrainRecipe {
            shape: TerrainShape::Ridges {
                amplitude_mm: 1000,
                feature_cells: 2,
            },
            ..recipe
        },
    )
    .unwrap();
    assert_eq!(
        ridges.samples_mm(),
        [897, 893, 889, 716, 743, 903, 1064, 906, 588, 913, 960, 1096]
    );
    assert_eq!(
        Heightfield::bake(
            LAYOUT,
            TerrainRecipe {
                shape: TerrainShape::Flat,
                ..recipe
            }
        )
        .unwrap()
        .samples_mm(),
        [100; 12]
    );
    assert!(matches!(
        Heightfield::bake(
            LAYOUT,
            TerrainRecipe {
                base_mm: i32::MAX,
                ..recipe
            }
        ),
        Err(TerrainError::Validation(TerrainValidationError::Height))
    ));
}

#[test]
fn baked_bytes_are_portable_and_strictly_validated() {
    let layout = TerrainLayout {
        cells_x: 1,
        cells_z: 1,
        ..LAYOUT
    };
    let field = Heightfield::new(layout, vec![0, 1, -1, 256]).unwrap();
    let golden = [
        b'A', b'R', b'T', b'H', 1, 0, 1, 0, 1, 0, 2, 0, 220, 5, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 255,
        255, 255, 255, 0, 1, 0, 0,
    ];
    assert_eq!(field.to_bytes(), golden);
    assert_eq!(Heightfield::from_bytes(&golden).unwrap(), field);
    for n in 0..golden.len() {
        assert!(Heightfield::from_bytes(&golden[..n]).is_err());
    }
    let mut bytes = golden.to_vec();
    bytes.push(0);
    assert!(matches!(
        Heightfield::from_bytes(&bytes),
        Err(TerrainError::Length)
    ));
    let mut bad = golden;
    bad[4] = 2;
    assert!(matches!(
        Heightfield::from_bytes(&bad),
        Err(TerrainError::Validation(TerrainValidationError::Version(2)))
    ));
    for cells_x in [0, MAX_CELLS_PER_AXIS + 1] {
        let mut bad = golden;
        bad[6..8].copy_from_slice(&cells_x.to_le_bytes());
        assert!(matches!(
            Heightfield::from_bytes(&bad),
            Err(TerrainError::Validation(TerrainValidationError::Grid))
        ));
    }
    let mut bad = golden;
    bad[16..20].copy_from_slice(&(MAX_HEIGHT_MM + 1).to_le_bytes());
    assert!(matches!(
        Heightfield::from_bytes(&bad),
        Err(TerrainError::Validation(TerrainValidationError::Height))
    ));
}

#[test]
fn png_uses_full_16_bits_and_keeps_row_orientation() {
    let layout = TerrainLayout {
        cells_x: 1,
        cells_z: 1,
        ..LAYOUT
    };
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 2, 2);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[0, 0, 0, 1, 128, 0, 255, 255])
            .unwrap();
        writer.finish().unwrap();
    }
    let options = HeightmapImport {
        min_mm: -1000,
        max_mm: 64535,
    };
    let field = Heightfield::import_png(layout, options, &png).unwrap();
    assert_eq!(field.samples_mm(), [-1000, -999, 31768, 64535]);
    assert_eq!(field.ground_height(0.0, 1.5), Some(31.768));
    assert!(matches!(
        Heightfield::import_png(LAYOUT, options, &png),
        Err(TerrainError::PngFormat { .. })
    ));
    assert!(Heightfield::import_png(layout, options, &png[..png.len() - 10]).is_err());
}

#[test]
fn mesh_and_ground_agree_through_partial_chunks_and_at_the_outer_edge() {
    let field = Heightfield::new(
        LAYOUT,
        vec![0, 0, 600, 100, 0, 2000, 300, 400, -100, 500, 1300, 800],
    )
    .unwrap();
    let coords: Vec<_> = field.chunks().collect();
    assert_eq!(
        coords,
        [ChunkCoord { x: 0, z: 0 }, ChunkCoord { x: 1, z: 0 }]
    );
    let left = field.chunk_mesh(coords[0]).unwrap();
    let right = field.chunk_mesh(coords[1]).unwrap();
    assert_eq!(left.indices.len(), 24);
    assert_eq!(right.indices.len(), 12);
    for z in 0..=2 {
        assert_eq!(left.positions[z * 3 + 2], right.positions[z * 2]);
        assert_eq!(left.normals[z * 3 + 2], right.normals[z * 2]);
    }
    for mesh in [left, right] {
        for [x, y, z] in mesh.positions.iter().copied() {
            assert_eq!(field.ground_height(x, z), Some(y));
        }
        for face in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [face[0], face[1], face[2]].map(|i| mesh.positions[i as usize]);
            assert!((b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]) > 0.0);
            let centroid = |axis| (a[axis] + b[axis] + c[axis]) / 3.0;
            let height = field.ground_height(centroid(0), centroid(2)).unwrap();
            assert!((height - centroid(1)).abs() < 1e-6);
        }
    }
    assert!((field.ground_height(3.0, 0.75).unwrap() - 0.45).abs() < 1e-6);
    assert!(field.chunk_mesh(ChunkCoord { x: u16::MAX, z: 0 }).is_none());
    for point in [
        (-0.01, 0.0),
        (4.51, 3.0),
        (0.0, f32::NAN),
        (f32::INFINITY, 0.0),
    ] {
        assert_eq!(field.ground_height(point.0, point.1), None);
    }
}
