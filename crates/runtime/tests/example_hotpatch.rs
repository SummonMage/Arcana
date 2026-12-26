//! Live replacement of an Update system's native body, not Bevy's optional
//! Dioxus/Subsecond integration. Only the small patch is compiled between frames.
#![cfg(target_os = "linux")]

use bevy::prelude::*;
use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Command,
};

const SOURCE: &str = r#"
#[no_mangle]
pub extern "C" fn update_text(count: &mut u32) -> *const std::ffi::c_char {
    *count += 1;
    c"before".as_ptr()
}
"#;

struct PatchDir(PathBuf);

impl PatchDir {
    fn compile(&self, source: &str) {
        fs::write(self.0.join("system.rs"), source).unwrap();
        let result = Command::new("rustc")
            .current_dir(&self.0)
            .args([
                "--edition=2021",
                "--crate-type=cdylib",
                "system.rs",
                "-o",
                "next.so",
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        fs::rename(self.0.join("next.so"), self.0.join("system.so")).unwrap();
    }
}

impl Drop for PatchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Load the current file on each tick, copying its output before unloading it.
// Bevy's Text and Rust-owned allocations never cross the shared library ABI.
#[allow(unsafe_code)]
fn run_body(path: &Path, count: &mut u32) -> String {
    #[link(name = "dl")]
    extern "C" {
        fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
        fn dlerror() -> *const c_char;
    }
    const RTLD_NOW: c_int = 2;
    type UpdateText = extern "C" fn(&mut u32) -> *const c_char;
    let path = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: We compile only the fixture above into a private directory. Both
    // versions export the same C signature and return a static C string valid
    // until dlclose. Neither the function pointer nor the string escapes.
    unsafe {
        let handle = dlopen(path.as_ptr(), RTLD_NOW);
        if handle.is_null() {
            let error = dlerror();
            assert!(!error.is_null(), "dlopen failed without a diagnostic");
            panic!("dlopen failed: {:?}", CStr::from_ptr(error));
        }
        let symbol = dlsym(handle, b"update_text\0".as_ptr().cast());
        assert!(!symbol.is_null(), "missing update_text");
        let update_text: UpdateText = std::mem::transmute(symbol);
        let label = CStr::from_ptr(update_text(count))
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(dlclose(handle), 0);
        label
    }
}

#[test]
#[ignore = "compiles and loads native Rust code in a private temporary directory"]
fn hotpatching_systems() {
    #[derive(Component)]
    struct Count(u32);

    let dir = std::env::temp_dir().join(format!("arcana-hotpatch-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let patch = PatchDir(dir);
    patch.compile(SOURCE);
    let library = patch.0.join("system.so");

    let mut app = App::new();
    let label = app.world_mut().spawn((Text::default(), Count(0))).id();
    app.add_systems(
        Update,
        move |ui: Single<(&mut Text, &mut Count)>, mut count: Local<u32>| {
            let (mut text, mut observed) = ui.into_inner();
            text.0 = run_body(&library, &mut count);
            observed.0 = *count;
        },
    );
    let mut frame = |expected: &str, count: u32| {
        app.update();
        assert_eq!(app.world().get::<Text>(label).unwrap().0, expected);
        assert_eq!(app.world().get::<Count>(label).unwrap().0, count);
    };
    frame("before", 1);
    frame("before", 2);

    // Only edit and rebuild the system body. Its Local and label must survive,
    // and the new arithmetic must execute on the very next Update.
    patch.compile(&SOURCE.replace("before", "after").replace("+= 1", "+= 10"));
    frame("after", 12);
    frame("after", 22);
}
