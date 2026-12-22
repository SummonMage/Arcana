//! Round-trip tests for the local durable object store adapter.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use arcana_storage::{AssetRecord, Digest, ObjectStore, StorageError};
use arcana_storage_local::{LocalStore, ProjectLayout};

/// A unique temp directory for one test, created eagerly.
fn temp_root(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "arcana-storage-local-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn sample_record(digest: Digest, byte_count: u64) -> AssetRecord {
    AssetRecord {
        id: "vehicles/car".to_string(),
        record_path: "assets/vehicles/car.asset.json".to_string(),
        content_type: "model/gltf-binary".to_string(),
        digest,
        byte_count,
        rights: "original".to_string(),
        source_scope: Default::default(),
        import: serde_json::Map::new(),
        dependencies: vec![],
    }
}

#[test]
fn put_get_round_trip_and_idempotence() {
    let root = temp_root("roundtrip");
    let store = LocalStore::new(&root);
    let bytes = b"arcana content-addressed bytes".to_vec();

    let digest = store.put(&bytes, Some("application/octet-stream")).unwrap();
    assert_eq!(digest, Digest::of(&bytes));
    assert!(Digest::is_valid_hex(&digest.0));
    assert!(store.contains(&digest));

    // Second put of identical content is idempotent: same digest, no error.
    let again = store.put(&bytes, None).unwrap();
    assert_eq!(again, digest);

    // get returns identical bytes, every time.
    assert_eq!(store.get(&digest).unwrap(), bytes);
    assert_eq!(store.get(&digest).unwrap(), bytes);

    // Object lands at <root>/objects/sha256/<first2>/<digest>.
    let expected_path = root
        .join("objects")
        .join("sha256")
        .join(&digest.0[..2])
        .join(&digest.0);
    assert_eq!(store.object_path(&digest), expected_path);
    assert!(expected_path.is_file());

    // The shard directory holds exactly the object and its sidecar: no temp
    // files are left behind by the atomic write.
    let shard = expected_path.parent().unwrap();
    let entries: Vec<_> = fs::read_dir(shard).unwrap().collect();
    assert_eq!(entries.len(), 2, "expected object + sidecar only");

    fs::remove_dir_all(&root).ok();
}

#[test]
fn put_skips_rewrite_when_object_present() {
    let root = temp_root("idempotent");
    let store = LocalStore::new(&root);
    let bytes = b"stable bytes".to_vec();
    let digest = store.put(&bytes, None).unwrap();
    let path = store.object_path(&digest);

    let first = fs::metadata(&path).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    // A different content type must not rewrite either object or sidecar.
    store.put(&bytes, Some("text/plain")).unwrap();
    let second = fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(first, second, "existing object must not be rewritten");

    fs::remove_dir_all(&root).ok();
}

#[test]
fn get_verifies_length_and_content() {
    let root = temp_root("corrupt");
    let store = LocalStore::new(&root);
    let bytes = b"original content".to_vec();
    let digest = store.put(&bytes, None).unwrap();
    let path = store.object_path(&digest);

    // Overwrite the object with different bytes of the same length.
    let corrupted = b"ORIGINAL CONTENT".to_vec();
    assert_eq!(corrupted.len(), bytes.len());
    fs::write(&path, &corrupted).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), bytes.len() as u64);
    match store.get(&digest) {
        Err(StorageError::DigestMismatch {
            expected, actual, ..
        }) => {
            assert_eq!(expected, digest.0);
            assert_eq!(actual, Digest::of(&corrupted).0);
        }
        other => panic!("expected digest mismatch, got {other:?}"),
    }
    // contains is presence, not content verification.
    assert!(store.contains(&digest));
    assert!(matches!(
        store.put(&bytes, None),
        Err(StorageError::DigestMismatch { .. })
    ));

    // Truncation is also a mismatch (length changes).
    let truncated = bytes.len() - 1;
    fs::write(&path, &bytes[..truncated]).unwrap();
    match store.get(&digest) {
        Err(StorageError::DigestMismatch { .. }) => {}
        other => panic!("expected digest mismatch, got {other:?}"),
    }

    // A missing object file is NotFound.
    fs::remove_file(&path).unwrap();
    assert!(!store.contains(&digest));
    match store.get(&digest) {
        Err(StorageError::NotFound(d)) => assert_eq!(d, digest.0),
        other => panic!("expected NotFound, got {other:?}"),
    }

    fs::remove_dir_all(&root).ok();
}

#[test]
fn missing_digest_is_not_found() {
    let root = temp_root("missing");
    let store = LocalStore::new(&root);
    let digest = Digest::of(b"absent object");

    assert!(!store.contains(&digest));
    match store.get(&digest) {
        Err(StorageError::NotFound(d)) => assert_eq!(d, digest.0),
        other => panic!("expected NotFound, got {other:?}"),
    }
    match store.meta(&digest) {
        Err(StorageError::NotFound(d)) => assert_eq!(d, digest.0),
        other => panic!("expected NotFound, got {other:?}"),
    }

    // Invalid digest strings are simply not found.
    let bogus = Digest("not-a-sha256".to_string());
    assert!(!store.contains(&bogus));
    assert!(matches!(store.get(&bogus), Err(StorageError::NotFound(_))));
    assert!(matches!(store.meta(&bogus), Err(StorageError::NotFound(_))));

    fs::remove_dir_all(&root).ok();
}

#[test]
fn contains_and_meta_are_correct() {
    let root = temp_root("meta");
    let store = LocalStore::new(&root);
    let bytes = b"meta test payload".to_vec();

    let missing = Digest::of(b"never stored");
    assert!(!store.contains(&missing));
    assert!(matches!(
        store.meta(&missing),
        Err(StorageError::NotFound(_))
    ));

    let digest = store.put(&bytes, Some("model/gltf-binary")).unwrap();
    assert!(store.contains(&digest));
    let meta = store.meta(&digest).unwrap();
    assert_eq!(meta.digest, digest);
    assert_eq!(meta.byte_count, bytes.len() as u64);
    assert_eq!(meta.content_type.as_deref(), Some("model/gltf-binary"));

    // Sidecar removed: meta falls back to facts derived from the object.
    fs::remove_file(store.meta_path(&digest)).unwrap();
    let fallback = store.meta(&digest).unwrap();
    assert_eq!(fallback.digest, digest);
    assert_eq!(fallback.byte_count, bytes.len() as u64);
    assert_eq!(fallback.content_type, None);

    fs::remove_dir_all(&root).ok();
}

#[test]
fn asset_record_verifies_against_store() {
    let root = temp_root("records");
    let store = LocalStore::new(&root);
    let bytes = b"glb-ish payload".to_vec();
    let digest = store.put(&bytes, Some("model/gltf-binary")).unwrap();

    let record = sample_record(digest.clone(), bytes.len() as u64);
    record.verify(&store).unwrap();

    // Wrong byte count is reported as a mismatch against the real length.
    let mut bad = record.clone();
    bad.byte_count += 1;
    match bad.verify(&store) {
        Err(StorageError::DigestMismatch {
            expected, actual, ..
        }) => {
            assert_eq!(expected, (bytes.len() as u64 + 1).to_string());
            assert_eq!(actual, bytes.len().to_string());
        }
        other => panic!("expected mismatch, got {other:?}"),
    }

    // Unknown digest is NotFound.
    let mut unknown = record.clone();
    unknown.digest = Digest::of(b"some other bytes");
    assert!(matches!(
        unknown.verify(&store),
        Err(StorageError::NotFound(_))
    ));

    fs::remove_dir_all(&root).ok();
}

#[test]
fn project_layout_maps_plan_paths() {
    let layout = ProjectLayout::new("/games/my-game", "/home/user/.local/share", "my-game");

    assert_eq!(layout.project_root(), Path::new("/games/my-game"));
    assert_eq!(layout.data_root(), Path::new("/home/user/.local/share"));
    assert_eq!(layout.project_id(), "my-game");

    assert_eq!(
        layout.arcana_toml(),
        PathBuf::from("/games/my-game/arcana.toml")
    );
    assert_eq!(layout.scenes_dir(), PathBuf::from("/games/my-game/scenes"));
    assert_eq!(
        layout.prefabs_dir(),
        PathBuf::from("/games/my-game/prefabs")
    );
    assert_eq!(layout.assets_dir(), PathBuf::from("/games/my-game/assets"));
    assert_eq!(
        layout.generated_dir(),
        PathBuf::from("/games/my-game/generated")
    );
    assert_eq!(
        layout.objects_json(),
        PathBuf::from("/games/my-game/metadata/objects.json")
    );
    assert_eq!(
        layout.asset_records_json(),
        PathBuf::from("/games/my-game/metadata/asset_records.json")
    );
    assert_eq!(
        layout.inference_dir(),
        PathBuf::from("/games/my-game/metadata/inference")
    );
    assert_eq!(
        layout.object_store_dir(),
        PathBuf::from("/home/user/.local/share/arcana/projects/my-game/objects/sha256")
    );

    // The layout's store roots at the object store directory.
    assert_eq!(layout.local_store().root(), layout.object_store_dir());
}

#[test]
fn project_layout_ensure_dirs_and_store_end_to_end() {
    let root = temp_root("layout");
    let layout = ProjectLayout::new(root.join("project"), root.join("data"), "demo");

    layout.ensure_dirs().unwrap();
    for dir in [
        layout.scenes_dir(),
        layout.prefabs_dir(),
        layout.assets_dir(),
        layout.generated_dir(),
        layout.inference_dir(),
        layout.object_store_dir(),
    ] {
        assert!(dir.is_dir(), "missing directory {:?}", dir);
    }

    // The layout's store works end to end, inside the plan's object path.
    let store = layout.local_store();
    let bytes = b"layout payload".to_vec();
    let digest = store.put(&bytes, None).unwrap();
    assert!(store
        .object_path(&digest)
        .starts_with(layout.object_store_dir()));
    assert_eq!(store.get(&digest).unwrap(), bytes);

    let record = sample_record(digest.clone(), bytes.len() as u64);
    record.verify(&store).unwrap();

    fs::remove_dir_all(&root).ok();
}
