use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use arcana_native_loader::cargo::ScratchDir;

const MANIFEST: &str = r#"
[package]
name = "studio-native-fixture"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]
"#;
const LOCK: &str =
    "version = 4\n\n[[package]]\nname = \"studio-native-fixture\"\nversion = \"0.1.0\"\n";
const ABI: &str = include_str!("../../../../crates/native-loader/src/abi.rs");
const SOURCE: &str = r#"
mod abi;
mod setting;

use abi::ArcanaPluginEntry;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

static STATE: AtomicU8 = AtomicU8::new(0);

extern "C" fn init(_: u32) -> i32 {
    STATE.store(setting::INITIAL, Relaxed);
    0
}

extern "C" fn snapshot(_: u32, out: *mut u8, capacity: usize) -> i64 {
    if capacity == 0 {
        return -1;
    }
    unsafe { out.write(STATE.load(Relaxed)) };
    1
}

extern "C" fn restore(_: u32, data: *const u8, len: usize) -> i32 {
    if len != 1 {
        return -1;
    }
    STATE.store(unsafe { data.read() }, Relaxed);
    0
}

#[no_mangle]
pub extern "C" fn arcana_plugin_entry() -> *const ArcanaPluginEntry {
    static ENTRY: ArcanaPluginEntry =
        ArcanaPluginEntry::new(Some(init), None, Some(snapshot), Some(restore), None);
    &ENTRY
}

#[test]
fn initial_state_must_be_positive() {
    assert!(setting::INITIAL > 0);
}
"#;

pub const SETTING_PATH: &str = "src/setting.rs";
pub const ORIGINAL: &str = "pub const INITIAL: u8 = 1;\n";

pub fn project() -> ScratchDir {
    let root = ScratchDir::new().expect("fixture directory");
    fs::create_dir(root.path().join("src")).expect("fixture sources");
    fs::write(root.path().join("Cargo.toml"), MANIFEST).expect("fixture manifest");
    fs::write(root.path().join("Cargo.lock"), LOCK).expect("fixture lockfile");
    fs::write(root.path().join("src/lib.rs"), SOURCE).expect("fixture plugin");
    fs::write(root.path().join("src/abi.rs"), ABI).expect("fixture ABI");
    fs::write(root.path().join(SETTING_PATH), ORIGINAL).expect("fixture setting");
    root
}

pub fn contents(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn visit(root: &Path, dir: &Path, entries: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if entry.file_type().unwrap().is_dir() {
                entries.insert(relative, None);
                visit(root, &path, entries);
            } else {
                entries.insert(relative, Some(fs::read(&path).unwrap()));
            }
        }
    }
    let mut entries = BTreeMap::new();
    visit(root, root, &mut entries);
    entries
}
