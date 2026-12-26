//! Shared `BevyMesh` geometry and material conversion for Studio and runtime.
//! See Bevy's `examples/3d/{3d_shapes,clearcoat,specular_tint,transparency_3d}.rs`.

use arcana_project::bevy_mesh::{MeshAlpha, MeshSpec, Shape};
use bevy::{camera::primitives::MeshAabb, prelude::*};

/// Profiles like a sector or pentagon aren't centered on their bounding box.
/// Fit the generated vertices, including any tessellation error, to unit bounds.
/// Bevy's scale operation also transforms normals for non-uniform scales.
fn fit_solid(solid: impl Into<Mesh>) -> Mesh {
    let mut mesh = solid.into();
    let bounds = mesh.get_aabb().expect("built-in solid has vertices");
    mesh.translate_by(-Vec3::from(bounds.center));
    mesh.scale_by((Vec3::from(bounds.half_extents) * 2.0).recip());
    mesh
}

/// Make a centered primitive. Extruded shapes use XY profiles with depth along Z.
pub fn primitive(shape: Shape) -> Mesh {
    const WALL: f32 = 0.1;
    match shape {
        Shape::Cuboid => Cuboid::default().into(),
        Shape::Sphere => Sphere::new(0.5).mesh().uv(32, 16),
        // Bevy's default sphere builder uses a smooth icosphere.
        Shape::IcoSphere => fit_solid(Sphere::new(0.5)),
        Shape::Plane => Plane3d::default().mesh().size(1.0, 1.0).build(),
        Shape::Cylinder => Cylinder::default().into(),
        Shape::Circle => Circle::new(0.5).into(),
        Shape::Cone => Cone::default().into(),
        Shape::Frustum => ConicalFrustum {
            height: 1.0,
            ..default()
        }
        .into(),
        Shape::Capsule => Mesh::from(Capsule3d::new(0.25, 0.5)).scaled_by(Vec3::new(2.0, 1.0, 2.0)),
        Shape::Torus => Mesh::from(Torus::new(0.25, 0.5)).scaled_by(Vec3::new(1.0, 4.0, 1.0)),
        Shape::Tetrahedron => Tetrahedron::new(
            Vec3::new(0.5, 0.5, 0.5),
            Vec3::new(-0.5, -0.5, 0.5),
            Vec3::new(-0.5, 0.5, -0.5),
            Vec3::new(0.5, -0.5, -0.5),
        )
        .into(),
        Shape::ExtrudedTriangle => fit_solid(Extrusion::new(Triangle2d::default(), 1.0)),
        Shape::ExtrudedRhombus => fit_solid(Extrusion::new(Rhombus::default(), 1.0)),
        Shape::ExtrudedPentagon => fit_solid(Extrusion::new(RegularPolygon::new(0.5, 5), 1.0)),
        Shape::ExtrudedHexagon => fit_solid(Extrusion::new(RegularPolygon::new(0.5, 6), 1.0)),
        Shape::ExtrudedCapsule => fit_solid(Extrusion::new(Capsule2d::default(), 1.0)),
        Shape::ExtrudedAnnulus => fit_solid(Extrusion::new(Annulus::default(), 1.0)),
        Shape::ExtrudedSector => fit_solid(Extrusion::new(CircularSector::default(), 1.0)),
        Shape::ExtrudedSegment => fit_solid(Extrusion::new(CircularSegment::default(), 1.0)),
        Shape::RectangleFrame => fit_solid(Extrusion::new(Rectangle::default().to_ring(WALL), 1.0)),
        Shape::CapsuleFrame => fit_solid(Extrusion::new(Capsule2d::default().to_ring(WALL), 1.0)),
        Shape::HexagonFrame => fit_solid(Extrusion::new(
            RegularPolygon::new(0.5, 6).to_ring(WALL),
            1.0,
        )),
    }
}

/// Preserve automatic blending for existing scenes unless the author picks a mode.
pub fn material(spec: MeshSpec) -> StandardMaterial {
    let [r, g, b] = spec.color.map(|v| v as f32);
    let [sr, sg, sb] = spec.specular_tint.map(|v| v as f32);
    let [er, eg, eb] = spec.emissive.map(|v| v as f32);
    let emission = Color::srgb(er, eg, eb).to_linear();
    let strength = spec.emissive_strength as f32;
    let mut material = StandardMaterial {
        base_color: Color::srgba(r, g, b, spec.alpha as f32),
        metallic: spec.metallic as f32,
        perceptual_roughness: spec.roughness as f32,
        reflectance: spec.reflectance as f32,
        specular_tint: Color::srgb(sr, sg, sb),
        clearcoat: spec.clearcoat as f32,
        clearcoat_perceptual_roughness: spec.clearcoat_roughness as f32,
        emissive: LinearRgba::rgb(
            emission.red * strength,
            emission.green * strength,
            emission.blue * strength,
        ),
        alpha_mode: match spec.alpha_mode {
            MeshAlpha::Auto if spec.alpha < 1.0 => AlphaMode::Blend,
            MeshAlpha::Auto | MeshAlpha::Opaque => AlphaMode::Opaque,
            MeshAlpha::Blend => AlphaMode::Blend,
            MeshAlpha::Mask => AlphaMode::Mask(spec.alpha_cutoff as f32),
            MeshAlpha::Premultiplied => AlphaMode::Premultiplied,
            MeshAlpha::AlphaToCoverage => AlphaMode::AlphaToCoverage,
            MeshAlpha::Add => AlphaMode::Add,
            MeshAlpha::Multiply => AlphaMode::Multiply,
        },
        double_sided: spec.double_sided,
        unlit: spec.unlit,
        ..default()
    };
    if spec.double_sided {
        material.cull_mode = None;
    }
    material
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;
    use serde_json::json;

    #[test]
    fn smooth_and_extruded_shapes_have_unit_bounds_and_lit_surfaces() {
        for name in [
            "ico_sphere",
            "extruded_triangle",
            "extruded_rhombus",
            "extruded_pentagon",
            "extruded_hexagon",
            "extruded_capsule",
            "extruded_annulus",
            "extruded_sector",
            "extruded_segment",
            "rectangle_frame",
            "capsule_frame",
            "hexagon_frame",
        ] {
            let spec = MeshSpec::parse(&json!({"shape": name})).unwrap();
            let mesh = primitive(spec.shape);
            let bounds = mesh.get_aabb().unwrap();
            assert!(bounds.center.length() < 1e-5, "{name}");
            assert!(
                Vec3::from(bounds.half_extents).abs_diff_eq(Vec3::splat(0.5), 1e-5),
                "{name}"
            );
            let Some(VertexAttributeValues::Float32x3(normals)) =
                mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
            else {
                panic!("{name} has no vertex normals");
            };
            assert_eq!(normals.len(), mesh.count_vertices(), "{name}");
            assert!(
                normals.iter().all(|n| Vec3::from(*n).is_normalized()),
                "{name}"
            );
        }
    }

    #[test]
    fn explicit_transparency_modes_override_alpha() {
        for (name, expected) in [
            ("auto", AlphaMode::Blend),
            ("opaque", AlphaMode::Opaque),
            ("blend", AlphaMode::Blend),
            ("premultiplied", AlphaMode::Premultiplied),
            ("alpha_to_coverage", AlphaMode::AlphaToCoverage),
            ("add", AlphaMode::Add),
            ("multiply", AlphaMode::Multiply),
        ] {
            let spec = MeshSpec::parse(&json!({
                "shape": "sphere", "alpha": 0.25, "alpha_mode": name
            }))
            .unwrap();
            assert_eq!(material(spec).alpha_mode, expected);
        }
    }

    #[test]
    fn masked_clearcoat_preserves_material_channels() {
        let spec = MeshSpec::parse(&json!({
            "shape": "extruded_rhombus", "alpha_mode": "mask", "alpha_cutoff": 0.3,
            "clearcoat": 0.9, "clearcoat_roughness": 0.12, "specular_tint": [0.5, 0.2, 1.0],
            "emissive": [0.5, 0.0, 0.0], "emissive_strength": 10, "double_sided": true
        }))
        .unwrap();
        let mat = material(spec);
        assert_eq!(mat.alpha_mode, AlphaMode::Mask(0.3));
        assert_eq!(mat.clearcoat, 0.9);
        assert_eq!(mat.clearcoat_perceptual_roughness, 0.12);
        assert_eq!(mat.specular_tint, Color::srgb(0.5, 0.2, 1.0));
        assert!((mat.emissive.red - 2.14041).abs() < 1e-4);
        assert!(mat.double_sided && mat.cull_mode.is_none());
    }
}
