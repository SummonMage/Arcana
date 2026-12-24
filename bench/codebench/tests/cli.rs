use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_arcana-codebench"))
        .args(args)
        .output()
        .unwrap()
}

fn ok(args: &[&str]) -> Output {
    let output = cli(args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn path(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn local_import_preserves_bytes_and_rejects_invalid_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("dataset");
    let dst = dir.path().join("studio");
    let entry = "3DCodeData/PlantPot_000";
    let caption = "Clay pot — ochre.\r\n";
    let image = b"RIFF\x04\0\0\0WEBP";
    put(
        &src,
        &format!("{entry}/captions/caption_object.txt"),
        caption.as_bytes(),
    );
    put(&src, &format!("{entry}/renders/Image_005.webp"), image);
    put(&src, &format!("{entry}/PlantPot_000.py"), b"do not import");
    let args = ["import", path(&src), path(&dst), "PlantPot_000"];
    ok(&args);
    let item = dst.join("PlantPot_000");
    assert_eq!(
        fs::read(item.join("caption.txt")).unwrap(),
        caption.as_bytes()
    );
    assert_eq!(fs::read(item.join("preview.webp")).unwrap(), image);
    assert!(!item.join("PlantPot_000.py").exists());
    assert!(item.join("NOTICE.txt").exists());
    let manifest: Value =
        serde_json::from_slice(&fs::read(item.join("provenance.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["entry"]["files"][1]["upstream_path"],
        format!("{entry}/renders/Image_005.webp")
    );
    assert_eq!(
        manifest["entry"]["files"][1]["sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(manifest["provenance"]["source"], "local_unverified");
    assert_eq!(manifest["provenance"]["revision"], Value::Null);
    assert!(!cli(&args).status.success());
    assert!(!cli(&["import", path(&src), path(&dst), "../Tank_000"])
        .status
        .success());

    let invalid = "3DCodeData/Empty_000";
    put(
        &src,
        &format!("{invalid}/captions/caption_object.txt"),
        b"valid caption",
    );
    put(
        &src,
        &format!("{invalid}/renders/Image_005.webp"),
        b"not webp",
    );
    assert!(!cli(&["import", path(&src), path(&dst), "Empty_000"])
        .status
        .success());
    assert!(!dst.join("Empty_000").exists());
    let oversize = vec![b'a'; 128 * 1024 + 1];
    put(
        &src,
        &format!("{invalid}/captions/caption_object.txt"),
        &oversize,
    );
    let failure = cli(&["import", path(&src), path(&dst), "Empty_000"]);
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("131072-byte limit"));
}

fn triangle_glb(translation: f32, bad_index: bool) -> Vec<u8> {
    let document = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"translation": [translation, 0, 0], "children": [1]}, {"mesh": 0, "scale": [2, 2, 1]}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
        "buffers": [{"byteLength": 42}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 36},
            {"buffer": 0, "byteOffset": 36, "byteLength": 6}
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0,0,0], "max": [1,1,0]},
            {"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}
        ]
    });
    let mut vertices: Vec<u8> = [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    vertices.extend(
        [0_u16, 1, if bad_index { 3 } else { 2 }]
            .into_iter()
            .flat_map(u16::to_le_bytes),
    );
    gltf::Glb {
        header: gltf::binary::Header {
            magic: *b"glTF",
            version: 2,
            length: 0,
        },
        json: serde_json::to_vec(&document).unwrap().into(),
        bin: Some(vertices.into()),
    }
    .to_vec()
    .unwrap()
}

#[test]
fn tasks_references_and_scoring_end_to_end() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("dataset");
    let tasks = root.path().join("tasks");
    let candidates = root.path().join("candidates");
    let refs = root.path().join("refs");
    let ids = ["Pot_seed0", "Cup_seed0", "Vase_seed0", "Bowl_seed0"];
    for id in ids {
        for prompt in ["prompt_description.txt", "prompt_instruction.txt"] {
            put(
                &src,
                &format!("3DCodeBench/{id}/{prompt}"),
                b"Object prompt\r\n",
            );
        }
        for angle in ["005", "015", "025", "035"] {
            put(
                &src,
                &format!("3DCodeBench_ModelLogs/inputs/{id}/images/Image_{angle}.png"),
                b"\x89PNG\r\n\x1a\n",
            );
        }
    }
    let mut task_args = vec!["tasks", path(&src), path(&tasks), "all"];
    task_args.extend(ids);
    ok(&task_args);
    assert_eq!(
        fs::read(tasks.join("Pot_seed0/prompt_description.txt")).unwrap(),
        b"Object prompt\r\n"
    );
    assert_eq!(
        fs::read(tasks.join("Pot_seed0/Image_035.png")).unwrap(),
        b"\x89PNG\r\n\x1a\n"
    );

    put(
        &src,
        "3DCodeData/Pot_000/Pot_000_geo.glb",
        &triangle_glb(1., false),
    );
    ok(&["references", path(&src), path(&refs), "Pot_seed0"]);
    assert_eq!(
        fs::read(refs.join("Pot_seed0.glb")).unwrap(),
        triangle_glb(1., false)
    );
    put(&candidates, "Pot_seed0.glb", &triangle_glb(3., false));
    put(&candidates, "Cup_seed0.glb", &triangle_glb(0., true));
    put(&candidates, "Bowl_seed0.glb", b"glTF\x02\0\0\0\0\0\0\0");
    let scored = ok(&[
        "score",
        path(&tasks.join("tasks.json")),
        path(&candidates),
        path(&refs),
    ]);
    let report: Value = serde_json::from_slice(&scored.stdout).unwrap();
    assert_eq!(report["valid_candidates"], 1);
    assert_eq!(report["missing_candidates"], 1);
    assert_eq!(report["invalid_candidates"], 2);
    assert_eq!(report["compared_pairs"], 1);
    let shape = &report["rows"][0]["candidate"]["geometry"];
    assert_eq!(shape["triangles"], 1);
    assert_eq!(shape["surface_area"], 2.0);
    assert_eq!(shape["bounds"]["min"], json!([3.0, 0.0, 0.0]));
    assert_eq!(shape["bounds"]["max"], json!([5.0, 2.0, 0.0]));
    let comparison = &report["rows"][0]["comparison"];
    assert_eq!(comparison["aabb_iou"], Value::Null);
    assert_eq!(comparison["candidate_to_reference_surface_area_ratio"], 1.0);
    assert!(
        (comparison["center_distance_over_reference_diagonal"]
            .as_f64()
            .unwrap()
            - 0.5_f64.sqrt())
        .abs()
            < 1e-12
    );
    assert_eq!(report["rows"][1]["candidate"]["status"], "invalid");
    assert_eq!(report["rows"][2]["candidate"]["status"], "missing");
    assert_eq!(report["rows"][3]["candidate"]["status"], "invalid");
}
