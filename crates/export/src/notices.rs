//! Third-party notices for Arcana exports (PLAN.md box 84).
//!
//! Every export bundle carries a `THIRD-PARTY-NOTICES` file. It:
//!
//! * preserves MAGE's MIT notice verbatim,
//! * records Bevy's `MIT OR Apache-2.0` election (Apache-2.0 is selected for
//!   this project),
//! * attributes every workspace dependency with its license,
//! * embeds the full MIT and Apache-2.0 license texts, and
//! * flags dependencies whose terms still need review.
//!
//! The dependency list is *derived* from the workspace `[workspace.dependencies]`
//! table (read from the repository-root `Cargo.toml` at compile-adjacent run
//! time), so it tracks the real dependency graph instead of a hand-maintained
//! copy. Licenses come from a curated map sourced from each crate's published
//! `license` field; anything not covered by that map is surfaced for review
//! rather than guessed.

use std::path::Path;

/// File name of the third-party notices written into every export bundle.
pub const THIRD_PARTY_NOTICES_FILE: &str = "THIRD-PARTY-NOTICES";

/// Full MIT license text, vendored at `LICENSES/MIT.txt`.
pub const MIT_LICENSE_TEXT: &str = include_str!("../../../LICENSES/MIT.txt");

/// Full Apache-2.0 license text, vendored at `LICENSES/Apache-2.0.txt`.
pub const APACHE_LICENSE_TEXT: &str = include_str!("../../../LICENSES/Apache-2.0.txt");

/// MAGE's preserved MIT notice. The MAGE engine (`mage-core`) is a path
/// dependency of this workspace and is MIT-licensed; its notice is reproduced
/// here so the election is not lost when the project (Apache-2.0) ships.
pub const MAGE_NOTICE: &str = "\
MIT License

Copyright (c) 2026 LiveLaughLizard

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.";

/// How a workspace dependency is sourced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepKind {
    /// A crates.io dependency (declared with a version requirement).
    CratesIo,
    /// A git dependency (declared with a `git` source).
    Git,
    /// A path dependency that lives inside this workspace (first-party).
    LocalPath,
    /// A path dependency that lives outside this workspace (e.g. MAGE).
    ExternalPath,
}

impl DepKind {
    /// A human-readable label for the kind.
    pub fn label(self) -> &'static str {
        match self {
            DepKind::CratesIo => "crates.io",
            DepKind::Git => "git",
            DepKind::LocalPath => "workspace path",
            DepKind::ExternalPath => "external path",
        }
    }
}

/// A single dependency as declared in `[workspace.dependencies]`.
#[derive(Debug, Clone)]
pub struct WorkspaceDep {
    /// Crate / dependency name.
    pub name: String,
    /// crates.io version requirement, when declared with a version.
    pub version: Option<String>,
    /// Local path, when declared with a path.
    pub path: Option<String>,
    /// Git URL, when declared with a git source.
    pub git: Option<String>,
    /// Pinned git revision, when declared.
    pub rev: Option<String>,
}

impl WorkspaceDep {
    /// Classifies how the dependency is sourced.
    pub fn kind(&self) -> DepKind {
        if self.git.is_some() {
            DepKind::Git
        } else if let Some(path) = &self.path {
            if path.starts_with("..") {
                DepKind::ExternalPath
            } else {
                DepKind::LocalPath
            }
        } else if self.version.is_some() {
            DepKind::CratesIo
        } else {
            // Unknown declaration shape; treat as crates.io for reporting and
            // let the review pass flag it if its license is also unknown.
            DepKind::CratesIo
        }
    }

    /// A short human-readable source description for the notices file.
    pub fn source(&self) -> String {
        match self.kind() {
            DepKind::CratesIo => match &self.version {
                Some(v) => format!("crates.io {v}"),
                None => "crates.io (version not declared)".to_string(),
            },
            DepKind::Git => {
                let rev = self.rev.as_deref().unwrap_or("unpinned");
                format!("git {} (rev {rev})", self.git.as_deref().unwrap_or("<url>"))
            }
            DepKind::LocalPath => format!(
                "workspace path {}",
                self.path.as_deref().unwrap_or("<path>")
            ),
            DepKind::ExternalPath => format!("path {}", self.path.as_deref().unwrap_or("<path>")),
        }
    }
}

/// A dependency rendered for the notices file.
#[derive(Debug, Clone)]
pub struct DependencyNotice {
    /// Crate / dependency name.
    pub name: String,
    /// How the dependency is sourced (crates.io / git / workspace path / ...).
    pub kind: DepKind,
    /// Human-readable source description.
    pub source: String,
    /// License expression, or `"review required"` when unknown.
    pub license: String,
    /// A selection / modification note (e.g. Bevy's Apache-2.0 election).
    pub note: Option<String>,
    /// Whether this dependency still needs human review.
    pub needs_review: bool,
    /// Why the dependency needs review, when it does.
    pub review_reason: Option<String>,
}

/// Returns the curated license expression for a known dependency, if any.
///
/// These values are taken from each crate's published `license` field (see the
/// workspace `Cargo.toml` `[workspace.dependencies]` list). Returning `None`
/// means "unknown / not covered" so the caller can surface it for review rather
/// than inventing a term.
fn curated_license(name: &str) -> Option<&'static str> {
    let license = match name {
        // Election recorded per PLAN.md box 84.
        "bevy" => "MIT OR Apache-2.0",
        // Standard Rust ecosystem dual license.
        "serde" | "serde_json" | "thiserror" | "anyhow" | "sha2" | "glam" | "git2" | "hex"
        | "hmac" | "ureq" | "toml" | "tokio" => "MIT OR Apache-2.0",
        // Apache-2.0 with the LLVM exception.
        "wasmtime" => "Apache-2.0 WITH LLVM-exception",
        // Permissive but single/atypical terms.
        "libloading" => "ISC",
        "zip" => "MIT",
        "axum" => "MIT",
        // Git dependency; terms come from the pinned revision.
        "foundry_mile" => "MIT",
        // MAGE engine, embedded as a path dependency.
        "mage-core" => "MIT",
        _ => return None,
    };
    Some(license)
}

/// Returns the selection / modification note for a dependency, if any.
fn curated_note(name: &str) -> Option<&'static str> {
    match name {
        "bevy" => Some("MIT OR Apache-2.0, Apache-2.0 selected."),
        _ => None,
    }
}

/// The project's own license, applied to first-party workspace crates.
const WORKSPACE_LICENSE: &str = "Apache-2.0";

/// Whether a license expression is one of the project's "clean" dual/atypical
/// terms that need no review beyond the election already recorded.
fn is_clean_license(license: &str) -> bool {
    matches!(
        license,
        "MIT OR Apache-2.0" | "Apache-2.0 WITH LLVM-exception"
    )
}

/// Builds the review reason for a dependency, or `None` when it needs no review.
fn review_reason(dep: &WorkspaceDep, license: Option<&str>) -> Option<String> {
    // First-party workspace crates are the project itself; not reviewed here.
    if dep.kind() == DepKind::LocalPath {
        return None;
    }
    // MAGE is a known, preserved MIT dependency with its own section.
    if dep.name == "mage-core" {
        return None;
    }
    let Some(license) = license else {
        return Some("license terms unknown — review required".to_string());
    };
    if dep.kind() == DepKind::Git {
        return Some(format!(
            "git-sourced dependency; terms taken from the pinned revision ({license})"
        ));
    }
    if is_clean_license(license) {
        return None;
    }
    Some(format!(
        "single/atypical terms ({license}); confirm compatibility with the project's Apache-2.0 selection"
    ))
}

#[derive(serde::Deserialize)]
struct RootManifest {
    workspace: WorkspaceSection,
}

#[derive(serde::Deserialize)]
struct WorkspaceSection {
    dependencies: std::collections::BTreeMap<String, toml::Value>,
}

/// Reads the repository-root `Cargo.toml` relative to this crate.
fn read_root_cargo_toml() -> Option<String> {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let root = Path::new(manifest_dir).parent()?.parent()?;
    std::fs::read_to_string(root.join("Cargo.toml")).ok()
}

/// Derives the workspace dependency list from `[workspace.dependencies]`.
///
/// Returns an empty vector when the root manifest cannot be read or parsed;
/// callers should fall back to a curated list in that case.
pub fn workspace_dependencies() -> Vec<WorkspaceDep> {
    let Some(text) = read_root_cargo_toml() else {
        return Vec::new();
    };
    let Ok(root) = toml::from_str::<RootManifest>(&text) else {
        return Vec::new();
    };
    let mut deps: Vec<WorkspaceDep> = root
        .workspace
        .dependencies
        .into_iter()
        .map(|(name, value)| match value {
            toml::Value::String(version) => WorkspaceDep {
                name,
                version: Some(version),
                path: None,
                git: None,
                rev: None,
            },
            toml::Value::Table(table) => WorkspaceDep {
                name,
                version: table
                    .get("version")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                path: table
                    .get("path")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                git: table
                    .get("git")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                rev: table
                    .get("rev")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            },
            _ => WorkspaceDep {
                name,
                version: None,
                path: None,
                git: None,
                rev: None,
            },
        })
        .collect();
    deps.sort_by(|a, b| a.name.cmp(&b.name));
    deps
}

/// Builds the full dependency-notice list for the current workspace.
///
/// Every entry carries its source, license (or `"review required"`), any
/// selection note, and whether it still needs review.
pub fn dependency_notices() -> Vec<DependencyNotice> {
    workspace_dependencies()
        .into_iter()
        .map(|dep| {
            // First-party workspace crates carry the project's own license,
            // not "review required" — they are not third-party terms to vet.
            let license = match (dep.kind(), curated_license(&dep.name)) {
                (DepKind::LocalPath, None) => Some(WORKSPACE_LICENSE),
                (_, curated) => curated,
            };
            let needs_review = review_reason(&dep, license).is_some();
            DependencyNotice {
                name: dep.name.clone(),
                kind: dep.kind(),
                source: dep.source(),
                license: license.unwrap_or("review required").to_string(),
                note: curated_note(&dep.name).map(str::to_string),
                needs_review,
                review_reason: review_reason(&dep, license),
            }
        })
        .collect()
}

/// Renders the complete `THIRD-PARTY-NOTICES` file contents.
pub fn third_party_notices_text() -> String {
    let notices = dependency_notices();

    // Partition the derived dependencies into report sections.
    let mage: Vec<&DependencyNotice> = notices.iter().filter(|n| n.name == "mage-core").collect();
    let first_party: Vec<&DependencyNotice> = notices
        .iter()
        .filter(|n| n.kind == DepKind::LocalPath && n.name != "mage-core")
        .collect();
    let third_party: Vec<&DependencyNotice> = notices
        .iter()
        .filter(|n| n.kind != DepKind::LocalPath && n.name != "mage-core")
        .collect();
    let review: Vec<&DependencyNotice> = notices
        .iter()
        .filter(|n| n.needs_review && n.name != "mage-core")
        .collect();

    let mut out = String::new();
    out.push_str("Arcana export — third-party notices\n");
    out.push_str("===================================\n\n");
    out.push_str(
        "This export bundle ships components produced by the Arcana workspace and\n\
         its dependencies. This file preserves the upstream notices, records license\n\
         elections, attributes every workspace dependency with its license, and flags\n\
         dependencies whose terms still need review.\n\n",
    );

    // Project license.
    out.push_str("Project license\n");
    out.push_str("---------------\n");
    out.push_str(
        "Arcana (this workspace, including the arcana-* crates) is licensed under the\n\
         Apache License, Version 2.0. The full text is included under \"License texts\"\n\
         below.\n\n",
    );

    // MAGE preserved notice.
    out.push_str("MAGE (mage-core) — preserved MIT notice\n");
    out.push_str("---------------------------------------\n");
    out.push_str(
        "The MAGE engine (`mage-core`), embedded as a path dependency, is licensed\n\
         under the MIT License. Its notice is preserved here verbatim so the MIT terms\n\
         are not lost when this Apache-2.0 project ships:\n\n",
    );
    for line in MAGE_NOTICE.lines() {
        out.push_str("    ");
        out.push_str(line);
        out.push('\n');
    }
    out.push('\n');
    if mage.is_empty() {
        out.push_str(
            "(mage-core was not present in [workspace.dependencies] at generation time.)\n\n",
        );
    }

    // Bevy election.
    out.push_str("Bevy license election\n");
    out.push_str("---------------------\n");
    out.push_str(
        "Bevy is offered under \"MIT OR Apache-2.0\". For this project the Apache-2.0\n\
         terms are selected: Bevy: MIT OR Apache-2.0, Apache-2.0 selected. The full\n\
         Apache-2.0 text is included under \"License texts\" below.\n\n",
    );

    // Third-party attribution.
    out.push_str("Third-party dependencies\n");
    out.push_str("------------------------\n");
    if third_party.is_empty() {
        out.push_str("No third-party dependencies were derived from [workspace.dependencies].\n");
    }
    for notice in &third_party {
        out.push_str("  - ");
        out.push_str(&notice.name);
        out.push_str(" (");
        out.push_str(&notice.source);
        out.push_str(")\n");
        out.push_str("      License: ");
        out.push_str(&notice.license);
        out.push('\n');
        if let Some(note) = &notice.note {
            out.push_str("      Note: ");
            out.push_str(note);
            out.push('\n');
        }
    }
    out.push('\n');

    // First-party workspace crates.
    out.push_str("Workspace crates (first-party)\n");
    out.push_str("------------------------------\n");
    out.push_str(
        "These crates belong to this workspace and carry the project's Apache-2.0\n\
         license:\n",
    );
    if first_party.is_empty() {
        out.push_str("  (none)\n");
    }
    for notice in &first_party {
        out.push_str("  - ");
        out.push_str(&notice.name);
        out.push_str(" (");
        out.push_str(&notice.source);
        out.push_str(") — License: ");
        out.push_str(&notice.license);
        out.push('\n');
    }
    out.push('\n');

    // Review section.
    out.push_str("Review: dependencies with unknown or conflicting terms\n");
    out.push_str("------------------------------------------------------\n");
    if review.is_empty() {
        out.push_str(
            "No workspace dependency has unknown or conflicting terms; all are\n\
             permissive (MIT, Apache-2.0, or ISC) and compatible with this project's\n\
             Apache-2.0 selection.\n",
        );
    }
    for notice in &review {
        out.push_str("  - ");
        out.push_str(&notice.name);
        out.push_str(" (");
        out.push_str(&notice.source);
        out.push_str("): ");
        if let Some(reason) = &notice.review_reason {
            out.push_str(reason);
        } else {
            out.push_str("review required");
        }
        out.push('\n');
    }
    out.push('\n');

    // License texts.
    out.push_str("License texts\n");
    out.push_str("-------------\n\n");
    out.push_str("### MIT License\n\n");
    out.push_str(MIT_LICENSE_TEXT.trim_end());
    out.push_str("\n\n");
    out.push_str("### Apache License, Version 2.0\n\n");
    out.push_str(APACHE_LICENSE_TEXT.trim_end());
    out.push('\n');

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_dependencies_from_workspace_manifest() {
        let deps = workspace_dependencies();
        // The workspace manifest is present in this repository, so the derived
        // list must not be empty and must include the known dependencies.
        assert!(
            !deps.is_empty(),
            "workspace_dependencies() should read [workspace.dependencies]"
        );
        let names: Vec<&str> = deps.iter().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"bevy"), "bevy should be derived");
        assert!(names.contains(&"serde"), "serde should be derived");
        assert!(names.contains(&"wasmtime"), "wasmtime should be derived");
    }

    #[test]
    fn bevy_records_the_apache_selection() {
        let notices = dependency_notices();
        let bevy = notices
            .iter()
            .find(|n| n.name == "bevy")
            .expect("bevy notice");
        assert_eq!(bevy.license, "MIT OR Apache-2.0");
        assert_eq!(
            bevy.note.as_deref(),
            Some("MIT OR Apache-2.0, Apache-2.0 selected.")
        );
    }

    #[test]
    fn first_party_crates_carry_the_project_license() {
        let notices = dependency_notices();
        // Every first-party workspace crate (except MAGE, which keeps its own
        // preserved MIT section) carries the project's Apache-2.0 license, not
        // "review required".
        let first_party: Vec<&DependencyNotice> = notices
            .iter()
            .filter(|n| n.kind == DepKind::LocalPath && n.name != "mage-core")
            .collect();
        assert!(
            !first_party.is_empty(),
            "workspace should declare first-party path dependencies"
        );
        for notice in first_party {
            assert_eq!(
                notice.license, "Apache-2.0",
                "{} should carry the project license",
                notice.name
            );
            assert!(!notice.needs_review, "{} needs no review", notice.name);
        }
    }

    #[test]
    fn notices_text_contains_mage_and_bevy_and_license_texts() {
        let text = third_party_notices_text();
        // MAGE MIT notice preserved.
        assert!(text.contains("MAGE"));
        assert!(text.contains("mage-core"));
        assert!(text.contains("MIT License"));
        assert!(text.contains("LiveLaughLizard"));
        // Bevy election recorded.
        assert!(text.contains("MIT OR Apache-2.0"));
        assert!(text.contains("Apache-2.0 selected"));
        // Full license texts embedded.
        assert!(text.contains("The MIT License (MIT)"));
        assert!(text.contains("Apache License"));
        // Review section present.
        assert!(text.contains("Review: dependencies with unknown or conflicting terms"));
    }
}
