//! Workspace state and UI for models that have not been placed in the scene.
#![allow(deprecated)] // Match the scene editor's Interaction-based controls.

use super::{
    generation_ports::{self, Port},
    chat, composer, model_preview, model_refine, modeling_gpu, reference_images, trellis_generate,
};
use super::{Action, Editor, StudioSession};
use bevy::{prelude::*, ui::FocusPolicy};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{mpsc, Mutex},
};
use trellis_generate::Resolution;

pub(super) const RAIL_WIDTH: f32 = 64.0;
const MAX_TABS: usize = 24;
const MAX_TURNS: usize = 24;
const MAX_ARCHIVE: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Component)]
pub(super) enum Command {
    Open(bool),
    Page(Page),
    SelectPort(Port),
    ToggleCheck,
    Prompt,
    RunMedia,
    OpenResult,
    New,
    Select(usize),
    Close(usize),
    ConfirmClose(bool),
    CancelClose,
    Reopen,
    Attach,
    RemoveLast,
    Import,
    Budget,
    SetBudget(u32),
    ModelChoice,
    SetBackend(trellis_generate::Backend),
    AnswerDownload(bool),
    SetResolution(Resolution),
    Generate,
    Cancel,
    Add,
}

#[derive(Default)]
pub(super) struct Tab {
    number: u64,
    pub(super) model: Option<PathBuf>,
    references: Vec<TabReference>,
    history: Vec<(String, String)>,
    draft: composer::Composer,
    job: Option<(u64, model_refine::Job)>,
    status: String,
}

struct TabReference {
    image: reference_images::ReferenceImage,
    saved: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct SavedTab {
    #[serde(default)]
    number: u64,
    model: Option<String>,
    history: Vec<(String, String)>,
    #[serde(default)]
    draft: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reference: Option<String>,
    #[serde(default)]
    references: Vec<String>,
}

impl SavedTab {
    fn capture(tab: &Tab) -> Self {
        Self {
            number: tab.number,
            model: tab
                .model
                .as_ref()
                .and_then(|path| path.file_name()?.to_str().map(str::to_owned)),
            history: tab.history.clone(),
            draft: tab.draft.text().to_owned(),
            reference: None,
            references: tab
                .references
                .iter()
                .filter_map(|r| r.saved.clone())
                .collect(),
        }
    }

    fn restore(self, root: &Path) -> Tab {
        let asset = |name: &str, extension: &str| {
            let path = Path::new(name);
            (path.file_name() == Some(path.as_os_str())
                && path.extension().is_some_and(|ext| ext == extension))
            .then(|| root.join("generated").join(path))
        };
        Tab {
            number: self.number,
            model: self.model.and_then(|name| asset(&name, "glb")),
            references: self
                .reference
                .into_iter()
                .chain(self.references)
                .take(reference_images::MAX_IMAGES)
                .filter_map(|name| {
                    let path = asset(&name, "png")?;
                    let image = reference_images::ReferenceImage::load(&path).ok()?;
                    Some(TabReference {
                        image,
                        saved: Some(name),
                    })
                })
                .collect(),
            history: self
                .history
                .into_iter()
                .rev()
                .take(MAX_TURNS)
                .rev()
                .collect(),
            draft: composer::Composer::from(self.draft.as_str()),
            ..default()
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Archive {
    tabs: Vec<SavedTab>,
    active: usize,
    budget: u32,
    #[serde(default)]
    backend: trellis_generate::Backend,
    #[serde(default)]
    resolution: Resolution,
    #[serde(default)]
    closed: Vec<SavedTab>,
    #[serde(default)]
    next_number: u64,
}

struct Generation {
    tab: usize,
    job: trellis_generate::Job,
}

enum Picked {
    References(Vec<reference_images::ReferenceImage>),
    Model(PathBuf),
}

type PickResult = Result<Option<Picked>, String>;

pub(super) struct Workspace {
    pub(super) open: bool,
    root: Option<PathBuf>,
    tabs: Vec<Tab>,
    closed: Vec<SavedTab>,
    next_number: u64,
    closing: Option<usize>,
    close_error: String,
    active: usize,
    budget_preference: u32,
    budget_limit: modeling_gpu::BudgetLimit,
    backend: trellis_generate::Backend,
    page: Page,
    texture: Port,
    check: bool,
    media: [Media; 3],
    media_job: Option<MediaJob>,
    prompt_focus: bool,
    resolution: Resolution,
    dropdown: bool,
    model_choices: bool,
    focus: bool,
    generation: Option<Generation>,
    picker: Option<(usize, Mutex<mpsc::Receiver<PickResult>>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Model,
    Texture,
    Image,
    Video,
    Audio,
}

impl Page {
    fn media(self) -> Option<usize> {
        match self {
            Self::Image => Some(0),
            Self::Video => Some(1),
            Self::Audio => Some(2),
            _ => None,
        }
    }

    fn ports(self) -> &'static [Port] {
        match self {
            Self::Texture => &[Port::TrellisTexture, Port::DirectTexture, Port::TripoBake],
            Self::Image => &[Port::Ideogram, Port::OpenMoss, Port::ZImage],
            Self::Video => &[Port::Wan, Port::Ltx],
            Self::Audio => &[Port::MossSound, Port::Dasheng],
            Self::Model => &[],
        }
    }
}

struct Media {
    port: Port,
    prompt: super::composer::Composer,
    status: String,
    result: Option<PathBuf>,
}

impl Media {
    fn new(port: Port) -> Self {
        Self { port, prompt: default(), status: String::new(), result: None }
    }

    fn open(&self) -> Result<(), String> {
        let path = self.result.as_ref().filter(|p| p.is_file()).ok_or("No generated file available.")?;
        #[cfg(target_os = "windows")]
        let opener = "explorer";
        #[cfg(target_os = "macos")]
        let opener = "open";
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let opener = "xdg-open";
        let mut child = std::process::Command::new(opener).arg(path).spawn().map_err(|e| e.to_string())?;
        std::thread::spawn(move || { let _ = child.wait(); });
        Ok(())
    }
}

struct MediaJob {
    index: usize,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    result: Option<std::thread::JoinHandle<Result<PathBuf, String>>>,
}

impl Drop for MediaJob {
    fn drop(&mut self) {
        self.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Workspace {
    fn run_media(&mut self, index: usize) -> Result<(), String> {
        if self.generation.is_some() || self.media_job.is_some() {
            return Err("A generation is already running.".into());
        }
        let media = &mut self.media[index];
        let prompt = media.prompt.text().trim().to_owned();
        if prompt.is_empty() {
            return Err("Enter a prompt first.".into());
        }
        let dir = self.root.as_ref().ok_or("Open a project first.")?
            .join("generated").join(["images", "video", "audio"][index]);
        let port = media.port;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let token = cancel.clone();
        let result = std::thread::Builder::new().name(port.name().into())
            .spawn(move || generation_ports::media(port, &prompt, &dir, &token))
            .map_err(|err| err.to_string())?;
        self.media_job = Some(MediaJob { index, cancel, result: Some(result) });
        media.status = format!("{} · Generating…", port.name());
        Ok(())
    }

    fn poll_media(&mut self) {
        if !self.media_job.as_ref().and_then(|job| job.result.as_ref()).is_some_and(|result| result.is_finished()) {
            return;
        }
        let mut job = self.media_job.take().unwrap();
        let media = &mut self.media[job.index];
        media.status = match job.result.take().unwrap().join() {
            Ok(Ok(path)) => {
                let note = format!("Saved {}", path.display());
                media.result = Some(path);
                note
            }
            Ok(Err(error)) => error,
            Err(_) => "Generation worker stopped unexpectedly.".into(),
        };
    }
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            open: false,
            root: None,
            tabs: vec![Tab {
                number: 1,
                ..default()
            }],
            closed: Vec::new(),
            next_number: 2,
            closing: None,
            close_error: String::new(),
            active: 0,
            budget_preference: 1,
            budget_limit: modeling_gpu::BudgetLimit::default(),
            backend: trellis_generate::Backend::default(),
            page: Page::Model,
            texture: Port::TrellisTexture,
            check: false,
            media: [Media::new(Port::ZImage), Media::new(Port::Wan), Media::new(Port::MossSound)],
            media_job: None,
            prompt_focus: false,
            resolution: Resolution::default(),
            dropdown: false,
            model_choices: false,
            focus: false,
            generation: None,
            picker: None,
        }
    }
}

impl Workspace {
    fn new_tab(&mut self) -> Tab {
        let number = self.next_number;
        self.next_number = number.saturating_add(1);
        Tab {
            number,
            ..default()
        }
    }

    fn request_close(&mut self, index: usize) -> Result<(), String> {
        let Some(tab) = self.tabs.get(index) else {
            return Ok(());
        };
        if self.busy(index) {
            return Err("Wait for this tab's current operation before closing it.".into());
        }
        self.focus = false;
        self.dropdown = false;
        if tab.model.is_some()
            || !tab.references.is_empty()
            || !tab.history.is_empty()
            || !tab.draft.text().is_empty()
        {
            self.closing = Some(index);
            self.close_error.clear();
            Ok(())
        } else {
            self.close_tab(index, false)
        }
    }

    fn close_tab(&mut self, index: usize, keep: bool) -> Result<(), String> {
        if self.busy(index) {
            return Err("Wait for this tab's current operation before closing it.".into());
        }
        if keep {
            if self.closed.len() >= MAX_TABS {
                return Err("Reopen a saved tab before saving another.".into());
            }
            let root = self
                .root
                .as_ref()
                .ok_or("Save the project before saving a tab.")?;
            for reference in &mut self.tabs[index].references {
                if reference.saved.is_some() {
                    continue;
                }
                let dir = root.join("generated");
                std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
                let path = reference
                    .image
                    .write_to(&dir, rand::random::<u32>() as usize)?;
                reference.saved = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned);
            }
            self.closed.push(SavedTab::capture(&self.tabs[index]));
        }
        let removed = self.tabs.remove(index);
        let active = self.active;
        let replacement = self.tabs.is_empty();
        if replacement {
            let empty = self.new_tab();
            self.tabs.push(empty);
        }
        self.active = if active > index {
            active - 1
        } else {
            active.min(self.tabs.len() - 1)
        };
        if let Err(err) = self.save() {
            if replacement {
                self.tabs.clear();
            }
            self.tabs.insert(index, removed);
            self.active = active;
            if keep {
                self.closed.pop();
            }
            return Err(err);
        }
        if let Some(generation) = &mut self.generation {
            generation.tab -= usize::from(generation.tab > index);
        }
        if let Some((owner, _)) = &mut self.picker {
            *owner -= usize::from(*owner > index);
        }
        self.closing = None;
        self.close_error.clear();
        Ok(())
    }

    fn reopen(&mut self) -> Result<(), String> {
        if self.tabs.len() == MAX_TABS {
            return Err(format!("This project already has {MAX_TABS} model tabs."));
        }
        let Some(saved) = self.closed.pop() else {
            return Ok(());
        };
        let Some(root) = &self.root else {
            self.closed.push(saved);
            return Err("Save the project before reopening a tab.".into());
        };
        let active = self.active;
        self.active = self.tabs.len();
        self.tabs.push(saved.clone().restore(root));
        if let Err(err) = self.save() {
            self.active = active;
            self.tabs.pop();
            self.closed.push(saved);
            return Err(err);
        }
        self.focus = false;
        self.dropdown = false;
        Ok(())
    }

    fn budget(&self) -> u32 {
        self.budget_preference.min(self.budget_limit.max_gib())
    }

    pub(super) fn active(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn active_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn archive_path(root: &Path) -> PathBuf {
        root.join("generated/modeling.json")
    }

    pub(super) fn adopt_project(&mut self, session: &StudioSession) {
        // First save gives the current workspace a location; it isn't a project switch.
        if self.root.is_none() {
            self.root = session.project_root().map(Path::to_owned);
            self.save_or_status();
        }
    }

    fn check_project(&mut self, session: &StudioSession) {
        let root = session.project_root();
        if root == self.root.as_deref() {
            return;
        }
        let mut next = Self {
            open: self.open,
            root: root.map(Path::to_owned),
            budget_limit: self.budget_limit,
            ..default()
        };
        if let Some(root) = root {
            let path = Self::archive_path(root);
            if let Ok(file) = std::fs::File::open(path) {
                use std::io::Read;
                let result = serde_json::from_reader::<_, Archive>(file.take(MAX_ARCHIVE + 1));
                match result {
                    Ok(saved) if !saved.tabs.is_empty() && saved.tabs.len() <= MAX_TABS => {
                        next.tabs = saved
                            .tabs
                            .into_iter()
                            .enumerate()
                            .map(|(index, mut tab)| {
                                if tab.number == 0 {
                                    tab.number = index as u64 + 1;
                                }
                                tab.restore(root)
                            })
                            .collect();
                        next.closed = saved
                            .closed
                            .into_iter()
                            .rev()
                            .take(MAX_TABS)
                            .rev()
                            .collect();
                        next.next_number = next
                            .tabs
                            .iter()
                            .map(|tab| tab.number)
                            .chain(next.closed.iter().map(|tab| tab.number))
                            .max()
                            .unwrap_or(0)
                            .saturating_add(1)
                            .max(saved.next_number);
                        next.active = saved.active.min(next.tabs.len() - 1);
                        next.budget_preference = saved.budget;
                if trellis_generate::Backend::ALL.contains(&saved.backend) {
                    next.backend = saved.backend;
                }
                        next.resolution = saved.resolution;
                    }
                    _ => next.active_mut().status = "Could not load saved model tabs.".into(),
                }
            }
        }
        *self = next;
    }

    fn save(&self) -> Result<(), String> {
        let Some(root) = &self.root else {
            return Ok(());
        };
        let dir = root.join("generated");
        let saved = Archive {
            tabs: self.tabs.iter().map(SavedTab::capture).collect(),
            active: self.active,
            budget: self.budget_preference,
            backend: self.backend,
            resolution: self.resolution,
            closed: self.closed.clone(),
            next_number: self.next_number,
        };
        let bytes = serde_json::to_vec(&saved).map_err(|err| err.to_string())?;
        if bytes.len() as u64 > MAX_ARCHIVE {
            return Err("Model chat archive exceeds 8 MiB.".into());
        }
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|err| err.to_string())?;
        file.write_all(&bytes).map_err(|err| err.to_string())?;
        file.persist(Self::archive_path(root))
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    fn save_or_status(&mut self) {
        if let Err(err) = self.save() {
            self.active_mut().status = format!("Could not save model tabs: {err}");
        }
    }

    #[cfg(test)]
    fn push(tab: &mut Tab, role: &str, text: String) {
        tab.history
            .push((role.into(), text.chars().take(4000).collect()));
        if tab.history.len() > MAX_TURNS {
            tab.history.drain(..tab.history.len() - MAX_TURNS);
        }
    }

    fn busy(&self, index: usize) -> bool {
        self.tabs[index].job.is_some()
            || self.generation.as_ref().is_some_and(|job| job.tab == index)
            || self.picker.as_ref().is_some_and(|(tab, _)| *tab == index)
    }

    fn pick(&mut self, model: bool) -> Result<(), String> {
        if self.picker.is_some() || self.busy(self.active) {
            return Err("Wait for the current model operation.".into());
        }
        let root = if model {
            Some(self.root.clone().ok_or("Save the project first.")?)
        } else {
            None
        };
        let (send, receive) = mpsc::channel();
        std::thread::Builder::new()
            .name("arcana-model-file".into())
            .spawn(move || {
                let _ = send.send(pick_file(root.as_deref()));
            })
            .map_err(|err| err.to_string())?;
        self.picker = Some((self.active, Mutex::new(receive)));
        Ok(())
    }

    fn selected_backend(&self) -> trellis_generate::Backend {
        if self.page == Page::Texture {
            trellis_generate::Backend::Worker(self.texture)
        } else {
            self.backend
        }
    }

    pub(super) fn prompt(&mut self) -> Option<&mut super::composer::Composer> {
        if !self.open || !self.prompt_focus {
            return None;
        }
        self.page.media().map(|i| &mut self.media[i].prompt)
    }

    pub(super) fn mesh_open(&self) -> bool {
        self.open && self.page.media().is_none()
    }

    pub(super) fn blur_prompt(&mut self) {
        self.prompt_focus = false;
    }

    fn generate(&mut self) -> Result<(), String> {
        if self.generation.is_some() || self.media_job.is_some() || self.busy(self.active) {
            return Err("Wait for the current model operation.".into());
        }
        let backend = self.selected_backend();
        if self.active().model.is_some() && !backend.accepts_mesh() {
            return Err("Use + New to generate a separate model.".into());
        }
        let root = self
            .root
            .as_ref()
            .ok_or("Save the project before generating a model.")?;
        let references = &self.active().references;
        if references.is_empty() && (self.check || backend != trellis_generate::Backend::Worker(Port::TripoSf)) {
            return Err("Attach a reference image first.".into());
        }
        let job = trellis_generate::start(
            root,
            self.active().model.clone(),
            references.iter().map(|r| r.image.clone()).collect(),
            backend,
            trellis_generate::Budget::gib(self.budget()),
            self.resolution,
            self.check,
        )?;
        self.generation = Some(Generation {
            tab: self.active,
            job,
        });
        Ok(())
    }
}

fn pick_file(model_root: Option<&Path>) -> PickResult {
    let Some(root) = model_root else {
        let paths = reference_images::pick_files()?;
        if paths.is_empty() {
            return Ok(None);
        }
        if paths.len() > reference_images::MAX_IMAGES {
            return Err(format!(
                "Choose up to {} references.",
                reference_images::MAX_IMAGES
            ));
        }
        let images = paths
            .iter()
            .map(|p| reference_images::ReferenceImage::load(p))
            .collect::<Result<_, _>>()?;
        return Ok(Some(Picked::References(images)));
    };
    let Some(path) = rfd::FileDialog::new()
        .set_title("Open model GLB")
        .add_filter("GLB model", &["glb"])
        .pick_file()
    else {
        return Ok(None);
    };
    import_model(root, &path).map(|path| Some(Picked::Model(path)))
}

fn open_local_glb(path: &Path) -> Result<(std::fs::File, u64), String> {
    if arcana_content::ContentFormat::from_path(path) != Some(arcana_content::ContentFormat::Glb)
        || !path.symlink_metadata().is_ok_and(|meta| meta.is_file())
    {
        return Err("Choose a regular GLB file.".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|err| err.to_string())?;
    let meta = file.metadata().map_err(|err| err.to_string())?;
    if !meta.is_file() {
        return Err("Choose a regular GLB file.".into());
    }
    if meta.len() > model_preview::MAX_MODEL_BYTES {
        return Err("The GLB is larger than 2 GiB.".into());
    }
    Ok((file, meta.len()))
}

fn import_model(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let (source, len) = open_local_glb(path)?;
    let oversized = len > arcana_content::MAX_GLB_BYTES as u64;
    let dir = root.join("generated");
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let mut file = tempfile::Builder::new()
        .prefix(if oversized {
            "triposg-import-"
        } else {
            "model-import-"
        })
        .suffix(".glb")
        .tempfile_in(dir)
        .map_err(|err| err.to_string())?;
    if oversized {
        let copied =
            std::io::copy(&mut source.take(len + 1), &mut file).map_err(|err| err.to_string())?;
        if copied != len {
            return Err("The GLB changed while it was being imported.".into());
        }
        // Validate the large TripoSG layout without loading its BIN chunk.
        model_preview::simplified_model(file.reopen().map_err(|err| err.to_string())?)?;
    } else {
        let asset = arcana_content::import_local(arcana_content::ContentFormat::Glb, path)
            .map_err(|err| err.to_string())?;
        file.write_all(&asset.bytes)
            .map_err(|err| err.to_string())?;
    }
    let (_, path) = file.keep().map_err(|err| err.to_string())?;
    Ok(path)
}

fn add_to_scene(
    workspace: &Workspace,
    session: &mut StudioSession,
) -> Result<(arcana_project::EntityId, bool), String> {
    let path = workspace
        .active()
        .model
        .as_ref()
        .ok_or("Generate or open a model first.")?;
    let name = format!(
        "model-{}-{:016x}",
        workspace.active + 1,
        rand::random::<u64>()
    );
    let (source, len) = open_local_glb(path)?;
    let simplified = if len > arcana_content::MAX_GLB_BYTES as u64 {
        let bytes = model_preview::simplified_model(source)?;
        let mut file = tempfile::Builder::new()
            .prefix("simplified-model-")
            .suffix(".glb")
            .tempfile()
            .map_err(|err| err.to_string())?;
        file.write_all(&bytes).map_err(|err| err.to_string())?;
        Some(file)
    } else {
        None
    };
    let scene_path = simplified
        .as_ref()
        .map_or(path.as_path(), |file| file.path());
    session
        .import_local_content(scene_path, &name, arcana_content::AssetRights::Unverified)
        .map_err(|err| err.to_string())?;
    let proposal = session
        .propose_local_placement(&name, &name, [0.0; 3])
        .map_err(|err| err.to_string())?;
    session
        .apply(proposal, super::EditSource::Manual)
        .map_err(|err| err.to_string())?;
    Ok((arcana_project::EntityId(name), simplified.is_some()))
}

pub(super) fn execute(command: Command, editor: &mut Editor, session: &mut StudioSession) {
    let workspace = &mut editor.modeling;
    workspace.prompt_focus = false;
    workspace.check_project(session);
    if let Command::Open(open) = command {
        workspace.open = open;
        workspace.page = Page::Model;
        if open {
            workspace.budget_limit = modeling_gpu::detected_limit();
        }
        workspace.focus = false;
        workspace.dropdown = false;
        workspace.model_choices = false;
        editor.scene_chat.chat_focus = false;
        editor.model_chat.chat_focus = false;
        return;
    }
    if matches!(command, Command::Page(_)) {
        workspace.open = true;
        editor.scene_chat.chat_focus = false;
    }
    if !workspace.open {
        return;
    }
    if workspace.closing.is_some()
        && !matches!(command, Command::ConfirmClose(_) | Command::CancelClose)
    {
        return;
    }
    let result = match command {
        Command::Open(_) => unreachable!(),
        Command::Page(page) => {
            workspace.page = page;
            workspace.dropdown = false;
            workspace.model_choices = false;
            workspace.focus = false;
            editor.model_chat.chat_focus = false;
            Ok(())
        }
        Command::SelectPort(port) => {
            if port.texture() {
                workspace.texture = port;
            } else if let Some(i) = workspace.page.media() {
                workspace.media[i].port = port;
            }
            Ok(())
        }
        Command::ToggleCheck => {
            workspace.check = !workspace.check;
            Ok(())
        }
        Command::Prompt => {
            workspace.prompt_focus = true;
            editor.model_chat.chat_focus = false;
            Ok(())
        }
        Command::RunMedia | Command::OpenResult => {
            if let Some(index) = workspace.page.media() {
                let result = if matches!(command, Command::RunMedia) {
                    workspace.run_media(index)
                } else {
                    workspace.media[index].open()
                };
                if let Err(error) = result {
                    workspace.media[index].status = error;
                }
            }
            Ok(())
        }
        Command::New if workspace.tabs.len() < MAX_TABS => {
            workspace.active = workspace.tabs.len();
            let tab = workspace.new_tab();
            workspace.tabs.push(tab);
            workspace.focus = false;
            workspace.dropdown = false;
            workspace.save_or_status();
            Ok(())
        }
        Command::New => Err(format!("This project already has {MAX_TABS} model tabs.")),
        Command::Close(index) => workspace.request_close(index),
        Command::ConfirmClose(keep) => {
            if let Some(index) = workspace.closing {
                if let Err(err) = workspace.close_tab(index, keep) {
                    workspace.close_error = err;
                }
            }
            Ok(())
        }
        Command::CancelClose => {
            workspace.closing = None;
            workspace.close_error.clear();
            Ok(())
        }
        Command::Reopen => workspace.reopen(),
        Command::Select(index) => {
            if index < workspace.tabs.len() {
                workspace.active = index;
                workspace.focus = false;
                workspace.dropdown = false;
                workspace.save_or_status();
            }
            Ok(())
        }
        Command::Attach => workspace.pick(false),
        Command::RemoveLast => {
            let tab = workspace.active_mut();
            tab.references.pop();
            tab.status.clear();
            Ok(())
        }
        Command::Import if workspace.active().model.is_none() => workspace.pick(true),
        Command::Import => Err("Use + New to open a separate model.".into()),
        Command::Budget => {
            workspace.dropdown = !workspace.dropdown;
            workspace.model_choices = false;
            workspace.focus = false;
            Ok(())
        }
        Command::SetBudget(budget) => {
            workspace.budget_preference = budget.min(workspace.budget_limit.max_gib());
            workspace.dropdown = false;
            workspace.save_or_status();
            Ok(())
        }
        Command::SetResolution(resolution) => {
            workspace.focus = false;
            if workspace.backend == trellis_generate::Backend::Direct3d {
                Err("Direct3D-V3 refinement uses the 512 checkpoint.".into())
            } else {
                workspace.resolution = resolution;
                workspace.save_or_status();
                Ok(())
            }
        }
        Command::ModelChoice => {
            workspace.model_choices = !workspace.model_choices;
            workspace.dropdown = false;
            workspace.focus = false;
            Ok(())
        }
        Command::SetBackend(backend) => {
            workspace.backend = backend;
            workspace.model_choices = false;
            workspace.save_or_status();
            Ok(())
        }
        Command::Generate => workspace.generate(),
        Command::Cancel => {
            if let Some(job) = &workspace.media_job {
                job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                return;
            }
            let index = workspace.active;
            if let Some(job) = workspace.generation.as_mut().filter(|job| job.tab == index) {
                job.job.cancel();
            }
            Ok(())
        }
        Command::AnswerDownload(accepted) => {
            let index = workspace.active;
            if let Some(job) = workspace.generation.as_mut().filter(|job| job.tab == index) {
                job.job.answer_download(accepted);
            }
            Ok(())
        }
        Command::Add if workspace.busy(workspace.active) => {
            Err("Wait for this model's current job before adding it.".into())
        }
        Command::Add => add_to_scene(workspace, session).map(|(id, simplified)| {
            editor.status = if simplified {
                "Added a simplified model to the scene. The full GLB is unchanged. Save to keep the scene change.".into()
            } else {
                format!("Added {} to the scene. Save to keep the scene change.", id.0)
            };
            editor.selected = Some(id);
            editor.camera_request = Some(super::CameraRequest::Frame);
            workspace.open = false;
            workspace.focus = false;
            workspace.dropdown = false;
        }),
    };
    if let Err(err) = result {
        workspace.active_mut().status = err;
    }
}

pub(super) fn send_chat(editor: &mut Editor) {
    let request = editor.model_chat.command.text().trim().to_owned();
    if request.is_empty() || chat_running(editor) {
        return;
    }
    let references = editor.model_chat.references.clone();
    let history = editor
        .model_chat
        .chat_history
        .turns()
        .iter()
        .flat_map(|turn| {
            [
                ("user".into(), turn.prompt.clone()),
                ("assistant".into(), turn.reply.clone()),
            ]
        })
        .collect();
    let workspace = &editor.modeling;
    let job = if workspace.busy(workspace.active) {
        Err("Wait for this model's current job.".into())
    } else if let Some(path) = &workspace.active().model {
        model_refine::Job::start(path.clone(), history, request, references)
    } else if let Some(root) = &workspace.root {
        model_refine::Job::start_empty(root.join("generated"), history, request, references)
    } else {
        Err("Save the project before creating a model.".into())
    };
    match job {
        Ok(job) => {
            let id = super::record_model_chat_submission(editor);
            let tab = editor.modeling.active_mut();
            tab.job = Some((id, job));
            tab.status = "MAGE is working on this model…".into();
        }
        Err(error) => editor.model_chat.reference_error = Some(error),
    }
}

pub(super) fn chat_running(editor: &Editor) -> bool {
    let id = editor.model_chat.chat_history.active_id();
    editor
        .modeling
        .tabs
        .iter()
        .any(|tab| tab.job.as_ref().is_some_and(|(owner, _)| *owner == id))
}

pub(super) fn cancel_chat(editor: &mut Editor) {
    let id = editor.model_chat.chat_history.active_id();
    if let Some(tab) = editor
        .modeling
        .tabs
        .iter_mut()
        .find(|tab| tab.job.as_ref().is_some_and(|(owner, _)| *owner == id))
    {
        tab.job = None;
        tab.status = "Refinement cancelled. The prior model is unchanged.".into();
        chat::finish_model_turn(&mut editor.model_chat, id, tab.status.clone(), true);
    }
}

pub(super) fn dismiss_popovers(editor: &mut Editor) -> bool {
    let workspace = &mut editor.modeling;
    let dismissed = workspace.closing.take().is_some() || workspace.dropdown;
    workspace.close_error.clear();
    workspace.dropdown = false;
    dismissed
}

pub(super) fn poll(mut editor: ResMut<Editor>, session: Res<StudioSession>) {
    let mut completed = Vec::new();
    let state = &mut editor.modeling;
    state.check_project(&session);
    state.poll_media();
    let mut dirty = false;
    if let Some(generation) = &mut state.generation {
        if let Some(result) = generation.job.poll() {
            let tab = &mut state.tabs[generation.tab];
            match result {
                Ok(result) => {
                    tab.model = Some(result.path);
                    let summary = if result.resolution == 0 {
                        format!("{} complete.", result.topology)
                    } else {
                        format!("Model generated at {}. {}", result.resolution, result.topology)
                    };
                    tab.status = format!("{summary} {}", result.reference_note).trim().into();
                    dirty = true;
                }
                Err(err) => tab.status = err,
            }
            state.generation = None;
        }
    }
    if let Some((index, receiver)) = &mut state.picker {
        let result = match receiver
            .get_mut()
            .expect("model picker receiver poisoned")
            .try_recv()
        {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("File picker stopped.".into())),
        };
        if let Some(result) = result {
            let tab = &mut state.tabs[*index];
            match result {
                Ok(Some(Picked::References(images))) => {
                    if tab.references.len() + images.len() > reference_images::MAX_IMAGES {
                        tab.status = format!(
                            "Up to {} references per tab. Remove a reference first.",
                            reference_images::MAX_IMAGES
                        );
                    } else {
                        tab.references.extend(
                            images.into_iter().map(|image| TabReference { image, saved: None }),
                        );
                        tab.status.clear();
                    }
                }
                Ok(Some(Picked::Model(path))) => {
                    tab.model = Some(path);
                    tab.status = "Model opened.".into();
                    dirty = true;
                }
                Ok(None) => {}
                Err(err) => tab.status = err,
            }
            state.picker = None;
        }
    }
    for tab in &mut state.tabs {
        if let Some((id, result)) = tab
            .job
            .as_mut()
            .and_then(|(id, job)| job.poll().map(|result| (*id, result)))
        {
            tab.job = None;
            match result {
                Ok((reply, model)) => {
                    if let Some(model) = model {
                        tab.status = if tab.model.is_some() {
                            "New revision ready."
                        } else {
                            "Model created."
                        }
                        .into();
                        tab.model = Some(model);
                    } else {
                        tab.status.clear();
                    }
                    completed.push((id, reply, false));
                }
                Err(err) => {
                    tab.status = err.clone();
                    completed.push((id, format!("No changes applied: {err}"), true));
                }
            }
            dirty = true;
        }
    }
    if dirty {
        state.save_or_status();
    }
    for (id, reply, error) in completed {
        chat::finish_model_turn(&mut editor.model_chat, id, reply, error);
    }
}

#[derive(Component)]
pub(super) struct SceneWorkspace;
#[derive(Component)]
pub(super) struct ModelWorkspace;
#[derive(Component)]
pub(super) struct Tabs;
#[derive(Component)]
pub(super) struct ClosePrompt;
#[derive(Component)]
pub(super) struct BudgetChoices;
#[derive(Component)]
pub(super) struct ModelChoices;
#[derive(Component)]
pub(super) struct DownloadChoices;
#[derive(Component)]
pub(super) struct ScrollTools;
#[derive(Component)]
pub(super) struct Rail(Option<Page>);
#[derive(Component)]
pub(super) enum Section {
    Model,
    Builtin,
    Texture,
    Media,
    Port(Port),
    Result,
}
#[derive(Component)]
pub(super) enum Label {
    Visual,
    Prompt,
    MediaTitle,
    MediaStatus,
    MediaPort,
    Texture,
    Budget,
    BudgetNote,
    Backend,
    Resolution,
    Reference,
    Status,
}

pub(super) struct Icons {
    scene: Handle<Image>,
    model: Handle<Image>,
    texture: Handle<Image>,
    image: Handle<Image>,
    video: Handle<Image>,
    audio: Handle<Image>,
    memory: Handle<Image>,
    chevron: Handle<Image>,
}

impl Icons {
    pub(super) fn new(images: &mut Assets<Image>) -> Self {
        let mut draw = |lines| images.add(icon_image(lines));
        Self {
            texture: draw(&[
                &[(3., 5.), (17., 5.), (17., 11.), (3., 11.), (3., 5.)],
                &[(17., 8.), (21., 8.), (21., 14.), (10., 14.), (10., 21.)],
            ]),
            image: draw(&[
                &[(3., 3.), (21., 3.), (21., 21.), (3., 21.), (3., 3.)],
                &[(3., 18.), (10., 11.), (14., 15.), (17., 12.), (21., 16.)],
                &[(15., 7.), (16., 7.)],
            ]),
            video: draw(&[
                &[(2., 6.), (15., 6.), (15., 18.), (2., 18.), (2., 6.)],
                &[(15., 10.), (22., 6.), (22., 18.), (15., 14.)],
            ]),
            audio: draw(&[
                &[(3., 10.), (3., 14.)], &[(7., 6.), (7., 18.)],
                &[(11., 3.), (11., 21.)], &[(15., 9.), (15., 15.)],
                &[(19., 6.), (19., 18.)], &[(23., 11.), (23., 13.)],
            ]),
            scene: draw(&[
                &[(2., 3.), (22., 3.), (22., 21.), (2., 21.), (2., 3.)],
                &[(2., 16.), (8., 10.), (13., 15.), (16., 12.), (22., 18.)],
                &[(16., 7.), (18., 7.)],
            ]),
            model: draw(&[
                &[
                    (12., 2.),
                    (21., 7.),
                    (21., 17.),
                    (12., 22.),
                    (3., 17.),
                    (3., 7.),
                    (12., 2.),
                ],
                &[(3., 7.), (12., 12.), (21., 7.)],
                &[(12., 12.), (12., 22.)],
            ]),
            memory: draw(&[
                &[(4., 5.), (20., 5.), (20., 17.), (4., 17.), (4., 5.)],
                &[(8., 9.), (11., 9.), (11., 13.), (8., 13.), (8., 9.)],
                &[(14., 9.), (17., 9.), (17., 13.), (14., 13.), (14., 9.)],
                &[(8., 17.), (8., 20.), (17., 20.), (17., 17.)],
            ]),
            chevron: draw(&[&[(5., 9.), (12., 16.), (19., 9.)]]),
        }
    }
}

fn icon_image(lines: &[&[(f32, f32)]]) -> Image {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

    let mut pixmap = Pixmap::new(48, 48).expect("valid icon extent");
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    let stroke = Stroke {
        width: 1.7,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..default()
    };
    for line in lines {
        let Some((&(x, y), points)) = line.split_first() else {
            continue;
        };
        let mut path = PathBuilder::new();
        path.move_to(x, y);
        for &(x, y) in points {
            path.line_to(x, y);
        }
        if let Some(path) = path.finish() {
            pixmap.stroke_path(
                &path,
                &paint,
                &stroke,
                Transform::from_scale(2.0, 2.0),
                None,
            );
        }
    }
    let mut pixels = pixmap.take();
    // tiny-skia returns premultiplied white, whereas Bevy UI expects straight alpha.
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[..3].fill(255);
    }
    Image::new(
        Extent3d {
            width: 48,
            height: 48,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    )
}

fn icon(parent: &mut ChildSpawnerCommands, handle: &Handle<Image>, size: f32, tint: Color) {
    parent.spawn((
        ImageNode::new(handle.clone()).with_color(tint),
        Node {
            width: Val::Px(size),
            height: Val::Px(size),
            flex_shrink: 0.0,
            ..default()
        },
        bevy::ui::FocusPolicy::Pass,
    ));
}

pub(super) fn rail(parent: &mut ChildSpawnerCommands, style: &chat::Style, icons: &Icons) {
    parent
        .spawn((
            super::DockSide::Rail,
            Node {
                width: Val::Px(RAIL_WIDTH),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(10.0),
                padding: UiRect::vertical(Val::Px(12.0)),
                border: UiRect::right(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(style.surface()),
            BorderColor::all(chat::color(style.palette.border)),
        ))
        .with_children(|rail| {
            for (page, glyph, label) in [
                (None, &icons.scene, "Scene"),
                (Some(Page::Model), &icons.model, "Model"),
                (Some(Page::Texture), &icons.texture, "Texturing"),
                (Some(Page::Image), &icons.image, "Image"),
                (Some(Page::Video), &icons.video, "Video"),
                (Some(Page::Audio), &icons.audio, "Audio"),
            ] {
                rail.spawn((
                    Rail(page),
                    Interaction::None,
                    bevy::ui::FocusPolicy::Block,
                    Action::Model(page.map(Command::Page).unwrap_or(Command::Open(false))),
                    BackgroundColor(style.canvas()),
                    Node {
                        width: Val::Px(51.0),
                        height: Val::Px(51.0),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        flex_direction: FlexDirection::Column,
                        border_radius: BorderRadius::all(Val::Px(5.0)),
                        ..default()
                    },
                ))
                .with_children(|button| {
                    icon(button, glyph, 23.0, chat::color(style.palette.primary));
                    button.spawn(style.body(label, 11.0));
                });
            }
        });
}

fn button(
    parent: &mut ChildSpawnerCommands,
    style: &chat::Style,
    text: &str,
    command: Command,
    kind: chat::ButtonStyle,
) {
    style.button(parent, text, Action::Model(command), kind);
}

pub(super) fn build(
    parent: &mut ChildSpawnerCommands,
    style: &chat::Style,
    icons: &Icons,
    limit: modeling_gpu::BudgetLimit,
) {
    use chat::ButtonStyle::{Accent, Secondary};
    media_page(parent, style);
    parent
        .spawn((
            ModelWorkspace,
            Node {
                display: Display::None,
                flex_grow: 1.0,
                flex_basis: Val::ZERO,
                min_height: Val::ZERO,
                min_width: Val::ZERO,
                ..default()
            },
        ))
        .with_children(|page| {
            page.spawn((
                chat::Mount::Modeling,
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::ZERO,
                    min_width: Val::ZERO,
                    ..default()
                },
            ))
            .with_children(|view| {
                model_preview::build(view, style);
                view.spawn(Node {
                    position_type: PositionType::Absolute,
                    top: Val::ZERO,
                    left: Val::ZERO,
                    right: Val::ZERO,
                    padding: UiRect::horizontal(Val::Px(6.0)),
                    overflow: Overflow::scroll_x(),
                    ..super::row()
                })
                .insert((
                    Tabs,
                    BackgroundColor(style.surface()),
                    super::viewport::PointerOverlay,
                    bevy::ui::RelativeCursorPosition::default(),
                ));
                view.spawn((
                    ClosePrompt,
                    ZIndex(10),
                    super::viewport::PointerOverlay,
                    bevy::ui::RelativeCursorPosition::default(),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::ZERO,
                        right: Val::ZERO,
                        top: Val::ZERO,
                        bottom: Val::ZERO,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        display: Display::None,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.60)),
                ));
            });
            page.spawn(super::divider(super::DockSide::ModelInspector, style));
            let (mut node, fill) = super::panel(280.0, style);
            node.overflow = Overflow::scroll_y();
            page.spawn((
                super::DockSide::ModelInspector,
                ScrollTools,
                ScrollPosition::default(),
                bevy::ui::RelativeCursorPosition::default(),
                node,
                fill,
            ))
            .with_children(|tools| {
                tools.spawn((Section::Texture, Node {
                    flex_direction: FlexDirection::Column, row_gap: px(6), ..default()
                })).with_children(|pane| {
                    pane.spawn(style.heading("Texturing", 17.0));
                    pane.spawn((Label::Texture, style.quiet("", 12.0)));
                    for &port in Page::Texture.ports() {
                        button(pane, style, port.name(), Command::SelectPort(port), Secondary);
                    }
                });
                tools.spawn((Section::Model, Node {
                    flex_direction: FlexDirection::Column, row_gap: px(6), ..default()
                })).with_children(|tools| {
                tools.spawn(style.heading("Modeling", 17.0));
                tools.spawn(style.quiet("Geometry", 12.0));
                tools
                    .spawn((
                        Interaction::None,
                        FocusPolicy::Block,
                        Action::Model(Command::ModelChoice),
                        Secondary,
                        Node {
                            padding: UiRect::axes(px(9), px(5)),
                            min_height: px(28),
                            align_items: AlignItems::Center,
                            column_gap: px(5),
                            border_radius: BorderRadius::all(px(6)),
                            ..default()
                        },
                        BackgroundColor(style.button_color(Secondary, Interaction::None)),
                    ))
                    .with_children(|choice| {
                        choice.spawn((Label::Backend, style.heading("Model · TRELLIS.2", 13.0)));
                        icon(
                            choice,
                            &icons.chevron,
                            15.0,
                            chat::color(style.palette.primary),
                        );
                    });
                tools
                    .spawn((
                        ModelChoices,
                        Node {
                            display: Display::None,
                            flex_direction: FlexDirection::Column,
                            row_gap: px(4),
                            ..default()
                        },
                    ))
                    .with_children(|choices| {
                        for backend in trellis_generate::Backend::ALL {
                            button(
                                choices,
                                style,
                                backend.label(),
                                Command::SetBackend(backend),
                                Secondary,
                            );
                        }
                    });
                tools.spawn(super::row()).with_children(|row| {
                    button(row, style, "Generate GLB", Command::Generate, Accent);
                });
                });
                tools.spawn((Section::Texture, super::row())).with_children(|row| {
                    button(row, style, "Texture GLB", Command::Generate, Accent);
                });
                tools.spawn((
                    Interaction::None, FocusPolicy::Block, Action::Model(Command::ToggleCheck),
                    Secondary, BackgroundColor(style.button_color(Secondary, Interaction::None)),
                    Node { padding: UiRect::all(px(7)), border_radius: BorderRadius::all(px(6)), ..default() },
                )).with_children(|toggle| {
                    toggle.spawn((Label::Visual, style.body("", 12.0)));
                });
                tools.spawn((Label::Status, style.body("", 13.0)));
                tools
                    .spawn((
                        DownloadChoices,
                        Node {
                            display: Display::None,
                            ..super::row()
                        },
                    ))
                    .with_children(|row| {
                        button(
                            row,
                            style,
                            "Download and generate",
                            Command::AnswerDownload(true),
                            Accent,
                        );
                        button(
                            row,
                            style,
                            "Decline",
                            Command::AnswerDownload(false),
                            Secondary,
                        );
                    });
                tools.spawn((Section::Builtin, Node {
                    flex_direction: FlexDirection::Column, row_gap: px(6), ..default()
                })).with_children(|tools| {
                tools.spawn((Label::Resolution, style.quiet("Resolution · 512", 12.0)));
                tools.spawn(super::row()).with_children(|row| {
                    for resolution in Resolution::ALL {
                        button(
                            row,
                            style,
                            resolution.label(),
                            Command::SetResolution(resolution),
                            Secondary,
                        );
                    }
                });
                budget_control(tools, style, icons, limit);
                });
                tools.spawn(style.quiet("Model actions", 12.0));
                tools.spawn(super::row()).with_children(|row| {
                    button(row, style, "Open GLB", Command::Import, Secondary);
                    button(row, style, "Add to scene", Command::Add, Secondary);
                    button(row, style, "Cancel job", Command::Cancel, Secondary);
                });
                tools.spawn(super::row()).with_children(|row| {
                    button(row, style, "Attach reference", Command::Attach, Secondary);
                    button(row, style, "Remove last", Command::RemoveLast, Secondary);
                });
                tools.spawn((Label::Reference, style.quiet("", 11.0)));
            });
        });
}

fn media_page(parent: &mut ChildSpawnerCommands, style: &chat::Style) {
    use chat::ButtonStyle::{Accent, Secondary};
    parent.spawn((
        Section::Media,
        Node {
            flex_grow: 1.0, flex_basis: Val::ZERO, min_width: Val::ZERO,
            flex_direction: FlexDirection::Column, padding: UiRect::all(px(22)),
            row_gap: px(12), overflow: Overflow::scroll_y(), display: Display::None,
            ..default()
        },
        BackgroundColor(style.surface()),
        ScrollPosition::default(),
        bevy::ui::RelativeCursorPosition::default(),
    )).with_children(|page| {
        page.spawn((Label::MediaTitle, style.heading("", 17.0)));
        page.spawn((Label::MediaPort, style.quiet("", 13.0)));
        page.spawn(super::row()).with_children(|row| {
            for tab in [Page::Image, Page::Video, Page::Audio] {
                for &port in tab.ports() {
                    row.spawn((Section::Port(port), super::row())).with_children(|entry| {
                        button(entry, style, port.name(), Command::SelectPort(port), Secondary);
                    });
                }
            }
        });
        page.spawn(style.quiet("Prompt", 12.0));
        page.spawn((
            Interaction::None, FocusPolicy::Block, Action::Model(Command::Prompt),
            Secondary, BackgroundColor(style.button_color(Secondary, Interaction::None)),
            Node {
                padding: UiRect::all(px(12)), min_height: px(116),
                border_radius: BorderRadius::all(px(6)), ..default()
            },
        )).with_children(|field| {
            field.spawn((Label::Prompt, style.body("", 14.0)));
        });
        page.spawn(super::row()).with_children(|buttons| {
            button(buttons, style, "Generate", Command::RunMedia, Accent);
            button(buttons, style, "Cancel job", Command::Cancel, Secondary);
            buttons.spawn((Section::Result, super::row())).with_children(|entry| {
                button(entry, style, "Open result", Command::OpenResult, Secondary);
            });
        });
        page.spawn((Label::MediaStatus, style.body("", 13.0)));
    });
}

pub(super) fn sync_sections(editor: Res<Editor>, mut sections: Query<(&Section, &mut Node)>) {
    let state = &editor.modeling;
    for (section, mut node) in &mut sections {
        let visible = match section {
            Section::Model => state.page == Page::Model,
            Section::Builtin => state.page == Page::Model
                && !matches!(state.backend, trellis_generate::Backend::Worker(_)),
            Section::Texture => state.page == Page::Texture,
            Section::Media => state.open && state.page.media().is_some(),
            Section::Port(port) => state.page.ports().contains(port),
            Section::Result => state.page.media().is_some_and(|i| state.media[i].result.is_some()),
        };
        let display = if visible { Display::Flex } else { Display::None };
        if node.display != display { node.display = display; }
    }
}

fn budget_control(
    parent: &mut ChildSpawnerCommands,
    style: &chat::Style,
    icons: &Icons,
    limit: modeling_gpu::BudgetLimit,
) {
    let kind = chat::ButtonStyle::Secondary;
    parent
        .spawn((
            Interaction::None,
            bevy::ui::FocusPolicy::Block,
            Action::Model(Command::Budget),
            kind,
            Node {
                min_height: Val::Px(32.0),
                padding: UiRect::axes(Val::Px(9.0), Val::Px(5.0)),
                align_items: AlignItems::Center,
                column_gap: Val::Px(7.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BorderColor::all(chat::color(style.palette.border)),
            BackgroundColor(style.button_color(kind, Interaction::None)),
        ))
        .with_children(|budget| {
            let tint = chat::color(style.palette.primary);
            icon(budget, &icons.memory, 18.0, tint);
            budget.spawn(style.body("VRAM budget", 13.0));
            budget.spawn(Node {
                flex_grow: 1.0,
                ..default()
            });
            budget.spawn((Label::Budget, style.body("", 13.0)));
            icon(budget, &icons.chevron, 15.0, tint);
        });
    parent
        .spawn((
            BudgetChoices,
            Node {
                display: Display::None,
                ..super::row()
            },
        ))
        .with_children(|choices| {
            for gib in 0..=limit.max_gib() {
                button(
                    choices,
                    style,
                    &trellis_generate::Budget::gib(gib).label(),
                    Command::SetBudget(gib),
                    kind,
                );
            }
        });
    parent.spawn((Label::BudgetNote, style.quiet("", 12.0)));
}

#[derive(Default)]
pub(super) struct Rendered {
    tabs: Option<(usize, Vec<u64>, bool)>,
    closing: Option<(usize, String)>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    editor: Res<Editor>,
    style: Res<chat::Style>,
    mut commands: Commands,
    mut scene: Single<
        &mut Node,
        (
            With<SceneWorkspace>,
            Without<ModelWorkspace>,
            Without<BudgetChoices>,
            Without<ModelChoices>,
            Without<DownloadChoices>,
        ),
    >,
    mut model: Single<
        &mut Node,
        (
            With<ModelWorkspace>,
            Without<SceneWorkspace>,
            Without<BudgetChoices>,
            Without<ModelChoices>,
            Without<DownloadChoices>,
        ),
    >,
    mut choices: Single<
        &mut Node,
        (
            With<BudgetChoices>,
            Without<SceneWorkspace>,
            Without<ModelWorkspace>,
            Without<ModelChoices>,
            Without<DownloadChoices>,
        ),
    >,
    mut model_choices: Single<
        &mut Node,
        (
            With<ModelChoices>,
            Without<SceneWorkspace>,
            Without<ModelWorkspace>,
            Without<BudgetChoices>,
            Without<DownloadChoices>,
        ),
    >,
    mut download: Single<&mut Node, With<DownloadChoices>>,
    tabs: Single<Entity, With<Tabs>>,
    close_prompt: Single<Entity, With<ClosePrompt>>,
    mut rail: Query<(&Rail, &Interaction, &mut BackgroundColor)>,
    mut labels: Query<(&Label, &mut Text)>,
    mut rendered: Local<Rendered>,
) {
    use chat::ButtonStyle::{ActiveTab, Secondary, Tab as InactiveTab};
    let state = &editor.modeling;
    let tab = state.active();
    let download_pending = state
        .generation
        .as_ref()
        .is_some_and(|job| job.tab == state.active && job.job.awaiting_download());
    for (node, visible) in [
        (&mut **scene, !state.open),
        (&mut **model, state.mesh_open()),
        (&mut **choices, state.dropdown),
        (&mut **model_choices, state.model_choices),
        (&mut **download, download_pending),
    ] {
        let display = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
    for (rail, interaction, mut color) in &mut rail {
        let kind = if rail.0 == state.open.then_some(state.page) {
            ActiveTab
        } else {
            Secondary
        };
        color.set_if_neq(BackgroundColor(style.button_color(kind, *interaction)));
    }
    if !state.open {
        return;
    }
    let tabs_key = (
        state.active,
        state.tabs.iter().map(|tab| tab.number).collect(),
        !state.closed.is_empty(),
    );
    if rendered.tabs.as_ref() != Some(&tabs_key) {
        rendered.tabs = Some(tabs_key);
        commands
            .entity(*tabs)
            .despawn_children()
            .with_children(|row| {
                for (index, tab) in state.tabs.iter().enumerate() {
                    let kind = if state.active == index {
                        ActiveTab
                    } else {
                        InactiveTab
                    };
                    row.spawn((
                        Node {
                            flex_shrink: 0.0,
                            column_gap: Val::ZERO,
                            border: UiRect::top(Val::Px(2.0)),
                            ..super::row()
                        },
                        BorderColor::all(if index == state.active {
                            style.button_color(chat::ButtonStyle::Accent, Interaction::None)
                        } else {
                            Color::NONE
                        }),
                    ))
                    .with_children(|group| {
                        button(
                            group,
                            &style,
                            &format!("Model {}", tab.number),
                            Command::Select(index),
                            kind,
                        );
                        button(group, &style, "×", Command::Close(index), kind);
                    });
                }
                row.spawn(Node {
                    flex_shrink: 0.0,
                    ..super::row()
                })
                .with_children(|actions| {
                    button(actions, &style, "+", Command::New, Secondary);
                    if !state.closed.is_empty() {
                        button(
                            actions,
                            &style,
                            "Reopen Saved Tab",
                            Command::Reopen,
                            Secondary,
                        );
                    }
                });
            });
    }
    let closing = state
        .closing
        .map(|index| (index, state.close_error.clone()));
    if rendered.closing != closing {
        let mut overlay = commands.entity(*close_prompt);
        overlay.despawn_children();
        let display = if let Some((index, error)) = &closing {
            overlay.with_children(|parent| {
                parent
                    .spawn((
                        Node {
                            width: Val::Px(340.0),
                            max_width: Val::Percent(95.0),
                            padding: UiRect::all(Val::Px(16.0)),
                            row_gap: Val::Px(8.0),
                            flex_direction: FlexDirection::Column,
                            ..default()
                        },
                        BackgroundColor(style.raised()),
                    ))
                    .with_children(|dialog| {
                        dialog.spawn(style.heading("Save or Discard changes?", 17.0));
                        dialog.spawn(
                            style
                                .body(&format!("Close Model {}?", state.tabs[*index].number), 14.0),
                        );
                        if !error.is_empty() {
                            dialog.spawn(style.body(error, 13.0));
                        }
                        dialog.spawn(super::row()).with_children(|actions| {
                            button(
                                actions,
                                &style,
                                "Save",
                                Command::ConfirmClose(true),
                                chat::ButtonStyle::Accent,
                            );
                            button(
                                actions,
                                &style,
                                "Discard",
                                Command::ConfirmClose(false),
                                Secondary,
                            );
                            button(actions, &style, "Cancel", Command::CancelClose, Secondary);
                        });
                    });
            });
            Display::Flex
        } else {
            Display::None
        };
        overlay.queue(move |mut entity: EntityWorldMut| {
            if let Some(mut node) = entity.get_mut::<Node>() {
                node.display = display;
            }
        });
        rendered.closing = closing;
    }
    for (label, mut text) in &mut labels {
        let media = state.page.media().map(|i| &state.media[i]);
        let value = match label {
            Label::MediaTitle => match state.page {
                Page::Image => "Image",
                Page::Video => "Video",
                Page::Audio => "Audio",
                _ => "",
            }.into(),
            Label::MediaPort => media.map(|m| format!("Model · {}", m.port.name())).unwrap_or_default(),
            Label::MediaStatus => media.map(|m| m.status.clone()).unwrap_or_default(),
            Label::Prompt => match media {
                Some(m) if state.prompt_focus => format!("{}|", m.prompt.text()),
                Some(m) if !m.prompt.text().is_empty() => m.prompt.text().to_owned(),
                _ => "Describe what to generate…".into(),
            },
            Label::Texture => format!("Pipeline · {}", state.texture.name()),
            Label::Visual => format!("[{}] Automatic Visual Check & Refinement", if state.check {"x"} else {"  "}),
            Label::Budget if state.backend == trellis_generate::Backend::Direct3d
                && state.budget() != 0 =>
            {
                "Vulkan · automatic VRAM".into()
            }
            Label::Budget => trellis_generate::Budget::gib(state.budget()).label(),
            Label::BudgetNote => state
                .budget_limit
                .unavailable_reason()
                .unwrap_or(if state.backend == trellis_generate::Backend::Direct3d {
                    "CPU or Vulkan. Any GPU selection uses automatic allocation, not a hard cap."
                } else {
                    "Maximum for this job. Studio leaves VRAM for the desktop."
                })
                .into(),
            Label::Backend => format!("Model · {}", state.backend.label()),
            Label::Resolution if state.backend == trellis_generate::Backend::Direct3d => {
                "Fixed 512 · Preview · 1,024 tokens".into()
            }
            Label::Resolution => format!("Resolution · {}", state.resolution.label()),
            Label::Reference if state.selected_backend() == trellis_generate::Backend::Worker(Port::TripoSf) => {
                "Reconstruct the open mesh. Attach a reference for visual checks.".into()
            }
            Label::Reference if state.selected_backend().accepts_mesh() => {
                match tab.references.as_slice() {
                    [reference] => format!("Refine with {}", reference.image.name),
                    _ => "Attach exactly one image aligned with the active mesh.".into(),
                }
            }
            Label::Reference if tab.references.is_empty() => format!(
                "Attach up to {} full views, main view first.",
                reference_images::MAX_IMAGES
            ),
            Label::Reference => format!(
                "References ({}/{}): {}. Main view first; crops spanning opposite edges are skipped when full views exist.",
                tab.references.len(),
                reference_images::MAX_IMAGES,
                tab.references
                    .iter()
                    .map(|r| r.image.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Label::Status => state
                .generation
                .as_ref()
                .filter(|job| job.tab == state.active)
                .map_or_else(|| tab.status.clone(), |job| job.job.status()),
        };
        if text.0 != value {
            text.0 = value;
        }
    }
}

pub(super) fn scroll(
    editor: Res<Editor>,
    mut mouse: MessageReader<bevy::input::mouse::MouseWheel>,
    mut targets: Query<
        (
            &bevy::ui::RelativeCursorPosition,
            &mut ScrollPosition,
            Has<Tabs>,
        ),
        Or<(With<ScrollTools>, With<Tabs>)>,
    >,
) {
    for event in mouse.read() {
        if !editor.modeling.open || editor.modeling.closing.is_some() {
            continue;
        }
        for (cursor, mut position, horizontal) in &mut targets {
            if !cursor.cursor_over() {
                continue;
            }
            let scale = if event.unit == bevy::input::mouse::MouseScrollUnit::Line {
                28.0
            } else {
                1.0
            };
            if horizontal {
                let delta = if event.x == 0.0 { event.y } else { event.x };
                position.x = (position.x - delta * scale).max(0.0);
            } else {
                position.y = (position.y - event.y * scale).max(0.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn only_refinement_accepts_an_existing_mesh() {
        let mut state = Workspace::default();
        state.check = true;
        state.root = Some("project".into());
        state.active_mut().model = Some("coarse.glb".into());
        for backend in trellis_generate::Backend::ALL {
            state.backend = backend;
            let error = state.generate().unwrap_err();
            if backend.accepts_mesh() {
                assert_eq!(error, "Attach a reference image first.");
            } else {
                assert_eq!(error, "Use + New to generate a separate model.");
            }
        }
    }

    #[test]
    fn first_save_keeps_the_untitled_model_workspace() {
        let mut session = super::super::project_lifecycle::untitled();
        let mut state = Workspace::default();
        state.active_mut().draft = composer::Composer::from("Model a lantern");
        let (_send, receive) = mpsc::channel();
        state.picker = Some((0, receive.into()));
        let dir = tempfile::tempdir().unwrap();
        session.save_new_project(dir.path()).unwrap();
        state.adopt_project(&session);
        state.check_project(&session);
        assert_eq!(state.active().draft.text(), "Model a lantern");
        assert!(state.picker.is_some());
    }

    #[test]
    fn closing_empty_tabs_keeps_order_and_reindexes_other_operations() {
        let mut state = Workspace::default();
        for _ in 0..2 {
            let tab = state.new_tab();
            state.tabs.push(tab);
        }
        let (_send, receive) = mpsc::channel();
        state.picker = Some((2, receive.into()));
        assert!(state.request_close(2).is_err());
        state.active = 2;
        state.request_close(1).unwrap();
        assert!(state.closing.is_none());
        assert_eq!(state.active, 1);
        assert_eq!(state.picker.as_ref().unwrap().0, 1);
        assert_eq!(
            state.tabs.iter().map(|tab| tab.number).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(state.new_tab().number, 4);
    }

    #[test]
    fn save_close_reopens_work_after_restart_but_discard_keeps_only_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let mut session = StudioSession::new();
        session.set_scene("main").unwrap();
        session.save_new_project(&root).unwrap();
        let mut state = Workspace::default();
        state.check_project(&session);
        let generated = root.join("generated");
        std::fs::create_dir_all(&generated).unwrap();
        let model = generated.join("object.glb");
        std::fs::write(&model, b"model fixture").unwrap();
        let reference = dir.path().join("input.png");
        image::RgbImage::new(2, 2).save(&reference).unwrap();
        for _ in 0..2 {
            state.tabs[0].references.push(TabReference {
                image: reference_images::ReferenceImage::load(&reference).unwrap(),
                saved: None,
            });
        }
        state.tabs[0].model = Some(model.clone());
        state.tabs[0].draft.insert("Draft for model 1");
        Workspace::push(&mut state.tabs[0], "user", "Prior work".into());
        state.request_close(0).unwrap();
        assert_eq!(state.closing, Some(0));
        state.close_tab(0, true).unwrap();
        assert_eq!(state.active().number, 2);

        let mut reopened = Workspace::default();
        reopened.check_project(&session);
        reopened.reopen().unwrap();
        assert_eq!(reopened.active().number, 1);
        assert_eq!(reopened.active().model.as_ref(), Some(&model));
        assert_eq!(reopened.active().draft.text(), "Draft for model 1");
        assert_eq!(reopened.active().history[0].1, "Prior work");
        assert_eq!(reopened.active().references.len(), 2);
        reopened.request_close(1).unwrap();
        reopened.close_tab(1, false).unwrap();
        assert!(reopened.closed.is_empty());
        assert_eq!(reopened.tabs.len(), 1);
        assert!(model.is_file());
    }

    #[test]
    fn failed_close_save_preserves_the_open_tab_and_pending_choice() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("generated"), b"not a directory").unwrap();
        let mut state = Workspace {
            root: Some(dir.path().to_owned()),
            ..Workspace::default()
        };
        state.tabs[0].draft.insert("keep this");
        state.request_close(0).unwrap();
        assert!(state.close_tab(0, true).is_err());
        assert_eq!(state.tabs.len(), 1);
        assert_eq!(state.active().draft.text(), "keep this");
        assert_eq!(state.closing, Some(0));
        assert!(state.closed.is_empty());
    }

    #[test]
    fn generation_settings_default_for_older_projects_and_are_saved() {
        let old: Archive =
            serde_json::from_str(r#"{"tabs":[{"history":[]}],"active":0,"budget":1}"#).unwrap();
        assert_eq!(old.resolution, Resolution::R512);
        assert_eq!(old.backend, trellis_generate::Backend::Trellis);

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let mut session = StudioSession::new();
        session.set_scene("main").unwrap();
        session.save_new_project(&root).unwrap();
        let mut editor = Editor::default();
        editor.modeling.check_project(&session);
        editor.modeling.open = true;
        execute(
            Command::SetBackend(trellis_generate::Backend::TripoSg),
            &mut editor,
            &mut session,
        );
        execute(
            Command::SetResolution(Resolution::R2048),
            &mut editor,
            &mut session,
        );
        let archive: Archive =
            serde_json::from_slice(&std::fs::read(Workspace::archive_path(&root)).unwrap())
                .unwrap();
        assert_eq!(archive.resolution, Resolution::R2048);
        assert_eq!(archive.backend, trellis_generate::Backend::TripoSg);
        let mut reopened = Workspace::default();
        reopened.check_project(&session);
        assert_eq!(reopened.resolution, Resolution::R2048);
        assert_eq!(reopened.backend, trellis_generate::Backend::TripoSg);
    }

    #[test]
    fn unsaved_empty_tab_preserves_its_draft() {
        let mut editor = Editor::default();
        assert!(editor.modeling.active().model.is_none());
        send_chat(&mut editor);
        assert!(editor.model_chat.reference_error.is_none());
        editor.model_chat.command.insert("Make a box");
        send_chat(&mut editor);
        assert_eq!(
            editor.model_chat.reference_error.as_deref().unwrap(),
            "Save the project before creating a model."
        );
        assert_eq!(editor.model_chat.command.text(), "Make a box");
        assert!(editor.modeling.active().history.is_empty());
    }

    #[test]
    fn add_places_only_the_current_revision_and_returns_to_scene() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let mut session = StudioSession::new();
        session.set_scene("main").unwrap();
        session.save_new_project(&root).unwrap();
        let mut editor = Editor::default();
        execute(Command::Open(true), &mut editor, &mut session);
        execute(Command::New, &mut editor, &mut session);

        let recipe = serde_json::from_value(serde_json::json!({
            "version": 1,
            "shape": {"kind": "assembly", "parts": [
                {"shape": {"kind": "box", "size": [1.0, 2.0, 3.0]}},
            ]},
        }))
        .unwrap();
        let original = arcana_content::generate(&recipe).unwrap();
        let bytes = arcana_studio::session::refine_model_mesh(
            &original.bytes,
            "local x,y,z = get_vertex(1); set_vertex(1,x+0.25,y,z)",
        )
        .unwrap()
        .bytes;
        let path = root.join("generated/current.glb");
        std::fs::write(&path, &bytes).unwrap();
        editor.modeling.active_mut().model = Some(path);
        assert!(session.scene().unwrap().entities.is_empty());
        execute(Command::Add, &mut editor, &mut session);
        assert!(!editor.modeling.open, "{}", editor.modeling.active().status);
        assert_eq!(session.scene().unwrap().entities.len(), 1);
        let id = editor.selected.unwrap().0;
        assert_eq!(session.content_model_bytes(&id).unwrap(), bytes);
    }

    #[test]
    #[ignore = "requires a real oversized TripoSG export"]
    fn opens_and_places_an_oversized_triposg_export() {
        let source = PathBuf::from(std::env::var_os("ARCANA_TEST_OVERSIZED_TRIPOSG").unwrap());
        let len = source.metadata().unwrap().len();
        assert!(len > arcana_content::MAX_GLB_BYTES as u64);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let mut session = StudioSession::new();
        session.set_scene("main").unwrap();
        session.save_new_project(&root).unwrap();

        let imported = import_model(&root, &source).unwrap();
        assert_eq!(imported.metadata().unwrap().len(), len);
        let mut editor = Editor::default();
        execute(Command::Open(true), &mut editor, &mut session);
        editor.modeling.active_mut().model = Some(imported.clone());
        execute(Command::Add, &mut editor, &mut session);
        assert!(editor.status.contains("Added a simplified model"));
        let id = editor.selected.unwrap().0;
        let bytes = session.content_model_bytes(&id).unwrap();
        assert!(bytes.len() < arcana_content::MAX_GLB_BYTES);
        assert_eq!(imported.metadata().unwrap().len(), len);
        assert_eq!(source.metadata().unwrap().len(), len);
    }

    #[test]
    fn rejects_local_glbs_over_two_gib() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("too-large.glb");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(model_preview::MAX_MODEL_BYTES + 1)
            .unwrap();
        assert_eq!(
            open_local_glb(&path).unwrap_err(),
            "The GLB is larger than 2 GiB."
        );
    }

    #[test]
    fn model_tabs_keep_separate_meshes_and_chat_when_reopened() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let mut session = StudioSession::from_scene(&arcana_project::Scene {
            name: "Modeling test".into(),
            entities: vec![],
        })
        .unwrap();
        session.save_new_project(&root).unwrap();
        let mut editor = Editor::default();
        editor.modeling.open = true;
        editor.modeling.budget_limit =
            modeling_gpu::BudgetLimit::from_vram_bytes(Some(48 * modeling_gpu::GIB));
        let path = root.join("generated/first.glb");
        editor.modeling.check_project(&session);
        editor.modeling.active_mut().model = Some(path.clone());
        Workspace::push(editor.modeling.active_mut(), "user", "Make it wider".into());
        execute(Command::New, &mut editor, &mut session);
        execute(Command::SetBudget(u32::MAX), &mut editor, &mut session);
        assert_eq!(editor.modeling.budget(), 46);
        assert!(editor.modeling.active().model.is_none());
        assert!(editor.modeling.active().history.is_empty());

        let mut reopened = Workspace::default();
        reopened.check_project(&session);
        assert_eq!(reopened.budget(), 0);
        reopened.budget_limit =
            modeling_gpu::BudgetLimit::from_vram_bytes(Some(24 * modeling_gpu::GIB));
        assert_eq!(reopened.budget(), 22);
        assert_eq!(reopened.active, 1);
        assert_eq!(reopened.tabs[0].model.as_ref(), Some(&path));
        assert_eq!(reopened.tabs[0].history[0].1, "Make it wider");
        assert!(reopened.tabs[1].history.is_empty());
        execute(Command::SetBudget(0), &mut editor, &mut session);
        reopened = Workspace {
            budget_limit: editor.modeling.budget_limit,
            ..default()
        };
        reopened.check_project(&session);
        assert_eq!(reopened.budget(), 0);
    }

    #[test]
    fn workspace_renders_capped_vram_choices_and_switches_pages() {
        let mut world = World::new();
        world.init_resource::<Editor>();
        world.init_resource::<Assets<Font>>();
        world.init_resource::<Assets<Image>>();
        world.run_system_once(chat::load_style).unwrap();
        world
            .run_system_once(
                |mut commands: Commands,
                 style: Res<chat::Style>,
                 mut images: ResMut<Assets<Image>>| {
                    let icons = Icons::new(&mut images);
                    let mut glyphs = std::collections::HashSet::new();
                    for handle in [&icons.scene, &icons.model, &icons.texture, &icons.image,
                        &icons.video, &icons.audio, &icons.chevron, &icons.memory] {
                        let pixels = images.get(handle).unwrap().data.as_ref().unwrap();
                        assert!(pixels.chunks_exact(4).any(|rgba| rgba[3] != 0));
                        assert!(glyphs.insert(pixels), "duplicated glyph");
                    }
                    commands.spawn(Node::default()).with_children(|root| {
                        rail(root, &style, &icons);
                        root.spawn((SceneWorkspace, Node::default()));
                        build(
                            root,
                            &style,
                            &icons,
                            modeling_gpu::BudgetLimit::Available(6),
                        );
                    });
                },
            )
            .unwrap();

        world.run_system_once(sync).unwrap();
        world.resource_mut::<Editor>().modeling.open = true;
        world.resource_mut::<Editor>().modeling.dropdown = true;
        world.run_system_once(sync).unwrap();
        let scene = world
            .query_filtered::<&Node, With<SceneWorkspace>>()
            .single(&world)
            .unwrap();
        assert_eq!(scene.display, Display::None);
        let model = world
            .query_filtered::<&Node, With<ModelWorkspace>>()
            .single(&world)
            .unwrap();
        assert_eq!(model.display, Display::Flex);
        let mut options: Vec<_> = world
            .query::<&Action>()
            .iter(&world)
            .filter_map(|action| match action {
                Action::Model(Command::SetBudget(value)) => Some(*value),
                _ => None,
            })
            .collect();
        options.sort_unstable();
        assert_eq!(options, (0..=6).collect::<Vec<_>>());
        let resolutions: Vec<_> = world
            .query::<&Action>()
            .iter(&world)
            .filter_map(|action| match action {
                Action::Model(Command::SetResolution(value)) => Some(*value),
                _ => None,
            })
            .collect();
        assert_eq!(resolutions.len(), Resolution::ALL.len());
        assert!(Resolution::ALL.iter().all(|v| resolutions.contains(v)));
        let backends: Vec<_> = world
            .query::<&Action>()
            .iter(&world)
            .filter_map(|action| match action {
                Action::Model(Command::SetBackend(value)) => Some(*value),
                _ => None,
            })
            .collect();
        assert_eq!(backends.len(), trellis_generate::Backend::ALL.len());
        assert!(trellis_generate::Backend::ALL
            .iter()
            .all(|v| backends.contains(v)));
        world.resource_mut::<Editor>().modeling.model_choices = true;
        world.run_system_once(sync).unwrap();
        let dropdown = world
            .query_filtered::<&Node, With<ModelChoices>>()
            .single(&world)
            .unwrap();
        assert_eq!(dropdown.display, Display::Flex);
        assert_eq!(world.query::<&Rail>().iter(&world).count(), 6);
        assert!(!world.resource::<Editor>().modeling.check);
        for page in [Page::Texture, Page::Image, Page::Video, Page::Audio, Page::Model] {
            world.resource_mut::<Editor>().modeling.page = page;
            world.run_system_once(sync_sections).unwrap();
            world.run_system_once(sync).unwrap();
            let visible = world.query::<(&Section, &Node)>().iter(&world)
                .filter(|(_, node)| node.display == Display::Flex)
                .filter_map(|(section, _)| match section {
                    Section::Port(port) => Some(*port),
                    _ => None,
                }).collect::<Vec<_>>();
            if page.media().is_some() {
                assert_eq!(visible.len(), page.ports().len());
                assert!(page.ports().iter().all(|port| visible.contains(port)));
            }
            let model = world.query_filtered::<&Node, With<ModelWorkspace>>().single(&world).unwrap();
            assert_eq!(model.display == Display::Flex, page.media().is_none());
        }
        assert!(world
            .query::<&Text>()
            .iter(&world)
            .any(|text| text.0 == "Attach reference"));
        assert!(world.query::<&chat::Mount>().iter(&world).any(|mount| *mount == chat::Mount::Modeling));
    }
}
