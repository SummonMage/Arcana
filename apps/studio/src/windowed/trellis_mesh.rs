/// Give TRELLIS exports without materials a double-sided surface.
pub(super) fn two_sided_glb(bytes: &[u8]) -> anyhow::Result<Option<Vec<u8>>> {
    let mut glb = gltf::binary::Glb::from_slice(bytes)?;
    let mut doc: serde_json::Value = serde_json::from_slice(&glb.json)?;
    if doc["asset"]["generator"] != "TRELLIS.2-rs" || doc.get("materials").is_some() {
        return Ok(None);
    }
    let Some(meshes) = doc["meshes"].as_array_mut() else {
        return Ok(None);
    };
    let mut changed = false;
    for mesh in meshes {
        if let Some(primitives) = mesh["primitives"].as_array_mut() {
            for primitive in primitives {
                if let Some(primitive) = primitive.as_object_mut() {
                    primitive.entry("material").or_insert(serde_json::json!(0));
                    changed = true;
                }
            }
        }
    }
    if !changed {
        return Ok(None);
    }
    doc["materials"] = serde_json::json!([{"doubleSided": true}]);
    glb.json = serde_json::to_vec(&doc)?.into();
    Ok(Some(glb.to_vec()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unmaterialed_trellis_glbs_get_a_double_sided_material() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mesh.glb");
        let mesh = trellis2::mesh::Mesh {
            vertices: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            triangles: vec![[0, 1, 2]],
        };
        trellis2::mesh::write_glb(&path, &mesh).unwrap();
        let source = std::fs::read(path).unwrap();
        let repaired = two_sided_glb(&source).unwrap().unwrap();
        let glb = gltf::binary::Glb::from_slice(&repaired).unwrap();
        assert_eq!(glb.bin, gltf::binary::Glb::from_slice(&source).unwrap().bin);
        let document = gltf::Gltf::from_slice(&repaired).unwrap().document;
        let material = document
            .meshes()
            .next()
            .unwrap()
            .primitives()
            .next()
            .unwrap()
            .material();
        assert!(material.double_sided());
        assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Opaque);
        assert!(two_sided_glb(&repaired).unwrap().is_none());

        let mut imported = gltf::binary::Glb::from_slice(&source).unwrap();
        let mut doc: serde_json::Value = serde_json::from_slice(&imported.json).unwrap();
        doc["asset"]["generator"] = serde_json::json!("An external exporter");
        imported.json = serde_json::to_vec(&doc).unwrap().into();
        assert!(
            two_sided_glb(&imported.to_vec().unwrap())
                .unwrap()
                .is_none()
        );
    }
}
