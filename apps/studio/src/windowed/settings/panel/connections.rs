use super::{button, card, chat, edit_fields, row, Click, EditField, Input, Page, SettingsView};
use arcana_storage::{
    project_storage::{self, ProjectStorageBackend as Backend, ProjectStorageSettings},
    SyncReport,
};
use arcana_studio::{
    project_git,
    session::StudioSession,
    studio_git::{self, GitConfig, GitProvider},
};
use bevy::prelude::*;
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Mutex},
};

const GIT_URL: usize = 4;
const STORAGE_LOCATION: usize = 6;
const PROVIDERS: [GitProvider; 4] = [
    GitProvider::GitHub,
    GitProvider::GitLab,
    GitProvider::Gitea,
    GitProvider::Forgejo,
];
const BACKENDS: [(Backend, &str); 8] = [
    (Backend::Local, "Local"),
    (Backend::Nfs, "NFS (mounted)"),
    (Backend::Smb, "SMB (mounted)"),
    (Backend::S3, "S3-compatible"),
    (Backend::R2, "Cloudflare R2"),
    (Backend::Aws, "AWS S3"),
    (Backend::Dropbox, "Dropbox"),
    (Backend::Rclone, "Other rclone remote"),
];

#[derive(Clone, Copy)]
pub(super) enum Action {
    GitProvider(GitProvider),
    StorageBackend(Backend),
    SaveGit,
    AttachGit,
    CreateRemote,
    ConfirmCreate,
    SaveStorage,
    Push,
    Pull,
}

#[derive(Default)]
pub(super) struct View {
    root: Option<PathBuf>,
    provider: GitProvider,
    backend_index: usize,
    pub(super) fields: Vec<EditField>,
    load_errors: Vec<String>,
    status: Option<(String, bool)>,
    confirm: Option<GitConfig>,
    worker: Option<Worker>,
}

struct Worker {
    current_project: bool,
    rx: Mutex<mpsc::Receiver<Result<Outcome, String>>>,
}

enum Outcome {
    Done(String),
    Created(String),
    Sync(SyncReport),
}

impl View {
    pub(super) fn close(&mut self) -> Self {
        self.confirm = None;
        std::mem::take(self)
    }

    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    fn reset(&mut self, root: Option<&Path>) {
        self.root = root.map(Path::to_path_buf);
        self.fields.clear();
        self.load_errors.clear();
        self.status = None;
        self.confirm = None;
        if let Some(worker) = &mut self.worker {
            worker.current_project = false;
        }
    }

    fn load(&mut self) {
        let Some(root) = &self.root else { return };
        let git = project_git::load(root)
            .unwrap_or_else(|error| {
                self.load_errors.push(error);
                None
            })
            .unwrap_or_default();
        let storage = project_storage::load(root)
            .unwrap_or_else(|error| {
                self.load_errors
                    .push(format!("Could not load asset storage settings: {error}"));
                None
            })
            .unwrap_or(ProjectStorageSettings {
                backend: Backend::Local,
                location: String::new(),
                prefix: String::new(),
            });
        self.provider = git.provider;
        self.backend_index = backend_index(storage.backend);
        self.fields = vec![
            field("Host URL", git.provider.default_base_url(), "HTTPS only. Leave blank to use the provider default when available.", git.base_url),
            field("Namespace", "", "Leave blank for the authenticated account, or enter the organization or group path.", git.namespace),
            field("Repository", "", "", git.repository),
            field("Git remote name", "origin", "", git.remote_name),
            field("Clone URL", "", "Use a supported clone URL without credentials, or leave blank to initialize locally without a remote.", git.remote_url.unwrap_or_default()),
            field("API token environment variable", "", "Enter only the name of an environment variable set before Studio starts. Git transport credentials use a credential helper or SSH agent.", git.token_env.unwrap_or_default()),
            field("Folder or rclone remote name", "", "For Local, NFS and SMB, use an absolute folder on an existing disk or mount. For cloud storage, use an existing rclone remote name without a colon.", storage.location),
            field("Storage prefix", "", "Use bucket or bucket/folder for S3-compatible, R2 and AWS S3. Other cloud remotes accept an optional folder.", storage.prefix),
        ];
    }

    fn text(&self, index: usize) -> &str {
        self.fields[index].input.value.trim()
    }

    fn git(&self) -> GitConfig {
        let optional = |index| {
            let value = self.text(index);
            (!value.is_empty()).then(|| value.to_owned())
        };
        GitConfig {
            provider: self.provider,
            base_url: self.text(0).to_owned(),
            namespace: self.text(1).to_owned(),
            repository: self.text(2).to_owned(),
            remote_name: self.text(3).to_owned(),
            remote_url: optional(GIT_URL),
            token_env: optional(5),
        }
    }

    fn storage(&self) -> ProjectStorageSettings {
        ProjectStorageSettings {
            backend: BACKENDS[self.backend_index].0,
            location: self.text(STORAGE_LOCATION).to_owned(),
            prefix: self.text(STORAGE_LOCATION + 1).to_owned(),
        }
    }

    fn start(
        &mut self,
        message: &str,
        op: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("studio-connections".to_string())
            .spawn(move || {
                let _ = tx.send(op());
            }) {
            Ok(_) => {
                self.worker = Some(Worker {
                    current_project: true,
                    rx: Mutex::new(rx),
                });
                self.status = Some((message.into(), false));
            }
            Err(error) => self.finish(Err(format!("Could not start operation: {error}"))),
        }
    }

    fn poll(&mut self) -> bool {
        let Some(worker) = &mut self.worker else {
            return false;
        };
        let result = match worker.rx.get_mut().unwrap().try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("Connection operation stopped.".into()),
        };
        let current_project = worker.current_project;
        self.worker = None;
        if current_project {
            self.finish(result);
        }
        true
    }

    fn finish(&mut self, result: Result<Outcome, String>) {
        self.status = Some(match result {
            Ok(Outcome::Done(message)) => (message, false),
            Ok(Outcome::Created(url)) => {
                self.fields[GIT_URL].input = Input::new(url);
                ("Private repository created. Save Git settings to keep the clone URL, then initialize or attach it locally.".into(), false)
            }
            Ok(Outcome::Sync(report)) => sync_status(report),
            Err(message) => (message, true),
        });
    }
}

fn field(
    label: &'static str,
    placeholder: &'static str,
    help: &'static str,
    value: String,
) -> EditField {
    EditField {
        label,
        placeholder,
        help,
        secret: false,
        provider_field: None,
        input: Input::new(value),
    }
}

fn backend_index(backend: Backend) -> usize {
    BACKENDS
        .iter()
        .position(|(value, _)| *value == backend)
        .unwrap()
}

pub(super) fn lifecycle(panel: &mut SettingsView, root: Option<&Path>) {
    let showing = panel.open && panel.page == Page::Connections;
    let view = &mut panel.connections;
    if view.root.as_deref() != root {
        view.reset(root);
        if showing {
            panel.focus = None;
            panel.dirty = true;
        }
    }
    if !showing {
        view.confirm = None;
    }
    if showing && view.fields.is_empty() && root.is_some() {
        view.load();
        panel.dirty = true;
    }
    if view.poll() && showing {
        panel.dirty = true;
    }
}

pub(super) fn clicked(panel: &mut SettingsView, session: &StudioSession, action: Action) {
    let view = &mut panel.connections;
    let Some(root) = view.root.clone() else {
        return;
    };
    if session.project_root() != Some(root.as_path()) || view.fields.is_empty() || view.busy() {
        return;
    }
    panel.focus = None;
    let confirm = view.confirm.take();
    match action {
        Action::GitProvider(provider) => {
            if provider != view.provider {
                view.provider = provider;
                view.fields[0] = field(
                    "Host URL",
                    provider.default_base_url(),
                    "HTTPS only. Leave blank to use the provider default when available.",
                    String::new(),
                );
            }
        }
        Action::StorageBackend(backend) => view.backend_index = backend_index(backend),
        Action::SaveGit => {
            let config = view.git();
            view.start("Saving Git settings…", move || {
                project_git::save(&root, &config)?;
                Ok(Outcome::Done("Git settings saved.".into()))
            });
        }
        Action::AttachGit => {
            let config = view.git();
            view.start("Preparing local Git repository…", move || {
                let attachment =
                    studio_git::attach_remote(&root, &config).map_err(|error| error.to_string())?;
                let repo = if attachment.initialized {
                    "Initialized the local Git repository"
                } else {
                    "Local Git repository already initialized"
                };
                let remote = if attachment.remote_added {
                    " and added the remote."
                } else if config.remote_url.is_some() {
                    "; the requested remote is already attached."
                } else {
                    "; no remote was requested."
                };
                Ok(Outcome::Done(format!("{repo}{remote} Nothing was pushed.")))
            });
        }
        Action::CreateRemote => {
            let config = view.git();
            match config.validate_for_save() {
                Ok(()) => view.confirm = Some(config),
                Err(error) => view.finish(Err(error.to_string())),
            }
        }
        Action::ConfirmCreate => {
            let config = view.git();
            if confirm.as_ref() != Some(&config) {
                view.finish(Err(
                    "The Git settings changed. Review the request again.".into()
                ));
                panel.dirty = true;
                return;
            }
            view.start("Creating private repository…", move || {
                studio_git::create_private_repository(&config, None)
                    .map(Outcome::Created)
                    .map_err(|error| error.to_string())
            });
        }
        Action::SaveStorage => {
            let config = view.storage();
            view.start("Saving asset storage settings…", move || {
                project_storage::save(&root, &config).map_err(|error| error.to_string())?;
                Ok(Outcome::Done("Asset storage settings saved.".into()))
            });
        }
        Action::Push | Action::Pull => {
            let assets = session.assets().to_vec();
            let config = view.storage();
            let upload = matches!(action, Action::Push);
            let message = if upload {
                "Uploading asset originals…"
            } else {
                "Downloading asset originals…"
            };
            view.start(message, move || {
                let sync = if upload {
                    project_storage::push
                } else {
                    project_storage::pull
                };
                sync(&root, &config, &assets)
                    .map(Outcome::Sync)
                    .map_err(|error| error.to_string())
            });
        }
    }
    panel.dirty = true;
}

fn sync_status(report: SyncReport) -> (String, bool) {
    let success = report.success();
    let mut message = format!(
        "{} {} uploaded, {} downloaded, {} verified, {} failed; {} bytes still pending ({} unknown sizes).",
        if success { "Asset sync complete." } else { "Asset sync incomplete." },
        report.uploaded.len(), report.downloaded.len(), report.verified.len(),
        report.failures.len(), report.pending_bytes, report.pending_unknown,
    );
    for failure in report.failures.iter().take(3) {
        message.push_str(&format!("\n{}: {}", failure.digest, failure.message));
    }
    if report.failures.len() > 3 {
        message.push_str("\nAdditional failures omitted.");
    }
    (message, !success)
}

pub(super) fn render(parent: &mut ChildSpawnerCommands, panel: &SettingsView, style: &chat::Style) {
    let view = &panel.connections;
    if view.fields.is_empty() {
        card(
            parent,
            style,
            "No project folder",
            "Open or save a project folder to configure Git and asset storage.",
            |_| {},
        );
        return;
    }
    if view.status.is_some() || view.busy() || !view.load_errors.is_empty() {
        card(parent, style, "Connection status", "", |parent| {
            if let Some((message, error)) = &view.status {
                let color = if *error {
                    style.palette.error
                } else {
                    style.palette.text
                };
                parent.spawn(style.text(message, 14., color));
            } else if view.busy() {
                parent.spawn(style.text(
                    "Waiting for the previous project's connection operation to finish…",
                    14.,
                    style.palette.muted,
                ));
            }
            for error in &view.load_errors {
                parent.spawn(style.text(error, 14., style.palette.error));
            }
        });
    }
    card(parent, style, "Git repository",
        "Set up local Git or create a private repository on a host. Studio does not commit or push Git changes. Connection settings are stored on this machine.",
        |parent| {
        parent.spawn(row(6.)).with_children(|parent| {
            for provider in PROVIDERS {
                button(parent, style, provider.label(), Click::Connection(Action::GitProvider(provider)), provider == view.provider);
            }
        });
        edit_fields(parent, panel, style, 0..STORAGE_LOCATION);
        if !view.busy() {
            action_row(parent, style, &[
                ("Save Git settings", Action::SaveGit),
                ("Initialize / attach locally", Action::AttachGit),
                ("Review private repository creation", Action::CreateRemote),
            ]);
        }
        if let Some(config) = view.confirm.as_ref().filter(|config| **config == view.git()) {
            let host = if config.base_url.is_empty() { config.provider.default_base_url() } else { &config.base_url };
            parent.spawn(style.text(&format!(
                "Create private repository '{}' on {}? Studio will use the configured API credential for this host.",
                config.repository, host,
            ), 15., style.palette.text));
            action_row(parent, style, &[("Create private repository", Action::ConfirmCreate)]);
        }
    });
    card(parent, style, "Asset storage",
        "Push and pull transfer tracked asset originals only, not scenes or inventory records. Cloud targets use rclone with credentials configured outside Studio.",
        |parent| {
        parent.spawn(row(6.)).with_children(|parent| {
            for (index, (backend, label)) in BACKENDS.into_iter().enumerate() {
                button(parent, style, label, Click::Connection(Action::StorageBackend(backend)), index == view.backend_index);
            }
        });
        edit_fields(parent, panel, style, STORAGE_LOCATION..STORAGE_LOCATION + 2);
        if !view.busy() {
            action_row(parent, style, &[
                ("Save storage settings", Action::SaveStorage),
                ("Push asset originals", Action::Push),
                ("Pull asset originals", Action::Pull),
            ]);
        }
    });
}

fn action_row(parent: &mut ChildSpawnerCommands, style: &chat::Style, actions: &[(&str, Action)]) {
    parent.spawn(row(6.)).with_children(|parent| {
        for &(label, action) in actions {
            button(parent, style, label, Click::Connection(action), false);
        }
    });
}
