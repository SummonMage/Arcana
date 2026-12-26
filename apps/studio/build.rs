use std::{env, fs, io::ErrorKind, path::PathBuf, process::Command};

const VERSION: &str = "sculta 0.4.7";

// Both path dependencies still use version 0.1.0 for their single-view
// and multi-view APIs. Track each checkout independently until versioned.
fn detect_multiview(cfg: &str, source: &str, function: &str) {
    println!("cargo:rustc-check-cfg=cfg({cfg})");
    println!("cargo:rerun-if-changed={source}");
    let contents =
        fs::read_to_string(source).unwrap_or_else(|err| panic!("cannot inspect {source}: {err}"));
    let declaration = format!("pub fn {function}(");
    if contents
        .lines()
        .any(|line| line.trim_start().starts_with(&declaration))
    {
        println!("cargo:rustc-cfg={cfg}");
    }
}

fn main() {
    detect_multiview(
        "trellis_multiview",
        "../../../TRELLIS.2-rs/src/generation.rs",
        "generate_cropped_multi",
    );
    detect_multiview(
        "triposg_multiview",
        "../../../TripoSG-rs/src/model.rs",
        "generate_multi_with_progress_and_vram_limit",
    );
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
