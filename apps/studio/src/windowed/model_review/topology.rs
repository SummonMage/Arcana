//! Count edge incidence on the selected scene, not the UV-split index buffer.
//! Weld across primitives of one instance, never across separate objects.

use bevy::math::{DMat4, DVec3};
use std::collections::HashMap;

#[derive(Default, Debug, serde::Serialize)]
pub(super) struct Topology {
    welded_positions: usize,
    boundary_edges: usize,
    nonmanifold_edges: usize,
    degenerate_triangles: usize,
    duplicate_triangles: usize,
}

impl Topology {
    /// Requires arcana_content validation (bounded scene, triangles, valid indices).
    pub(super) fn measure_validated(bytes: &[u8]) -> Result<Self, String> {
        let glb = gltf::Gltf::from_slice_without_validation(bytes).map_err(|e| e.to_string())?;
        let bin = glb.blob.as_deref().ok_or("Missing binary buffer")?;
        let scene = glb
            .default_scene()
            .or_else(|| glb.scenes().next())
            .ok_or("Missing scene")?;
        let mut pending: Vec<_> = scene.nodes().map(|node| (node, DMat4::IDENTITY)).collect();
        let mut result = Self::default();
        while let Some((node, parent)) = pending.pop() {
            let local = node.transform().matrix().map(|col| col.map(f64::from));
            let world = parent * DMat4::from_cols_array_2d(&local);
            pending.extend(node.children().map(|child| (child, world)));
            if let Some(mesh) = node.mesh() {
                result.add_instance(mesh, bin, world)?;
            }
        }
        if result.welded_positions == 0 {
            return Err("Selected scene contains no triangles".into());
        }
        Ok(result)
    }

    fn add_instance(
        &mut self,
        mesh: gltf::Mesh<'_>,
        bin: &[u8],
        world: DMat4,
    ) -> Result<(), String> {
        let mut welded = HashMap::new();
        let mut faces = Vec::new();
        for primitive in mesh.primitives() {
            let reader = primitive.reader(|_| Some(bin));
            let points = reader
                .read_positions()
                .ok_or("Missing positions")?
                .map(|point| world.transform_point3(DVec3::from_array(point.map(f64::from))))
                .collect::<Vec<_>>();
            let indices: Vec<u32> = match reader.read_indices() {
                Some(indices) => indices.into_u32().collect(),
                None => (0..points.len() as u32).collect(),
            };
            for tri in indices.chunks_exact(3) {
                let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| points[i as usize]);
                if !a.is_finite() || !b.is_finite() || !c.is_finite() {
                    return Err("Non-finite transformed position".into());
                }
                // Exact equality (including ±0), not a tolerance that can
                // close a real gap or collapse a very small triangle.
                let mut face = [a, b, c].map(|p| {
                    let key = p.to_array().map(|v| if v == 0.0 { 0 } else { v.to_bits() });
                    let id = welded.len() as u32;
                    *welded.entry(key).or_insert(id)
                });
                if (b - a).cross(c - a) == DVec3::ZERO {
                    self.degenerate_triangles += 1;
                    continue;
                }
                face.sort_unstable();
                faces.push(face);
            }
        }
        self.welded_positions += welded.len();
        drop(welded);
        // Sort compact IDs rather than keeping a large hash table for every edge.
        faces.sort_unstable();
        self.duplicate_triangles += faces.windows(2).filter(|pair| pair[0] == pair[1]).count();
        let mut edges = Vec::with_capacity(3 * faces.len());
        for [a, b, c] in faces {
            edges.extend([[a, b], [a, c], [b, c]]);
        }
        edges.sort_unstable();
        for group in edges.chunk_by(|a, b| a == b) {
            match group.len() {
                1 => self.boundary_edges += 1,
                2 => {}
                _ => self.nonmanifold_edges += 1,
            }
        }
        Ok(())
    }

    pub(super) fn invalid(&self) -> bool {
        self.nonmanifold_edges != 0
            || self.degenerate_triangles != 0
            || self.duplicate_triangles != 0
    }

    pub(super) fn report(&self) -> String {
        let mut report = format!(
            "Position-welded: {} boundary edge{}, {} nonmanifold edge{}",
            self.boundary_edges,
            if self.boundary_edges == 1 { "" } else { "s" },
            self.nonmanifold_edges,
            if self.nonmanifold_edges == 1 { "" } else { "s" }
        );
        if self.degenerate_triangles != 0 || self.duplicate_triangles != 0 {
            report.push_str(&format!(
                ", {} degenerate triangles, {} duplicate triangles",
                self.degenerate_triangles, self.duplicate_triangles
            ));
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_content::{validate, ContentFormat};
    use serde_json::json;

    // Unindexed triangles with duplicated seam vertices, as in an atlas bake.
    fn fixture(triangles: &[[usize; 3]]) -> Vec<u8> {
        let points: [[f32; 3]; 5] = [
            [0., 0., 0.],
            [1., 0., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [0., 1., 1.],
        ];
        let bin: Vec<u8> = triangles
            .iter()
            .flatten()
            .flat_map(|&i| points[i])
            .flat_map(f32::to_le_bytes)
            .collect();
        let doc = json!({
            "asset": {"version": "2.0"},
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [{"buffer": 0, "byteLength": bin.len()}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": triangles.len()*3,
                           "type": "VEC3", "min": [0,0,0], "max": [1,1,1]}]
        });
        gltf::Glb {
            header: gltf::binary::Header {
                magic: *b"glTF",
                version: 2,
                length: 0,
            },
            json: doc.to_string().into_bytes().into(),
            bin: Some(bin.into()),
        }
        .to_vec()
        .unwrap()
    }

    fn measure(triangles: &[[usize; 3]]) -> Topology {
        let bytes = fixture(triangles);
        validate(ContentFormat::Glb, &bytes).unwrap();
        Topology::measure_validated(&bytes).unwrap()
    }

    #[test]
    fn seams_are_welded_and_open_surfaces_are_reported_not_blocked() {
        let closed = measure(&[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]);
        assert_eq!(closed.welded_positions, 4);
        assert_eq!(closed.boundary_edges, 0);
        assert!(!closed.invalid());
        let open = fixture(&[[0, 2, 1], [0, 1, 3]]);
        let (_, metrics) = super::super::render_contact_sheet(&open).unwrap();
        let topology = &metrics["position_welded_topology"];
        assert_eq!(topology["boundary_edges"], 4);
        assert_eq!(topology["nonmanifold_edges"], 0);
        assert!(metrics["structural_rejection"].is_null());
    }

    #[test]
    fn shared_edge_with_three_incident_faces_skips_critic_and_rejects() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fan.glb");
        std::fs::write(&path, fixture(&[[0, 2, 1], [0, 1, 3], [0, 1, 4]])).unwrap();
        let verdict = crate::windowed::generation_ports::review(
            &dir.path().join("missing.png"),
            &path,
            false,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        assert!(!verdict.accepted);
        assert_eq!(verdict.score, 0);
        assert!(verdict
            .reason
            .contains("6 boundary edges, 1 nonmanifold edge"));
    }

    #[test]
    fn duplicates_and_collapsed_faces_do_not_pass_as_closed_meshes() {
        let mesh = measure(&[[0, 2, 1], [0, 1, 2], [0, 0, 3]]);
        assert_eq!(mesh.duplicate_triangles, 1);
        assert_eq!(mesh.degenerate_triangles, 1);
        assert!(mesh.invalid());
    }

    #[test]
    #[ignore = "requires the local TripoSR baked GLB"]
    fn real_triposr_bake_reports_twelve_boundary_edges() {
        let bytes = std::fs::read("/tmp/arcana-real-work/triposr/baked.glb").unwrap();
        validate(ContentFormat::Glb, &bytes).unwrap();
        let topology = Topology::measure_validated(&bytes).unwrap();
        assert_eq!(topology.welded_positions, 4493);
        assert_eq!(topology.boundary_edges, 12);
        assert_eq!(topology.nonmanifold_edges, 0);
        assert!(!topology.invalid());
    }
}
