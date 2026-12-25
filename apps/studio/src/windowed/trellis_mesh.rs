/// Add area-weighted smooth normals to a freshly generated, indexed GLB.
pub(super) fn smooth_generated_glb(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    use bevy::math::Vec3;

    let mut glb = gltf::binary::Glb::from_slice(bytes)?;
    let doc = gltf::Gltf::from_slice(&glb.json)?;
    let mesh = doc
        .meshes()
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing mesh"))?;
    let primitive = mesh
        .primitives()
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing primitive"))?;
    let reader = primitive.reader(|_| glb.bin.as_deref());
    let points: Vec<Vec3> = reader
        .read_positions()
        .ok_or_else(|| anyhow::anyhow!("missing positions"))?
        .map(Vec3::from_array)
        .collect();
    let mut indices = reader
        .read_indices()
        .ok_or_else(|| anyhow::anyhow!("missing indices"))?
        .into_u32();
    let mut normals = vec![Vec3::ZERO; points.len()];
    while let (Some(a), Some(b), Some(c)) = (indices.next(), indices.next(), indices.next()) {
        let [a, b, c] = [a, b, c].map(|i| i as usize);
        let [Some(pa), Some(pb), Some(pc)] = [a, b, c].map(|i| points.get(i)) else {
            anyhow::bail!("invalid generated triangle index");
        };
        let normal = (*pb - *pa).cross(*pc - *pa);
        for index in [a, b, c] {
            normals[index] += normal;
        }
    }

    let mut json: serde_json::Value = serde_json::from_slice(&glb.json)?;
    let buffer = glb
        .bin
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("missing GLB buffer"))?
        .to_mut();
    let offset = buffer.len();
    for normal in &normals {
        for axis in normal.try_normalize().unwrap_or(Vec3::Y).to_array() {
            buffer.extend_from_slice(&axis.to_le_bytes());
        }
    }
    json["buffers"][0]["byteLength"] = buffer.len().into();
    let views = json["bufferViews"].as_array_mut().unwrap();
    let view = views.len();
    views.push(serde_json::json!({
        "buffer": 0, "byteOffset": offset, "byteLength": buffer.len() - offset, "target": 34962
    }));
    let accessors = json["accessors"].as_array_mut().unwrap();
    let accessor = accessors.len();
    accessors.push(serde_json::json!({
        "bufferView": view, "componentType": 5126, "count": normals.len(), "type": "VEC3"
    }));
    json["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = accessor.into();
    glb.json = serde_json::to_vec(&json)?.into();
    Ok(glb.to_vec()?)
}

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
        assert!(two_sided_glb(&imported.to_vec().unwrap())
            .unwrap()
            .is_none());
    }
}
