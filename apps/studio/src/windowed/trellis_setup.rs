//! Consent and local checkpoint installation for TRELLIS.2 geometry and matting.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, Context, Result};
use bevy::{
    ecs::schedule::common_conditions::resource_exists,
    prelude::{
        default, AlignItems, App, BackgroundColor, BorderRadius, Changed, ChildSpawnerCommands,
        Commands, Component, Display, Entity, FlexDirection, FlexWrap, GlobalZIndex,
        IntoScheduleConfigs, Name, Node, Plugin, PositionType, Query, Res, ResMut, Resource,
        Startup, Text, UiRect, Update, Val,
    },
    ui::{DeprecatedInteraction as Interaction, FocusPolicy, RelativeCursorPosition},
};
use sha2::{Digest, Sha256};
use trellis2::gguf::{Gguf, Kind};

use super::{
    chat::{ButtonStyle, Style},
    viewport::PointerOverlay,
};

const BASE_URL: &str = "https://huggingface.co/ilintar/trellis2-gguf/resolve/b351a711f70feb136c98297c501a69b28586e594/q4";
const BACKGROUND_URL: &str =
    "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx";
const MODEL_DIR: &str = "arcana/models/trellis2-gguf-q4";
const ENV: &str = "ARCANA_TRELLIS_MODELS";
pub(super) const FILES: [&str; 6] = [
    "dinov3.gguf",
    "ss_flow.gguf",
    "ss_dec.gguf",
    "shape_flow_512.gguf",
    "shape_dec.gguf",
    "shape_flow_1024.gguf",
];
const BASE_FILES: usize = 5;

#[derive(Clone, Copy)]
struct Artifact {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

// Published LFS sizes and SHA-256 OIDs at BASE_URL's revision.
const ARTIFACTS: [Artifact; FILES.len()] = [
    Artifact {
        name: FILES[0],
        bytes: 172_662_976,
        sha256: "6473cf96fd275bf84f5cc0556975a2abaa10b641e4a07101dcad561df1917ef2",
    },
    Artifact {
        name: FILES[1],
        bytes: 730_496_672,
        sha256: "a43c6393ee4a763a03e382de750d4f62752bacf969940442fd856230e62b88c2",
    },
    Artifact {
        name: FILES[2],
        bytes: 147_379_392,
        sha256: "2790b5eecb261cc877d9bf175ce2bd6dd48cd65be8c042c5f5bc023dfca01cf7",
    },
    Artifact {
        name: FILES[3],
        bytes: 730_520_576,
        sha256: "de7b87a92280035258c94314258e3b8314de39e5f001eac1ada0b4087785fb63",
    },
    Artifact {
        name: FILES[4],
        bytes: 845_423_552,
        sha256: "79a52ddfed3454f724683940c11cfbfcf76c427ab3b7fdeb4c3cfc6d26647de4",
    },
    Artifact {
        name: FILES[5],
        bytes: 730_520_576,
        sha256: "54e49e3408b9f77bdc85c3f5a400a58a1d9fc091e111986eda7caeaea621b305",
    },
];
const BACKGROUND: Artifact = Artifact {
    name: "u2netp.onnx",
    bytes: 4_574_861,
    sha256: "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8",
};

fn artifacts(high: bool) -> &'static [Artifact] {
    &ARTIFACTS[..if high { FILES.len() } else { BASE_FILES }]
}

#[derive(Clone)]
pub(super) struct Paths {
    external: Option<PathBuf>,
    managed: PathBuf,
}

impl Paths {
    pub(super) fn current() -> Self {
        Self::new(
            std::env::var_os(ENV),
            dirs::cache_dir().unwrap_or_else(std::env::temp_dir),
        )
    }

    fn new(external: Option<OsString>, cache: PathBuf) -> Self {
        Self {
            external: external.filter(|path| !path.is_empty()).map(PathBuf::from),
            managed: cache.join(MODEL_DIR),
        }
    }

    fn external(&self, high: bool) -> Option<&Path> {
        self.external.as_deref().filter(|dir| {
            artifacts(high)
                .iter()
                .zip([
                    ("patch_embed.proj.weight", 16),
                    ("input_layer.weight", 8),
                    ("input_layer.weight", 3),
                    ("input_layer.weight", 32),
                    ("from_latent.weight", 32),
                    ("input_layer.weight", 32),
                ])
                .all(|(artifact, (tensor, width))| {
                    let path = dir.join(artifact.name);
                    path.is_file()
                        && Gguf::open(path).is_ok_and(|model| {
                            model.tensors().get(tensor).is_some_and(|info| {
                                info.dims.first() == Some(&width)
                                    && model
                                        .tensors()
                                        .values()
                                        .all(|tensor| !matches!(tensor.kind, Kind::Other(_)))
                            })
                        })
                })
        })
    }

    /// An explicit, compatible local directory wins. The Studio installer never writes
    /// to it. The managed set, by contrast, must match the pinned artifact bytes.
    /// 512 generation does not require the additional high-resolution checkpoint.
    pub(super) fn ready(
        &self,
        high: bool,
        mut progress: impl FnMut(&str) -> Result<()>,
    ) -> Result<Option<&Path>> {
        if let Some(external) = self.external(high) {
            return Ok(Some(external));
        }
        for &artifact in artifacts(high) {
            if !correct_size(&self.managed.join(artifact.name), artifact)? {
                return Ok(None);
            }
        }
        for &artifact in artifacts(high) {
            if !verified(&self.managed, artifact, &mut progress)? {
                return Ok(None);
            }
        }
        Ok(Some(&self.managed))
    }

    /// Matting is independent of geometry readiness and is only needed for
    /// inputs without a usable alpha mask.
    pub(super) fn background(
        &self,
        mut progress: impl FnMut(&str) -> Result<()>,
    ) -> Result<Option<PathBuf>> {
        if let Some(path) = self
            .external
            .as_deref()
            .map(|dir| dir.join(BACKGROUND.name))
        {
            if fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() != 0) {
                return Ok(Some(path));
            }
        }
        Ok(verified(&self.managed, BACKGROUND, &mut progress)?
            .then(|| self.managed.join(BACKGROUND.name)))
    }

    fn startup_check(
        &self,
        mut progress: impl FnMut(&str) -> Result<()>,
    ) -> Result<Option<InstallOffer>> {
        let mut offer = if self.external(true).is_some() {
            InstallOffer {
                missing: Vec::new(),
                base_ready: true,
                background_missing: false,
            }
        } else {
            let mut offer = InstallOffer::check(&self.managed, &ARTIFACTS, &mut progress)?;
            offer.base_ready |= self.external(false).is_some();
            offer
        };
        offer.background_missing = self.background(progress)?.is_none();
        Ok((!offer.missing.is_empty() || offer.background_missing).then_some(offer))
    }
}

struct InstallOffer {
    missing: Vec<Artifact>,
    base_ready: bool,
    background_missing: bool,
}

impl InstallOffer {
    fn unchecked() -> Self {
        Self {
            missing: ARTIFACTS.to_vec(),
            base_ready: false,
            background_missing: true,
        }
    }

    fn check(
        dir: &Path,
        artifacts: &[Artifact],
        mut progress: impl FnMut(&str) -> Result<()>,
    ) -> Result<Self> {
        let mut missing = Vec::new();
        let mut base_ready = true;
        for (index, &artifact) in artifacts.iter().enumerate() {
            if !verified(dir, artifact, &mut progress)? {
                missing.push(artifact);
                base_ready &= index >= BASE_FILES;
            }
        }
        Ok(Self {
            missing,
            base_ready,
            background_missing: false,
        })
    }

    fn downloads(&self, geometry: bool, include_background: bool) -> Vec<Artifact> {
        let mut downloads = if geometry {
            self.missing.clone()
        } else {
            Vec::new()
        };
        if self.background_missing && include_background {
            downloads.push(BACKGROUND);
        }
        downloads
    }

    fn description(&self) -> String {
        let bytes: u64 = self.missing.iter().map(|artifact| artifact.bytes).sum();
        let background = "Automatic background removal is optional (up to 4.58 MB from the rembg release on GitHub). It is not needed for images with a usable alpha mask.";
        if self.missing.is_empty() {
            return background.into();
        }
        // Round up so the prompt always shows an upper bound.
        let gib = (bytes * 100).div_ceil(1024 * 1024 * 1024) as f64 / 100.0;
        let purpose = if self.base_ready {
            "512 generation is already available. Enable higher resolutions?"
        } else {
            "Enable local TRELLIS.2 generation at all resolutions?"
        };
        let geometry = format!(
            "{purpose} Download up to {gib:.2} GiB of verified Q4 checkpoints from Hugging Face (ilintar/trellis2-gguf). Generation stays on this computer."
        );
        if self.background_missing {
            format!("{geometry}\n{background}")
        } else {
            geometry
        }
    }
}

fn correct_size(path: &Path, artifact: Artifact) -> Result<bool> {
    Ok(checkpoint_metadata(path, artifact)?.is_some())
}

fn checkpoint_metadata(path: &Path, artifact: Artifact) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            Ok((metadata.is_file() && metadata.len() == artifact.bytes).then_some(metadata))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Inspect {}", path.display())),
    }
}

// Remember successful verification only for this exact file and pinned digest.
// ctime also catches in-place writes that restore the original mtime.
#[cfg(unix)]
fn verification_stamp(artifact: Artifact, metadata: &fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    Some(format!(
        "v1 {} {} {} {} {} {} {} {}\n",
        artifact.sha256,
        metadata.len(),
        metadata.dev(),
        metadata.ino(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    ))
}

#[cfg(not(unix))]
fn verification_stamp(_: Artifact, _: &fs::Metadata) -> Option<String> {
    None
}

fn stamp_path(dir: &Path, artifact: Artifact) -> PathBuf {
    dir.join(format!(".{}.verified", artifact.name))
}

fn stamp_matches(path: &Path, expected: &str) -> bool {
    let size = expected.len() as u64;
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == size) {
        return false;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(size + 1).read_to_end(&mut bytes))
        .is_ok()
        && bytes == expected.as_bytes()
}

fn save_stamp(path: &Path, stamp: &str) -> io::Result<()> {
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().expect("stamp in model directory"))?;
    temp.write_all(stamp.as_bytes())?;
    temp.persist(path)?;
    Ok(())
}

fn verified(
    dir: &Path,
    artifact: Artifact,
    progress: &mut impl FnMut(&str) -> Result<()>,
) -> Result<bool> {
    let path = dir.join(artifact.name);
    let Some(metadata) = checkpoint_metadata(&path, artifact)? else {
        return Ok(false);
    };
    let stamp = verification_stamp(artifact, &metadata);
    let stamp_path = stamp_path(dir, artifact);
    if let Some(stamp) = &stamp {
        if stamp_matches(&stamp_path, stamp) {
            return Ok(true);
        }
    }

    let file = File::open(&path).with_context(|| format!("Open {}", path.display()))?;
    if let Some(stamp) = &stamp {
        if verification_stamp(artifact, &file.metadata()?).as_ref() != Some(stamp) {
            bail!("{} changed before verification; try again", artifact.name);
        }
    }
    let valid = copy_verified(file, io::sink(), artifact, "Checking", progress)?;
    if valid {
        if let Some(stamp) = &stamp {
            let current = checkpoint_metadata(&path, artifact)?
                .and_then(|metadata| verification_stamp(artifact, &metadata));
            if current.as_ref() != Some(stamp) {
                bail!("{} changed during verification; try again", artifact.name);
            }
            // Verification still succeeds on read-only cache directories.
            let _ = save_stamp(&stamp_path, stamp);
        }
    }
    Ok(valid)
}

fn copy_verified(
    mut reader: impl Read,
    mut writer: impl Write,
    artifact: Artifact,
    phase: &str,
    progress: &mut impl FnMut(&str) -> Result<()>,
) -> Result<bool> {
    const MIB: f64 = 1024.0 * 1024.0;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut bytes = 0;
    loop {
        progress(&format!(
            "{phase} {} · {:.1} / {:.1} MiB",
            artifact.name,
            bytes as f64 / MIB,
            artifact.bytes as f64 / MIB
        ))?;
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > artifact.bytes {
            return Ok(false);
        }
        hash.update(&buffer[..n]);
        writer.write_all(&buffer[..n])?;
    }
    Ok(bytes == artifact.bytes && format!("{:x}", hash.finalize()) == artifact.sha256)
}

fn install(
    dir: &Path,
    missing: &[Artifact],
    mut progress: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    // This is the only routine that creates the cache directory or makes a network request.
    progress("Preparing the local checkpoint directory…")?;
    fs::create_dir_all(dir).with_context(|| format!("Create {}", dir.display()))?;
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .user_agent("Arcana-Studio")
        .build()
        .new_agent();
    for &artifact in missing {
        if verified(dir, artifact, &mut progress)? {
            continue;
        }
        progress(&format!("Connecting to download {}…", artifact.name))?;
        let url = if artifact.name == BACKGROUND.name {
            BACKGROUND_URL.to_owned()
        } else {
            format!("{BASE_URL}/{}?download=true", artifact.name)
        };
        let get = |url: &str| agent.get(url).header("accept-encoding", "identity").call();
        let mut response = match get(&url) {
            // An expired cached CDN signature can return Forbidden. Vary only the query.
            Err(ureq::Error::StatusCode(403)) if artifact.name != BACKGROUND.name => {
                progress(&format!("Retrying {}…", artifact.name))?;
                let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
                get(&format!("{url}&arcana={nonce}"))
            }
            result => result,
        }
        .with_context(|| format!("Download {}", artifact.name))?;
        if response.status().as_u16() != 200 {
            bail!(
                "{}: unexpected HTTP status {}",
                artifact.name,
                response.status()
            );
        }
        let mut temp = tempfile::Builder::new()
            .prefix(".arcana-trellis-")
            .tempfile_in(dir)
            .with_context(|| format!("Stage {}", artifact.name))?;
        if !copy_verified(
            response.body_mut().as_reader(),
            temp.as_file_mut(),
            artifact,
            "Downloading",
            &mut progress,
        )
        .with_context(|| format!("Read or write {}", artifact.name))?
        {
            bail!(
                "{} does not match the pinned size and SHA-256",
                artifact.name
            );
        }
        temp.as_file().sync_all()?;
        progress(&format!("Saving {}…", artifact.name))?;
        let file = temp
            .persist(dir.join(artifact.name))
            .with_context(|| format!("Save {}", artifact.name))?;
        if let Some(stamp) = file
            .metadata()
            .ok()
            .and_then(|meta| verification_stamp(artifact, &meta))
        {
            let _ = save_stamp(&stamp_path(dir, artifact), &stamp);
        }
    }
    Ok(())
}

pub(super) struct SetupPlugin;

impl Plugin for SetupPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, check.after(super::build_ui))
            .add_systems(
                Update,
                (actions, poll).chain().run_if(resource_exists::<Setup>),
            );
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Action {
    Download {
        geometry: bool,
        include_background: bool,
    },
    Dismiss,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Checking,
    Offer,
    Downloading,
    Failed,
    Ready,
    Dismissed,
}

impl Phase {
    fn allows(self, action: Action) -> bool {
        match action {
            Action::Download { .. } => matches!(self, Self::Offer | Self::Failed),
            Action::Dismiss => !matches!(self, Self::Checking | Self::Dismissed),
        }
    }
}

struct Worker {
    shared: Arc<Shared>,
    thread: JoinHandle<Result<Option<InstallOffer>>>,
}

#[derive(Default)]
struct Shared {
    cancelled: AtomicBool,
    status: Mutex<Option<String>>,
}

impl Worker {
    fn start(paths: Paths, missing: Option<Vec<Artifact>>) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let state = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("trellis-setup".into())
            .spawn(move || {
                let progress = |text: &str| {
                    if state.cancelled.load(Ordering::Relaxed) {
                        bail!("Checkpoint setup cancelled.");
                    }
                    *state.status.lock().unwrap() = Some(text.to_string());
                    Ok(())
                };
                match missing {
                    Some(missing) => install(&paths.managed, &missing, progress).map(|()| None),
                    None => paths.startup_check(progress),
                }
            })?;
        Ok(Self { shared, thread })
    }
}

#[derive(Resource)]
struct Setup {
    paths: Paths,
    offer: InstallOffer,
    phase: Phase,
    worker: Option<Worker>,
    card: Option<Entity>,
    status: Option<Entity>,
    download_button: Option<Entity>,
    checkpoints_only_button: Option<Entity>,
    background_only_button: Option<Entity>,
    dismiss_label: Option<Entity>,
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.shared.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

fn check(mut commands: Commands, style: Res<Style>) {
    let paths = Paths::current();
    let worker = Worker::start(paths.clone(), None);
    let mut setup = Setup {
        paths,
        offer: InstallOffer::unchecked(),
        phase: Phase::Checking,
        worker: None,
        card: None,
        status: None,
        download_button: None,
        checkpoints_only_button: None,
        background_only_button: None,
        dismiss_label: None,
    };
    match worker {
        Ok(worker) => setup.worker = Some(worker),
        Err(error) => {
            setup.phase = Phase::Failed;
            offer(
                &mut commands,
                &style,
                &mut setup,
                &format!("Could not check local models: {error}"),
            );
        }
    }
    commands.insert_resource(setup);
}

fn actions(
    mut commands: Commands,
    mut setup: ResMut<Setup>,
    style: Res<Style>,
    mut buttons: Query<
        (&Interaction, &Action, &ButtonStyle, &mut BackgroundColor),
        Changed<Interaction>,
    >,
    mut nodes: Query<&mut Node>,
    mut texts: Query<&mut Text>,
) {
    for (interaction, action, kind, mut background) in &mut buttons {
        background.0 = style.button_color(*kind, *interaction);
        if *interaction != Interaction::Pressed || !setup.phase.allows(*action) {
            continue;
        }
        match action {
            Action::Dismiss => {
                if let Some(card) = setup.card {
                    commands.entity(card).despawn();
                }
                setup.phase = Phase::Dismissed;
                break;
            }
            Action::Download {
                geometry,
                include_background,
            } => {
                let downloads = setup.offer.downloads(*geometry, *include_background);
                match Worker::start(setup.paths.clone(), Some(downloads)) {
                    Ok(worker) => {
                        setup.phase = Phase::Downloading;
                        setup.worker = Some(worker);
                        text(&mut texts, setup.status, "Preparing the local download…");
                        text(&mut texts, setup.dismiss_label, "Cancel");
                        display(&mut nodes, setup.download_button, Display::None);
                        display(&mut nodes, setup.checkpoints_only_button, Display::None);
                        display(&mut nodes, setup.background_only_button, Display::None);
                    }
                    Err(error) => text(
                        &mut texts,
                        setup.status,
                        &format!("Could not start the download: {error}"),
                    ),
                }
            }
        }
    }
}

fn poll(
    mut commands: Commands,
    style: Res<Style>,
    mut setup: ResMut<Setup>,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
) {
    if setup.phase == Phase::Dismissed {
        commands.remove_resource::<Setup>();
        return;
    }
    let Some(worker) = &setup.worker else { return };
    if let Some(status) = worker
        .shared
        .status
        .try_lock()
        .ok()
        .and_then(|mut status| status.take())
    {
        text(&mut texts, setup.status, &status);
    }
    if !worker.thread.is_finished() {
        return;
    }
    let worker = setup.worker.take().unwrap();
    let result = worker
        .thread
        .join()
        .unwrap_or_else(|_| Err(anyhow::anyhow!("Checkpoint worker stopped.")));
    match (setup.phase, result) {
        (Phase::Checking, Ok(None)) => commands.remove_resource::<Setup>(),
        (Phase::Checking, result) => {
            let message = match result {
                Err(error) => format!("Could not check local models: {error:#}"),
                Ok(Some(checked)) => {
                    setup.offer = checked;
                    if setup.paths.external.is_some() {
                        format!(
                            "{ENV} will not be changed. Downloads go into the managed directory."
                        )
                    } else {
                        "Files that passed verification will be reused.".into()
                    }
                }
                Ok(None) => unreachable!(),
            };
            setup.phase = Phase::Offer;
            offer(&mut commands, &style, &mut setup, &message);
        }
        (_, Ok(_)) => {
            setup.phase = Phase::Ready;
            text(
                &mut texts,
                setup.status,
                "Selected checkpoints were verified and installed.",
            );
            text(&mut texts, setup.dismiss_label, "Close");
        }
        (_, Err(error)) => {
            setup.phase = Phase::Failed;
            text(
                &mut texts,
                setup.status,
                &format!("Download failed: {error:#}"),
            );
            text(&mut texts, setup.dismiss_label, "Skip");
            display(&mut nodes, setup.download_button, Display::Flex);
            display(&mut nodes, setup.checkpoints_only_button, Display::Flex);
            display(&mut nodes, setup.background_only_button, Display::Flex);
        }
    }
}

fn text(texts: &mut Query<&mut Text>, entity: Option<Entity>, value: &str) {
    if let Some(mut text) = entity.and_then(|id| texts.get_mut(id).ok()) {
        text.0 = value.into();
    }
}

fn display(nodes: &mut Query<&mut Node>, entity: Option<Entity>, value: Display) {
    if let Some(mut node) = entity.and_then(|id| nodes.get_mut(id).ok()) {
        node.display = value;
    }
}

fn offer(commands: &mut Commands, style: &Style, setup: &mut Setup, message: &str) {
    let description = setup.offer.description();
    setup.card = Some(
        commands
            .spawn((
                Name::new("TRELLIS.2 checkpoint setup"),
                PointerOverlay,
                RelativeCursorPosition::default(),
                FocusPolicy::Block,
                GlobalZIndex(91),
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(super::TITLE_HEIGHT + 12.0),
                    left: Val::Px(12.0),
                    width: Val::Px(470.0),
                    max_width: Val::Percent(95.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    row_gap: Val::Px(8.0),
                    flex_direction: FlexDirection::Column,
                    border_radius: BorderRadius::all(Val::Px(8.0)),
                    ..default()
                },
                BackgroundColor(style.surface()),
            ))
            .with_children(|parent| {
                parent.spawn(style.text("Set up local TRELLIS.2", 19.0, style.palette.text));
                parent.spawn(style.text(description, 14.0, style.palette.text));
                parent.spawn(style.text(
                    format!("Save to: {}", setup.paths.managed.display()),
                    13.0,
                    style.palette.muted,
                ));
                setup.status = Some(
                    parent
                        .spawn(style.text(message, 14.0, style.palette.text))
                        .id(),
                );
                parent
                    .spawn(Node {
                        column_gap: Val::Px(8.0),
                        row_gap: Val::Px(8.0),
                        flex_wrap: FlexWrap::Wrap,
                        ..default()
                    })
                    .with_children(|row| {
                        setup.download_button = Some(
                            button(
                                row,
                                style,
                                match (
                                    setup.offer.missing.is_empty(),
                                    setup.offer.background_missing,
                                ) {
                                    (true, _) => "Download background removal",
                                    (false, true) => "Download both",
                                    (false, false) => "Download",
                                },
                                Action::Download {
                                    geometry: true,
                                    include_background: true,
                                },
                                ButtonStyle::Accent,
                            )
                            .0,
                        );
                        if !setup.offer.missing.is_empty() && setup.offer.background_missing {
                            setup.checkpoints_only_button = Some(
                                button(
                                    row,
                                    style,
                                    "Geometry only",
                                    Action::Download {
                                        geometry: true,
                                        include_background: false,
                                    },
                                    ButtonStyle::Secondary,
                                )
                                .0,
                            );
                            if setup.offer.base_ready {
                                setup.background_only_button = Some(
                                    button(
                                        row,
                                        style,
                                        "Background only",
                                        Action::Download {
                                            geometry: false,
                                            include_background: true,
                                        },
                                        ButtonStyle::Secondary,
                                    )
                                    .0,
                                );
                            }
                        }
                        setup.dismiss_label = Some(
                            button(row, style, "Skip", Action::Dismiss, ButtonStyle::Secondary).1,
                        );
                    });
            })
            .id(),
    );
}

fn button(
    row: &mut ChildSpawnerCommands,
    style: &Style,
    label: &str,
    action: Action,
    kind: ButtonStyle,
) -> (Entity, Entity) {
    let mut label_id = None;
    let id = row
        .spawn((
            action,
            kind,
            Interaction::None,
            FocusPolicy::Block,
            Node {
                padding: UiRect::axes(Val::Px(9.0), Val::Px(5.0)),
                min_height: Val::Px(28.0),
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(style.button_color(kind, Interaction::None)),
        ))
        .with_children(|parent| {
            let color = if matches!(kind, ButtonStyle::Accent) {
                style.palette.on_chip
            } else {
                style.palette.text
            };
            label_id = Some(parent.spawn(style.text(label, 14.0, color)).id());
        })
        .id();
    (id, label_id.unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A minimal F32 GGUF with the tensor inspected by external compatibility.
    fn gguf(path: &Path, name: &str, width: u64) -> Result<()> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(1u64.to_le_bytes()); // tensor count
        bytes.extend(0u64.to_le_bytes()); // metadata count
        bytes.extend((name.len() as u64).to_le_bytes());
        bytes.extend(name.as_bytes());
        bytes.extend(1u32.to_le_bytes()); // rank
        bytes.extend(width.to_le_bytes());
        bytes.extend(0u32.to_le_bytes()); // type
        bytes.extend(0u64.to_le_bytes()); // offset
        bytes.resize(bytes.len().next_multiple_of(32) + (4 * width) as usize, 0);
        Ok(fs::write(path, bytes)?)
    }

    #[test]
    fn startup_does_not_hide_external_512_while_high_is_missing() -> Result<()> {
        let external = tempfile::tempdir()?;
        let cache = tempfile::tempdir()?;
        let paths = Paths::new(
            Some(external.path().as_os_str().to_os_string()),
            cache.path().to_owned(),
        );
        for (file, (name, width)) in FILES.iter().zip([
            ("patch_embed.proj.weight", 16),
            ("input_layer.weight", 8),
            ("input_layer.weight", 3),
            ("input_layer.weight", 32),
            ("from_latent.weight", 32),
        ]) {
            gguf(&external.path().join(file), name, width)?;
        }
        assert_eq!(paths.ready(false, |_| Ok(()))?, Some(external.path()));
        assert_eq!(paths.ready(true, |_| Ok(()))?, None);
        let offer = paths.startup_check(|_| Ok(()))?.unwrap();
        assert!(offer.base_ready);
        assert_eq!(offer.missing.len(), FILES.len());
        assert!(!paths.managed.exists());

        let high = external.path().join(FILES[5]);
        gguf(&high, "input_layer.weight", 8)?;
        assert_eq!(paths.ready(true, |_| Ok(()))?, None);
        gguf(&high, "input_layer.weight", 32)?;
        assert_eq!(paths.ready(true, |_| Ok(()))?, Some(external.path()));
        let offer = paths.startup_check(|_| Ok(()))?.unwrap();
        assert!(offer.missing.is_empty());
        assert_eq!(offer.downloads(true, true)[0].name, BACKGROUND.name);
        assert!(offer.downloads(true, false).is_empty());
        assert!(offer.description().contains("up to 4.58 MB"));
        assert_eq!(paths.background(|_| Ok(()))?, None);

        let background = external.path().join(BACKGROUND.name);
        fs::write(&background, [])?;
        assert_eq!(paths.background(|_| Ok(()))?, None);
        fs::write(&background, b"trusted external ONNX")?;
        assert_eq!(paths.background(|_| Ok(()))?, Some(background));
        assert!(paths.startup_check(|_| Ok(()))?.is_none());
        assert!(!paths.managed.exists());
        Ok(())
    }

    #[test]
    fn managed_offer_reuses_verified_base_and_prices_only_missing_high() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let manifest = ARTIFACTS.map(|artifact| Artifact {
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ..artifact
        });
        for artifact in &manifest[..BASE_FILES] {
            fs::write(dir.path().join(artifact.name), b"abc")?;
        }
        let mut seen = InstallOffer::check(dir.path(), &manifest, |_| Ok(()))?;
        assert!(seen.base_ready);
        assert_eq!(seen.missing.len(), 1);
        assert_eq!(seen.missing[0].name, FILES[5]);
        seen.missing[0] = ARTIFACTS[5];
        seen.background_missing = true;
        assert!(seen
            .description()
            .contains("512 generation is already available"));
        assert!(seen.description().contains("up to 0.69 GiB"));
        assert_eq!(seen.downloads(true, true)[1].name, BACKGROUND.name);
        assert_eq!(seen.downloads(true, false).len(), 1);
        assert_eq!(seen.downloads(false, true).len(), 1);
        assert_eq!(seen.downloads(false, true)[0].name, BACKGROUND.name);

        // A same-sized file with the wrong hash must not be reused.
        fs::write(dir.path().join(FILES[0]), b"bad")?;
        let seen = InstallOffer::check(dir.path(), &manifest, |_| Ok(()))?;
        assert!(!seen.base_ready);
        assert_eq!(
            seen.missing
                .iter()
                .map(|artifact| artifact.name)
                .collect::<Vec<_>>(),
            [FILES[0], FILES[5]]
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn managed_verification_reuses_only_unchanged_checkpoints() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let artifact = Artifact {
            name: "test.gguf",
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let path = dir.path().join(artifact.name);
        let receipt = stamp_path(dir.path(), artifact);
        fs::write(&path, b"abc")?;

        let mut checked = false;
        assert!(verified(dir.path(), artifact, &mut |_| {
            checked = true;
            Ok(())
        })?);
        assert!(checked && receipt.is_file());
        assert!(verified(dir.path(), artifact, &mut |_| {
            bail!("unchanged checkpoint should not be read")
        })?);
        let new_digest = Artifact {
            sha256: BACKGROUND.sha256,
            ..artifact
        };
        assert!(!verified(dir.path(), new_digest, &mut |_| Ok(()))?);

        fs::write(&receipt, b"incomplete stamp")?;
        assert!(verified(dir.path(), artifact, &mut |_| Ok(()))?);
        let replacement = dir.path().join("replacement");
        fs::write(&replacement, b"bad")?;
        File::options()
            .write(true)
            .open(&replacement)?
            .set_modified(fs::metadata(&path)?.modified()?)?;
        fs::rename(&replacement, &path)?;
        assert!(!verified(dir.path(), artifact, &mut |_| Ok(()))?);
        Ok(())
    }
}
