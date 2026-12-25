use std::{env, fs, io::ErrorKind, path::PathBuf, process::Command};

const VERSION: &str = "sculta 0.4.7";

fn main() {
    println!("cargo:rerun-if-env-changed=ARCANA_SCULTA");
    println!("cargo:rerun-if-env-changed=ARCANA_DESKTOP_LIBRARY_PATH");
    println!("cargo:rerun-if-env-changed=PATH");
    assert_eq!(
        env::var("HOST").unwrap(),
        env::var("TARGET").unwrap(),
        "Studio must be built natively to verify and bundle {VERSION}"
    );
    assert!(
        matches!(
            env::var("CARGO_CFG_TARGET_OS").as_deref(),
            Ok("linux" | "macos")
        ),
        "Studio bundles {VERSION} on Linux and macOS only"
    );

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        if let Ok(path) = env::var("ARCANA_DESKTOP_LIBRARY_PATH") {
            println!("cargo:rustc-link-arg-bin=arcana-studio=-Wl,-rpath,{path}");
        }
    }

    let input = match env::var_os("ARCANA_SCULTA") {
        Some(path) => {
            let path = PathBuf::from(path);
            assert!(path.is_absolute(), "ARCANA_SCULTA must be an absolute path");
            path
        }
        None => env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join("sculta"))
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("{VERSION} is required to build Studio; use nix-shell")),
    };
    println!("cargo:rerun-if-changed={}", input.display());
    let input = input
        .canonicalize()
        .unwrap_or_else(|err| panic!("cannot resolve {}: {err}", input.display()));
    println!("cargo:rerun-if-changed={}", input.display());
    let output = Command::new(&input)
        .arg("--version")
        .output()
        .unwrap_or_else(|err| panic!("cannot start {}: {err}", input.display()));
    let found = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && found.trim() == VERSION,
        "Studio requires {VERSION}; {} reported {:?} ({})",
        input.display(),
        found.trim(),
        output.status
    );
    let destination = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("sculta");
    // Nix store inputs are read-only, and copy preserves those permissions.
    if let Err(err) = fs::remove_file(&destination) {
        assert_eq!(
            err.kind(),
            ErrorKind::NotFound,
            "cannot replace bundled Sculta: {err}"
        );
    }
    fs::copy(&input, &destination)
        .unwrap_or_else(|err| panic!("cannot bundle {}: {err}", input.display()));
    println!("cargo:rustc-env=ARCANA_SCULTA_VERSION={VERSION}");
}
