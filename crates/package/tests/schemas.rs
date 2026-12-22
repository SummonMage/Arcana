//! Emit one serialized sample per schema-covered type so the
//! hand-written JSON Schemas in `schemas/` can be validated against real
//! Rust output (see also the companion check script in `schemas/`).

use std::fs;
use std::path::Path;

use arcana_package::{GuestProfile, IncludedAsset, ReleaseManifest};
use arcana_project::{Component, Entity, EntityId, Manifest, ProjectId, Scene, Version};
use arcana_storage::{AssetRecord, Digest};

fn version() -> Version {
    Version {
        major: 0,
        minor: 1,
        patch: 0,
    }
}

fn write_sample(dir: &Path, name: &str, json: &str) {
    let path = dir.join(name);
    fs::write(&path, json).expect("write sample");
    // Sanity: the sample is valid JSON.
    serde_json::from_str::<serde_json::Value>(json).expect("sample parses");
}

#[test]
fn emit_schema_samples() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/arcana-schema-samples");
    fs::create_dir_all(&dir).expect("create samples dir");

    // arcana.project.schema.json <- arcana_project::Manifest (TOML shape,
    // validated here as its JSON representation).
    let manifest = Manifest {
        project: ProjectId("driving-demo".into()),
        format: version(),
        engine: version(),
        entry_scene: "scenes/main.scene.json".into(),
        bevy: Some("0.15.3".into()),
        license: Some("MIT".into()),
    };
    write_sample(
        &dir,
        "project.json",
        &serde_json::to_string_pretty(&manifest).expect("manifest json"),
    );

    // arcana.scene.schema.json <- Scene/Entity/Component.
    let scene = Scene {
        name: "main".into(),
        entities: vec![Entity {
            id: EntityId("car".into()),
            prefab: Some("vehicles/car".into()),
            components: vec![
                Component {
                    kind: "Transform".into(),
                    data: serde_json::json!({"translation": [0.0, 0.0, 0.0]}),
                },
                Component {
                    kind: "Mesh".into(),
                    data: serde_json::json!(null),
                },
            ],
        }],
    };
    write_sample(
        &dir,
        "scene.json",
        &serde_json::to_string_pretty(&scene).expect("scene json"),
    );

    // arcana.asset-record.schema.json <- AssetRecord.
    let record = AssetRecord {
        id: "vehicles/car".into(),
        record_path: "assets/vehicles/car.asset.json".into(),
        content_type: "model/gltf-binary".into(),
        digest: Digest::of(b"car"),
        byte_count: 3,
        rights: "CC0-1.0".into(),
        source_scope: Default::default(),
        import: serde_json::Map::new(),
        dependencies: vec![],
    };
    write_sample(
        &dir,
        "asset-record.json",
        &serde_json::to_string_pretty(&record).expect("record json"),
    );

    // arcana.release.schema.json <- ReleaseManifest.
    let release = ReleaseManifest {
        name: "driving-demo".into(),
        version: version(),
        engine: version(),
        format_version: version(),
        entry_scene: "scenes/main.scene.json".into(),
        guest_profile: GuestProfile::Native,
        project_files: vec![],
        assets: vec![IncludedAsset {
            id: "vehicles/car".into(),
            path: "objects/sha256/4a5e6b1c".into(),
            content_type: "model/gltf-binary".into(),
            digest: record.digest.clone(),
            byte_count: 3,
            rights: "CC0-1.0".into(),
        }],
    };
    write_sample(
        &dir,
        "release.json",
        &serde_json::to_string_pretty(&release).expect("release json"),
    );

    println!("schema samples written to {}", dir.display());
}
