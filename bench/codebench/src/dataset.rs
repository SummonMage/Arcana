use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

pub const REPO: &str = "YipengGao/3DCodeBench";
pub const REVISION: &str = "b9ebb354234efcec00573e31917a07fe11603742";
const URL: &str = "https://huggingface.co/datasets/YipengGao/3DCodeBench";
const MAX_IDS: usize = 16;
const MAX_TEXT: usize = 128 * 1024;
const MAX_IMAGE: usize = 8 * 1024 * 1024;

enum Source {
    Hf(ureq::Agent),
    Local(PathBuf),
}

impl Source {
    fn open(source: &str) -> Result<Self> {
        if source == "hf" {
            let config = ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(5)
                .timeout_global(Some(Duration::from_secs(45)))
                .accept_encoding("")
                .build();
            Ok(Self::Hf(config.into()))
        } else {
            let root = fs::canonicalize(source).with_context(|| format!("source {source}"))?;
            ensure!(root.is_dir(), "source is not a directory: {source}");
            Ok(Self::Local(root))
        }
    }

    fn read(&self, relative: &str, limit: usize) -> Result<Vec<u8>> {
        match self {
            Self::Hf(agent) => {
                let url = format!("{URL}/resolve/{REVISION}/{relative}");
                let mut response = agent
                    .get(&url)
                    .call()
                    .with_context(|| format!("GET {url}"))?;
                ensure!(response.status() == 200, "unexpected status for {url}");
                if let Some(length) = response.headers().get("content-length") {
                    ensure!(
                        length.to_str()?.parse::<u64>()? <= limit as u64,
                        "{url} exceeds the {limit}-byte limit"
                    );
                }
                read_bounded(response.body_mut().as_reader(), limit)
                    .with_context(|| format!("GET {url}"))
            }
            Self::Local(root) => {
                let path = fs::canonicalize(root.join(relative))
                    .with_context(|| format!("open local dataset member {relative}"))?;
                ensure!(path.starts_with(root), "{relative} escapes the source root");
                read_file(&path, limit)
            }
        }
    }

    fn provenance(&self) -> Provenance {
        Provenance {
            upstream: REPO,
            revision: match self {
                Self::Hf(_) => Some(REVISION),
                Self::Local(_) => None,
            },
            source: match self {
                Self::Hf(_) => "hugging_face",
                Self::Local(_) => "local_unverified",
            },
            license: "MIT",
            upstream_notice: match self {
                Self::Hf(_) => format!("{URL}/blob/{REVISION}/README.md#license"),
                Self::Local(_) => format!("{URL}#license"),
            },
        }
    }
}

fn read_bounded(reader: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "input exceeds the {limit}-byte limit");
    Ok(bytes)
}

pub fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let work = || -> Result<Vec<u8>> {
        let metadata = fs::metadata(path)?;
        ensure!(metadata.is_file(), "not a regular file");
        ensure!(
            metadata.len() <= limit as u64,
            "input exceeds the {limit}-byte limit"
        );
        read_bounded(File::open(path)?, limit)
    };
    work().with_context(|| format!("read {}", path.display()))
}

pub fn validate_ids(ids: &[String], benchmark: bool) -> Result<()> {
    ensure!(
        !ids.is_empty() && ids.len() <= MAX_IDS,
        "provide one to {MAX_IDS} explicit IDs"
    );
    let mut seen = HashSet::new();
    for id in ids {
        let (prefix, suffix) = id.rsplit_once('_').context("ID must contain a suffix")?;
        ensure!(
            id.len() <= 100
                && !prefix.is_empty()
                && prefix.as_bytes()[0].is_ascii_alphanumeric()
                && prefix
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                && if benchmark {
                    suffix == "seed0"
                } else {
                    suffix.len() == 3 && suffix.bytes().all(|c| c.is_ascii_digit())
                },
            "invalid {} ID: {id:?}",
            if benchmark { "benchmark" } else { "instance" }
        );
        ensure!(seen.insert(id), "duplicate ID: {id}");
    }
    Ok(())
}

#[derive(Serialize)]
struct Provenance {
    upstream: &'static str,
    revision: Option<&'static str>,
    source: &'static str,
    license: &'static str,
    upstream_notice: String,
}

#[derive(Serialize)]
struct Member {
    path: String,
    upstream_path: String,
    bytes: usize,
    sha256: String,
}

#[derive(Serialize)]
struct Entry<'a> {
    id: &'a str,
    files: Vec<Member>,
}

#[derive(Serialize)]
struct Imported<'a> {
    schema: &'static str,
    provenance: Provenance,
    entry: Entry<'a>,
}

#[derive(Serialize)]
struct Tasks<'a> {
    schema: &'static str,
    provenance: Provenance,
    tasks: Vec<Entry<'a>>,
    track: &'a str,
}

pub const TASK_SCHEMA: &str = "arcana-codebench-tasks-v1";

#[derive(Deserialize)]
pub struct TaskList {
    pub schema: String,
    pub tasks: Vec<TaskId>,
}

#[derive(Deserialize)]
pub struct TaskId {
    pub id: String,
}

pub fn json(writer: impl std::io::Write, data: &impl Serialize) -> Result<()> {
    let mut writer = writer;
    serde_json::to_writer_pretty(&mut writer, data)?;
    writeln!(writer)?;
    Ok(())
}

fn copy(source: &Source, from: &str, folder: &Path, name: &str) -> Result<Member> {
    let bytes = match name.rsplit_once('.').map(|(_, ext)| ext) {
        Some("txt") => {
            let bytes = source.read(from, MAX_TEXT)?;
            ensure!(
                !std::str::from_utf8(&bytes)?.trim().is_empty(),
                "empty text in {from}"
            );
            bytes
        }
        Some("webp") => {
            let bytes = source.read(from, MAX_IMAGE)?;
            ensure!(
                bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
                "not a WebP: {from}"
            );
            bytes
        }
        Some("png") => {
            let bytes = source.read(from, MAX_IMAGE)?;
            ensure!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG: {from}");
            bytes
        }
        Some("glb") => {
            let bytes = source.read(from, 32 * 1024 * 1024)?;
            ensure!(
                bytes.starts_with(b"glTF") && bytes.len() >= 12,
                "not a GLB: {from}"
            );
            bytes
        }
        _ => bail!("unsupported dataset member: {name}"),
    };
    fs::write(folder.join(name), &bytes)?;
    Ok(Member {
        path: name.to_owned(),
        upstream_path: from.to_owned(),
        bytes: bytes.len(),
        sha256: format!("{:x}", Sha256::digest(&bytes)),
    })
}

fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => bail!("output already exists: {}", path.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("inspect {}", path.display())),
    }
}

pub fn import(source: &str, output: &Path, ids: &[String]) -> Result<()> {
    validate_ids(ids, false)?;
    let source = Source::open(source)?;
    fs::create_dir_all(output)?;
    for id in ids {
        require_absent(&output.join(id))?;
    }
    for id in ids {
        let destination = output.join(id);
        let staging = tempfile::tempdir_in(output)?;
        let upstream = format!("3DCodeData/{id}");
        let files = vec![
            copy(
                &source,
                &format!("{upstream}/captions/caption_object.txt"),
                staging.path(),
                "caption.txt",
            )?,
            copy(
                &source,
                &format!("{upstream}/renders/Image_005.webp"),
                staging.path(),
                "preview.webp",
            )?,
        ];
        json(
            File::create(staging.path().join("provenance.json"))?,
            &Imported {
                schema: "arcana-3dcodedata-import-v1",
                provenance: source.provenance(),
                entry: Entry { id, files },
            },
        )?;
        fs::write(staging.path().join("NOTICE.txt"), NOTICE)?;
        require_absent(&destination)?;
        fs::rename(staging.path(), destination)?;
    }
    Ok(())
}

pub fn tasks(source: &str, output: &Path, track: &str, ids: &[String]) -> Result<()> {
    validate_ids(ids, true)?;
    ensure!(
        matches!(track, "text" | "image" | "all"),
        "unknown track: {track}"
    );
    let source = Source::open(source)?;
    let staging = stage_output(output)?;
    let mut tasks = Vec::new();
    for id in ids {
        let folder = staging.path().join(id);
        fs::create_dir(&folder)?;
        let mut files = Vec::new();
        if matches!(track, "text" | "all") {
            for name in ["prompt_description.txt", "prompt_instruction.txt"] {
                files.push(copy(
                    &source,
                    &format!("3DCodeBench/{id}/{name}"),
                    &folder,
                    name,
                )?);
            }
        }
        if matches!(track, "image" | "all") {
            for angle in ["005", "015", "025", "035"] {
                let name = format!("Image_{angle}.png");
                let upstream = format!("3DCodeBench_ModelLogs/inputs/{id}/images/{name}");
                files.push(copy(&source, &upstream, &folder, &name)?);
            }
        }
        tasks.push(Entry { id, files });
    }
    json(
        File::create(staging.path().join("tasks.json"))?,
        &Tasks {
            schema: TASK_SCHEMA,
            provenance: source.provenance(),
            tasks,
            track,
        },
    )?;
    fs::write(staging.path().join("NOTICE.txt"), NOTICE)?;
    require_absent(output)?;
    fs::rename(staging.path(), output)?;
    Ok(())
}

#[derive(Serialize)]
struct References<'a> {
    schema: &'static str,
    provenance: Provenance,
    mapping: &'static str,
    entries: Vec<Entry<'a>>,
}

pub fn references(source: &str, output: &Path, ids: &[String]) -> Result<()> {
    validate_ids(ids, true)?;
    let source = Source::open(source)?;
    let staging = stage_output(output)?;
    let mut entries = Vec::new();
    for id in ids {
        let instance = format!(
            "{}_000",
            id.strip_suffix("_seed0").context("invalid benchmark ID")?
        );
        let member = copy(
            &source,
            &format!("3DCodeData/{instance}/{instance}_geo.glb"),
            staging.path(),
            &format!("{id}.glb"),
        )?;
        entries.push(Entry {
            id,
            files: vec![member],
        });
    }
    json(
        File::create(staging.path().join("references.json"))?,
        &References {
            schema: "arcana-codebench-references-v1",
            provenance: source.provenance(),
            mapping: "Corpus proxy: Category_seed0 -> 3DCodeData/Category_000/Category_000_geo.glb, not an official benchmark reference export",
            entries,
        },
    )?;
    fs::write(staging.path().join("NOTICE.txt"), NOTICE)?;
    require_absent(output)?;
    fs::rename(staging.path(), output)?;
    Ok(())
}

fn stage_output(output: &Path) -> Result<tempfile::TempDir> {
    require_absent(output)?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    Ok(tempfile::tempdir_in(parent)?)
}

const NOTICE: &str = include_str!("../DATASET-NOTICE.txt");
