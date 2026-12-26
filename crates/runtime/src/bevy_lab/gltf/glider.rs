//! An original paper glider. Generate the GLB in memory; no project asset directory is needed.
use bevy::gltf::gltf::binary::{Glb, Header};
use serde_json::{Value, json};

// A 2x2 RGB PNG of white, cool blue and ivory paper.
const PAPER: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8,
    2, 0, 0, 0, 253, 212, 154, 115, 0, 0, 0, 23, 73, 68, 65, 84, 120, 156, 99, 248, 255, 255,
    255, 215, 95, 255, 25, 166, 237, 188, 243, 225, 217, 9, 0, 78, 51, 10, 181, 109, 106, 175, 161,
    0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[derive(Default)]
struct Buffer {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Buffer {
    fn view(&mut self, bytes: impl IntoIterator<Item = u8>) -> usize {
        self.data.resize(self.data.len().next_multiple_of(4), 0);
        let offset = self.data.len();
        self.data.extend(bytes);
        self.views.push(json!({
            "buffer": 0, "byteOffset": offset, "byteLength": self.data.len() - offset
        }));
        self.views.len() - 1
    }

    fn floats(&mut self, kind: &str, count: usize, values: &[f32]) -> usize {
        let view = self.view(values.iter().copied().flat_map(f32::to_le_bytes));
        self.accessors.push(json!({
            "bufferView": view, "count": count, "componentType": 5126, "type": kind
        }));
        self.accessors.len() - 1
    }
}

pub(super) fn glb(flat: bool) -> Vec<u8> {
    let mut buffer = Buffer::default();
    let image = buffer.view(PAPER.iter().copied());
    let uv = buffer.floats("VEC2", 3, &[0.5, 1., 0., 0., 1., 0.]);
    let fold = buffer.floats("SCALAR", 3, &[1., 0., 0.45]);
    let weights = buffer.floats("VEC4", 3, &[1., 0., 0., 0.].repeat(3));
    let mut primitives = Vec::new();
    let nose = [0., 1.5, 0.];
    let tail = [0., -1.4, 0.4];
    for side in [-1., 1.] {
        let tip = [side * 2., -0.85, 0.];
        let ridge = [side * 0.55, -0.55, 0.55];
        for (material, points) in [[nose, tip, ridge], [nose, ridge, tail]].iter().enumerate() {
            let position = buffer.floats("VEC3", 3, &points.concat());
            for (key, compare) in [("min", f32::min as fn(f32, f32) -> f32), ("max", f32::max)] {
                buffer.accessors[position][key] = json!([0, 1, 2].map(|axis| {
                    points.iter().map(|v| v[axis]).reduce(compare).unwrap()
                }));
            }
            let mut attributes = json!({"POSITION": position, "TEXCOORD_0": uv});
            if flat {
                attributes["_FOLD"] = json!(fold);
            } else {
                let joint = u8::from(side > 0. && material == 0);
                let view = buffer.view([joint, 0, 0, 0].repeat(3));
                attributes["JOINTS_0"] = json!(buffer.accessors.len());
                attributes["WEIGHTS_0"] = json!(weights);
                buffer.accessors.push(json!({
                    "bufferView": view, "count": 3, "componentType": 5121, "type": "VEC4"
                }));
            }
            primitives.push(json!({"attributes":attributes,"material":material}));
        }
    }
    let times = buffer.floats("SCALAR", 3, &[0., 1., 2.]);
    buffer.accessors[times]["min"] = json!([0.]);
    buffer.accessors[times]["max"] = json!([2.]);
    let animations = [("Flap", 0.5_f32), ("Glide", -0.5)].map(|(name, angle)| {
        let keys = buffer.floats("VEC4", 3, &[
            0., 0., 0., 1., 0., angle.sin(), 0., angle.cos(), 0., 0., 0., 1.
        ]);
        json!({
            "name": name, "samplers": [{"input": times, "output": keys}],
            "channels": [{"sampler": 0, "target": {"node": 3, "path": "rotation"}}]
        })
    });
    let mut document = json!({
        "asset": {"version":"2.0"},
        "scene":0,
        "scenes":[
            {"name":"Solo","nodes":[0],"extras":{"weather":"clear"}},
            {"name":"Bank","nodes":[4]}
        ],
        "nodes":[
            {"name":"Glider","children":[1,2],"extras":{"pilot":"Finch"}},
            {"name":"Paper","mesh":0},
            {"name":"Body","children":[3]},
            {"name":"Wing"},
            {"name":"Banked","children":[0],"rotation":[0.,0.,0.5,0.8660254]}
        ],
        "meshes":[{"name":"Folds","primitives":primitives,"extras":{"paper":"vellum"}}],
        "materials":[
            {"name":"Wings","doubleSided":true,"extras":{"finish":"matte"},
             "pbrMetallicRoughness":{"baseColorTexture":{"index":0},
             "baseColorFactor":[0.06,0.7,0.98,1.],"metallicFactor":0.}},
            {"name":"Keel","doubleSided":true,
             "pbrMetallicRoughness":{"baseColorFactor":[1.,0.32,0.06,1.],"metallicFactor":0.}}
        ],
        "textures":[{"source":0}],"images":[{"bufferView":image,"mimeType":"image/png"}],
        "buffers":[{"byteLength":buffer.data.len()}],
        "bufferViews":buffer.views, "accessors":buffer.accessors
    });
    if flat {
        document["extensionsUsed"] = json!(["ARCANA_mesh_2d"]);
        document["extensions"] = json!({"ARCANA_mesh_2d":{"attribute":"_FOLD"}});
    } else {
        document["nodes"][1]["skin"] = json!(0);
        document["skins"] = json!([{"joints":[2,3],"skeleton":2}]);
        document["extensionsUsed"] = json!(["ARCANA_blend"]);
        document["extensions"] = json!({"ARCANA_blend":{"clips":["Flap","Glide"]}});
        document["animations"] = json!(animations);
    }
    Glb {
        header: Header { magic: *b"glTF", version: 2, length: 0 },
        json: serde_json::to_vec(&document).unwrap().into(),
        bin: Some(buffer.data.into()),
    }
    .to_vec()
    .unwrap()
}
