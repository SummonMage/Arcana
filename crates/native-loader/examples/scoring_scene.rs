//! The minimal headless scene: load an externally built scoring plugin, run a
//! fixed workload, and record the baseline.
//!
//! This is the smallest end-to-end demonstration of trusted native plugin
//! iteration. It loads the sample scoring dynamic library by path — the same
//! kind of artifact MAGE will build — records the plugin's content hash and the
//! ABI version the host accepted, runs the fixed scoring workload, and writes
//! the recorded baseline to `fixtures/scoring.json` for the replay test to
//! verify against.
//!
//! Run it with:
//!
//! ```sh
//! cargo run -p arcana-native-loader --example scoring_scene
//! ```

use std::path::PathBuf;

use arcana_native_loader::{run_scoring, NativePlugin, ABI_VERSION};

fn main() {
    let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");

    // Record the compatibility checks: the content hash of the library that ran
    // and the ABI version the host accepted before any plugin logic ran.
    println!("plugin:        {}", plugin.path().display());
    println!("plugin hash:   {}", plugin.file_hash());
    println!(
        "abi version:   {} (host accepts {})",
        plugin.entry().abi_version,
        ABI_VERSION
    );

    // Run the fixed workload and record what the plugin produced.
    let baseline = run_scoring(&plugin, 1).expect("the scoring workload runs");
    println!();
    println!("baseline:");
    println!("  input:       {:?}", baseline.input);
    println!("  ticks:       {}", baseline.ticks);
    println!("  score:       {}", baseline.score);
    println!("  output hash: {}", baseline.output_hash);

    // Write the recorded baseline so the replay test can verify it.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    std::fs::create_dir_all(&dir).expect("the fixture directory exists");
    let json = serde_json::to_string_pretty(&baseline).expect("the baseline serializes");
    std::fs::write(dir.join("scoring.json"), json).expect("the fixture writes");
    println!();
    println!(
        "recorded baseline to {}",
        dir.join("scoring.json").display()
    );
}

/// Locate the sample scoring plugin's dynamic library.
///
/// The example binary lives in the target directory's `examples` directory. The
/// plugin's cdylib is a dev-dependency of this crate, so Cargo builds it into
/// the `deps` directory; a copy may also sit in the profile directory from an
/// explicit build. This searches the `deps` directory first — the freshly built
/// library — then the profile directory, so the example works whether or not
/// the plugin was also built as a top-level target.
fn sample_plugin_path() -> PathBuf {
    let file_name = format!(
        "{}arcana_sample_scoring.{}",
        if cfg!(windows) { "" } else { "lib" },
        std::env::consts::DLL_EXTENSION
    );
    let profile_dir = {
        let mut path = std::env::current_exe().expect("the example has a path");
        path.pop(); // the examples directory
        path.pop(); // the target directory's profile directory
        path
    };
    let deps_candidate = profile_dir.join("deps").join(&file_name);
    if deps_candidate.is_file() {
        return deps_candidate;
    }
    profile_dir.join(file_name)
}
