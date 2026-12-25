use std::sync::{mpsc, Mutex};

use arcana_studio::session::StudioSession;
use bevy::input::keyboard::{Key, KeyCode, KeyboardInput};
use bevy::input::mouse::{MouseButtonInput, MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
// Keep the focus-system interaction used by the settings panel's custom click and drag handling.
use bevy::ui::{
    DeprecatedInteraction as Interaction, FocusPolicy, RelativeCursorPosition, ScrollPosition,
    UiGlobalTransform,
};
use bevy::window::{Ime, PrimaryWindow};
use mage_core::settings::{
    self, Agent, Defaults, Effort, Field, FieldSpec, Provider, ProviderEdit, Settings,
};

use crate::windowed::preferences::{
    Binding, InputBindings, InteractionPreferences, NavigationPreset, Preference,
};
use crate::windowed::{chat, EditorBody, StudioRoot};

mod connections;

pub(in crate::windowed) struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SettingsView>().add_systems(
            Update,
            (lifecycle, buttons, keyboard, field_labels, scroll, render)
                .chain()
                .after(crate::windowed::keyboard),
        );
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Agent,
    Providers,
    Connections,
    Controls,
    Input,
}

impl Page {
    const ALL: [Self; 5] = [
        Self::Agent,
        Self::Providers,
        Self::Connections,
        Self::Controls,
        Self::Input,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Providers => "Providers",
            Self::Connections => "Project Connections",
            Self::Controls => "Controls",
            Self::Input => "Input",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Agent => "Choose how the Studio agent runs and which model it uses.",
            Self::Providers => "Configure model endpoints and credentials.",
            Self::Connections => "Manage the connections available to this project.",
            Self::Controls => "Adjust camera and editor interaction preferences.",
            Self::Input => "Review and customize keyboard, mouse, and gamepad bindings.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProviderPage {
    ChatGpt,
    Custom,
    Existing(String),
}

#[derive(Default)]
struct Input {
    value: String,
    cursor: usize,
    anchor: usize,
}

impl Input {
    fn new(value: String) -> Self {
        let cursor = value.len();
        Self {
            value,
            cursor,
            anchor: cursor,
        }
    }

    fn selection(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    fn insert(&mut self, value: &str) {
        let range = self.selection();
        self.cursor = range.start + value.len();
        self.anchor = self.cursor;
        self.value.replace_range(range, value);
    }

    fn previous(&self) -> usize {
        self.value[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.cursor
            + self.value[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8)
    }
}

struct EditField {
    label: &'static str,
    placeholder: &'static str,
    help: &'static str,
    secret: bool,
    provider_field: Option<Field>,
    input: Input,
}

impl EditField {
    fn provider(spec: FieldSpec, value: String) -> Self {
        Self {
            label: spec.label,
            placeholder: spec.placeholder,
            help: spec.help,
            secret: spec.field == Field::ApiKey,
            provider_field: Some(spec.field),
            input: Input::new(value),
        }
    }
}

struct JobResult {
    settings: Settings,
    message: String,
    select: Option<ProviderPage>,
    reset_form: bool,
}

type Reply = Result<JobResult, String>;

#[derive(Resource, Default)]
pub(in crate::windowed) struct SettingsView {
    open: bool,
    root: Option<Entity>,
    data: Option<Settings>,
    defaults: Option<Defaults>,
    page: Page,
    provider: Option<ProviderPage>,
    fields: Vec<EditField>,
    connections: connections::View,
    focus: Option<usize>,
    rebind: Option<Binding>,
    rebind_started: bool,
    dirty: bool,
    message: String,
    error: bool,
    job: Option<Mutex<mpsc::Receiver<Reply>>>,
    offsets: [f32; 2],
    scroll_focus: Option<usize>,
    reveal_focus: bool,
}

impl SettingsView {
    pub(in crate::windowed) fn is_open(&self) -> bool {
        self.open
    }

    pub(in crate::windowed) fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open = true;
            self.dirty = true;
        }
    }

    fn close(&mut self) {
        // Keep the operation running, but discard the form and unsaved keys.
        *self = Self {
            root: self.root.take(),
            job: self.job.take(),
            connections: self.connections.close(),
            ..default()
        };
    }

    fn reload_form(&mut self) {
        self.focus = None;
        let provider = self.selected_provider();
        let specs = match (&self.provider, provider) {
            (Some(ProviderPage::Custom), _) => settings::custom_fields(),
            (_, Some(provider)) => provider.catalog.fields.clone(),
            _ => Vec::new(),
        };
        self.fields = specs
            .into_iter()
            .map(|spec| {
                let value = provider
                    .map(|provider| {
                        let v = &provider.values;
                        match spec.field {
                            Field::ApiKey => None,
                            Field::Name => v.name.clone(),
                            Field::BaseUrl => v.base_url.clone(),
                            Field::Region => v.region.clone(),
                            Field::Project => v.project.clone(),
                            Field::Profile => v.profile.clone(),
                            Field::Models => Some(v.models.join(", ")),
                        }
                        .unwrap_or_default()
                    })
                    .unwrap_or_default();
                EditField::provider(spec, value)
            })
            .collect();
    }

    fn active_fields(&self) -> &[EditField] {
        match self.page {
            Page::Providers => &self.fields,
            Page::Connections => &self.connections.fields,
            _ => &[],
        }
    }

    fn input_mut(&mut self, index: usize) -> Option<&mut Input> {
        let fields = match self.page {
            Page::Providers => &mut self.fields,
            Page::Connections => &mut self.connections.fields,
            _ => return None,
        };
        fields.get_mut(index).map(|field| &mut field.input)
    }

    fn editing_blocked(&self) -> bool {
        if self.page == Page::Connections {
            self.connections.busy()
        } else {
            self.job.is_some()
        }
    }

    fn selected_provider(&self) -> Option<&Provider> {
        let ProviderPage::Existing(id) = self.provider.as_ref()? else {
            return None;
        };
        self.data.as_ref()?.providers.iter().find(|p| &p.id == id)
    }

    fn edit(&self) -> ProviderEdit {
        let mut edit = ProviderEdit {
            values: Default::default(),
            api_key: None,
        };
        for field in &self.fields {
            let Some(provider_field) = field.provider_field else {
                continue;
            };
            let input = &field.input;
            let value = (!input.value.trim().is_empty()).then(|| input.value.trim().to_owned());
            match provider_field {
                Field::ApiKey => edit.api_key = value,
                Field::Name => edit.values.name = value,
                Field::BaseUrl => edit.values.base_url = value,
                Field::Region => edit.values.region = value,
                Field::Project => edit.values.project = value,
                Field::Profile => edit.values.profile = value,
                Field::Models => {
                    edit.values.models = input
                        .value
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
            }
        }
        edit
    }

    fn start(&mut self, message: &str, work: impl FnOnce() -> Reply + Send + 'static) {
        self.message = message.into();
        self.error = false;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        self.job = Some(Mutex::new(rx));
        self.dirty = true;
    }
}

fn lifecycle(mut panel: ResMut<SettingsView>, session: Res<StudioSession>) {
    connections::lifecycle(&mut panel, session.project_root());
    let reply = panel
        .job
        .as_mut()
        .and_then(|rx| match rx.get_mut().unwrap().try_recv() {
            Ok(reply) => Some(reply),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("Settings operation stopped.".into()))
            }
        });
    if let Some(reply) = reply {
        panel.job = None;
        if !panel.open {
            return;
        }
        match reply {
            Ok(reply) => {
                if panel.defaults.is_none() {
                    panel.defaults = Some(reply.settings.defaults.clone());
                }
                panel.data = Some(reply.settings);
                panel.message = reply.message;
                if let Some(select) = reply.select {
                    panel.provider = Some(select);
                }
                if reply.reset_form {
                    panel.reload_form();
                }
            }
            Err(error) => {
                panel.error = true;
                panel.message = error;
            }
        }
        panel.dirty = true;
    }
    if panel.open
        && matches!(panel.page, Page::Agent | Page::Providers)
        && panel.data.is_none()
        && panel.job.is_none()
        && !panel.error
    {
        let cwd = std::env::temp_dir();
        panel.start("Loading settings…", move || {
            discovered(&cwd, "", None, true)
        });
    }
}

fn loaded(
    cwd: &std::path::Path,
    message: &str,
    select: Option<ProviderPage>,
    reset_form: bool,
) -> Reply {
    Ok(JobResult {
        settings: settings::load(cwd).map_err(|e| e.to_string())?,
        message: message.into(),
        select,
        reset_form,
    })
}

fn discovered(
    cwd: &std::path::Path,
    message: &str,
    select: Option<ProviderPage>,
    reset_form: bool,
) -> Reply {
    Ok(JobResult {
        settings: runtime()?
            .block_on(settings::discover(cwd))
            .map_err(|e| e.to_string())?,
        message: message.into(),
        select,
        reset_form,
    })
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

fn open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    let mut child = command.arg(url).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[derive(Component, Clone)]
enum Click {
    Back,
    Page(Page),
    TogglePreference(Preference),
    SetNavigation(NavigationPreset),
    Rebind(Binding),
    ResetBindings,
    Provider(ProviderPage),
    Focus(usize),
    BaseUrl(&'static str),
    Link(&'static str),
    Model(Option<String>),
    Agent(Agent),
    Effort(Effort),
    SaveDefaults,
    SaveProvider,
    Connection(connections::Action),
    TestProvider,
    Disconnect,
    SignIn,
    Refresh,
}

#[derive(Component)]
struct ButtonKind(chat::ButtonStyle);

#[derive(Component)]
struct SettingsScroll(usize);

fn buttons(
    mut buttons: Query<
        (&Interaction, &Click, &ButtonKind, &mut BackgroundColor),
        Changed<Interaction>,
    >,
    mut panel: ResMut<SettingsView>,
    style: Res<chat::Style>,
    mut prefs: ResMut<InteractionPreferences>,
    session: Res<StudioSession>,
) {
    for (interaction, click, kind, mut color) in &mut buttons {
        color.0 = style.button_color(kind.0, *interaction);
        if *interaction != Interaction::Pressed || !panel.open {
            continue;
        }
        if matches!(click, Click::Back) {
            panel.close();
            return;
        }
        if panel.editing_blocked()
            && !matches!(
                click,
                Click::Page(_)
                    | Click::TogglePreference(_)
                    | Click::SetNavigation(_)
                    | Click::Rebind(_)
                    | Click::ResetBindings
            )
        {
            continue;
        }
        panel.error = false;
        let cwd = std::env::temp_dir();
        match click {
            Click::Back => unreachable!(),
            Click::Page(page) => {
                panel.page = *page;
                panel.offsets = [0.; 2];
                panel.scroll_focus = None;
                panel.reveal_focus = false;
                panel.focus = None;
                panel.rebind = None;
                panel.message.clear();
            }
            Click::Connection(action) => {
                panel.focus = None;
                connections::clicked(&mut panel, &session, *action);
            }
            Click::Rebind(binding) => {
                panel.rebind = Some(*binding);
                panel.rebind_started = true;
                panel.message.clear();
            }
            Click::ResetBindings => {
                let mut updated = *prefs;
                updated.input = InputBindings::default();
                panel.rebind = None;
                save_controls(updated, &mut prefs, &mut panel);
            }
            Click::TogglePreference(option) => {
                let mut updated = *prefs;
                option.toggle(&mut updated);
                save_controls(updated, &mut prefs, &mut panel);
            }
            Click::SetNavigation(preset) => {
                let mut updated = *prefs;
                updated.navigation = *preset;
                save_controls(updated, &mut prefs, &mut panel);
            }
            Click::Provider(provider) => {
                if panel.provider.as_ref() != Some(provider) {
                    panel.provider = Some(provider.clone());
                    panel.offsets[1] = 0.;
                    panel.message.clear();
                    panel.reload_form();
                }
            }
            Click::Focus(index) => {
                panel.focus = Some(*index);
                continue;
            }
            Click::BaseUrl(url) => {
                if let Some(field) = panel
                    .fields
                    .iter_mut()
                    .find(|f| f.provider_field == Some(Field::BaseUrl))
                {
                    field.input = Input::new((*url).to_owned());
                }
                continue;
            }
            Click::Link(url) => {
                if let Err(error) = open_browser(url) {
                    panel.message = format!("Could not open browser: {error}");
                    panel.error = true;
                }
            }
            Click::Model(model) => {
                if let Some(defaults) = &mut panel.defaults {
                    defaults.model = model.clone();
                }
            }
            Click::Agent(agent) => {
                if let Some(defaults) = &mut panel.defaults {
                    defaults.agent = *agent;
                }
            }
            Click::Effort(effort) => {
                if let Some(defaults) = &mut panel.defaults {
                    defaults.effort = *effort;
                }
            }
            Click::SaveDefaults => {
                let Some(defaults) = panel.defaults.clone() else {
                    continue;
                };
                panel.start("Saving defaults…", move || {
                    settings::set_defaults(&defaults).map_err(|e| e.to_string())?;
                    discovered(
                        &cwd,
                        "Defaults saved. They apply to new chat turns.",
                        None,
                        false,
                    )
                });
            }
            Click::SaveProvider | Click::TestProvider => {
                let id = panel.selected_provider().map(|p| p.id.clone());
                let edit = panel.edit();
                if matches!(click, Click::SaveProvider) {
                    panel.start("Saving provider…", move || {
                        let id = settings::save_provider(&cwd, id.as_deref(), &edit)
                            .map_err(|e| e.to_string())?;
                        discovered(
                            &cwd,
                            "Provider saved.",
                            Some(ProviderPage::Existing(id)),
                            true,
                        )
                    });
                } else {
                    panel.start("Testing provider…", move || {
                        let message = runtime()?
                            .block_on(settings::test_provider(&cwd, id.as_deref(), &edit))
                            .map_err(|e| e.to_string())?;
                        loaded(&cwd, &message, None, false)
                    });
                }
            }
            Click::Disconnect => {
                let id = match &panel.provider {
                    Some(ProviderPage::ChatGpt) => settings::CHATGPT_PROVIDER.to_owned(),
                    Some(ProviderPage::Existing(id)) => id.clone(),
                    _ => continue,
                };
                panel.start("Disconnecting…", move || {
                    settings::disconnect_provider(&id).map_err(|e| e.to_string())?;
                    discovered(&cwd, "Disconnected.", None, true)
                });
            }
            Click::SignIn => {
                if panel.provider == Some(ProviderPage::ChatGpt) {
                    panel.start("Complete ChatGPT sign-in in your browser…", move || {
                        runtime()?
                            .block_on(settings::sign_in_chatgpt(open_browser))
                            .map_err(|e| e.to_string())?;
                        discovered(&cwd, "ChatGPT account connected.", None, true)
                    });
                } else if let Some(provider) = panel.selected_provider() {
                    let id = provider.id.clone();
                    let profile = panel.edit().values.profile;
                    panel.start("Signing in…", move || {
                        runtime()?
                            .block_on(settings::sign_in_cloud(&id, profile.as_deref()))
                            .map_err(|e| e.to_string())?;
                        discovered(&cwd, "Signed in.", None, true)
                    });
                }
            }
            Click::Refresh => {
                panel.start("Refreshing providers…", move || {
                    discovered(&cwd, "Provider list refreshed.", None, false)
                });
            }
        }
        panel.dirty = true;
    }
}

fn save_controls(
    updated: InteractionPreferences,
    prefs: &mut InteractionPreferences,
    panel: &mut SettingsView,
) {
    match updated.save() {
        Ok(()) => {
            *prefs = updated;
            panel.message.clear();
            panel.error = false;
        }
        Err(error) => {
            panel.message = format!("Could not save controls: {error}");
            panel.error = true;
        }
    }
    panel.dirty = true;
}

fn keyboard(
    mut events: MessageReader<KeyboardInput>,
    mut mouse: MessageReader<MouseButtonInput>,
    mut ime: MessageReader<Ime>,
    keys: Res<ButtonInput<KeyCode>>,
    mut panel: ResMut<SettingsView>,
    mut prefs: ResMut<InteractionPreferences>,
    windows: Query<Entity, With<PrimaryWindow>>,
) {
    let window = windows.single().ok().filter(|_| panel.open);
    let mouse_button = mouse
        .read()
        .find(|e| Some(e.window) == window && e.state.is_pressed())
        .map(|e| e.button);
    mouse.clear();
    let binding_started = std::mem::take(&mut panel.rebind_started);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
        || cfg!(target_os = "macos") && keys.any_pressed([KeyCode::SuperLeft, KeyCode::SuperRight]);
    for event in events
        .read()
        .filter(|e| Some(e.window) == window && e.state.is_pressed())
    {
        if let Some(binding) = panel.rebind {
            if event.key_code == KeyCode::Escape {
                panel.rebind = None;
                panel.dirty = true;
                break;
            }
            if binding != Binding::Orbit && !binding_started {
                let mut updated = *prefs;
                binding.rebind_key(&mut updated.input, event.key_code);
                panel.rebind = None;
                save_controls(updated, &mut prefs, &mut panel);
                break;
            }
            continue;
        }
        if event.key_code == KeyCode::Escape {
            if panel.focus.take().is_none() {
                panel.close();
                break;
            }
            continue;
        }
        if panel.editing_blocked() || panel.active_fields().is_empty() {
            continue;
        }
        if event.key_code == KeyCode::Tab {
            let count = panel.active_fields().len();
            panel.focus = Some(match panel.focus {
                Some(i) if shift => (i + count - 1) % count,
                Some(i) => (i + 1) % count,
                None if shift => count - 1,
                None => 0,
            });
            panel.reveal_focus = true;
            continue;
        }
        let Some(index) = panel.focus else { continue };
        let Some(input) = panel.input_mut(index) else {
            continue;
        };
        if ctrl {
            match event.key_code {
                KeyCode::KeyA => {
                    input.anchor = 0;
                    input.cursor = input.value.len();
                }
                KeyCode::KeyV => {
                    if let Ok(value) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                        input.insert(&value.replace(['\r', '\n'], " "));
                    }
                }
                _ => {}
            }
            continue;
        }
        let cursor = match &event.logical_key {
            Key::ArrowLeft => Some(if !shift && !input.selection().is_empty() {
                input.selection().start
            } else {
                input.previous()
            }),
            Key::ArrowRight => Some(if !shift && !input.selection().is_empty() {
                input.selection().end
            } else {
                input.next()
            }),
            Key::Home => Some(0),
            Key::End => Some(input.value.len()),
            Key::Backspace => {
                if input.selection().is_empty() {
                    input.anchor = input.previous();
                }
                input.insert("");
                None
            }
            Key::Delete => {
                if input.selection().is_empty() {
                    input.anchor = input.next();
                }
                input.insert("");
                None
            }
            Key::Character(value) => {
                input.insert(value);
                None
            }
            Key::Space => {
                input.insert(" ");
                None
            }
            _ => None,
        };
        if let Some(cursor) = cursor {
            input.cursor = cursor;
            if !shift {
                input.anchor = cursor;
            }
        }
    }
    if !binding_started && panel.rebind == Some(Binding::Orbit) {
        if let Some(button) = mouse_button {
            if button == MouseButton::Left {
                panel.message =
                    "Left mouse is reserved for selecting. Try another mouse button.".into();
                panel.dirty = true;
            } else {
                let mut updated = *prefs;
                updated.input.orbit = button;
                panel.rebind = None;
                save_controls(updated, &mut prefs, &mut panel);
            }
        }
    }
    for event in ime.read() {
        if let Ime::Commit {
            window: target,
            value,
        } = event
        {
            if Some(*target) == window && !panel.editing_blocked() {
                if let Some(index) = panel.focus {
                    if let Some(input) = panel.input_mut(index) {
                        input.insert(&value.replace(['\r', '\n'], " "));
                    }
                }
            }
        }
    }
}

#[derive(Component)]
struct FieldLabel(usize);

fn field_labels(
    panel: Res<SettingsView>,
    style: Res<chat::Style>,
    mut labels: Query<(&FieldLabel, &mut Text, &mut TextColor)>,
) {
    if !panel.is_changed() {
        return;
    }
    for (&FieldLabel(i), mut text, mut color) in &mut labels {
        let Some(field) = panel.active_fields().get(i) else {
            continue;
        };
        let input = &field.input;
        let focused = panel.focus == Some(i);
        let secret = field.secret;
        let display = |part: &str| {
            if secret {
                "•".repeat(part.chars().count())
            } else {
                part.to_owned()
            }
        };
        let value = if focused {
            let range = input.selection();
            if range.is_empty() {
                format!(
                    "{}│{}",
                    display(&input.value[..input.cursor]),
                    display(&input.value[input.cursor..])
                )
            } else {
                format!(
                    "{}⟦{}⟧{}",
                    display(&input.value[..range.start]),
                    display(&input.value[range.clone()]),
                    display(&input.value[range.end..])
                )
            }
        } else if input.value.is_empty() {
            if field.provider_field == Some(Field::ApiKey)
                && panel.selected_provider().is_some_and(|p| p.secret_present)
            {
                "Key saved — leave blank to keep it".into()
            } else {
                field.placeholder.into()
            }
        } else {
            display(&input.value)
        };
        **text = value;
        color.0 = rgb(if focused || !input.value.is_empty() {
            style.palette.text
        } else {
            style.palette.muted
        });
    }
}

const SCROLL_STEP: f32 = 36.;
const TRACK_INSET: f32 = 4.;
const MIN_THUMB_HEIGHT: f32 = 24.;

#[derive(Component)]
struct SettingsScrollbar(usize);

#[derive(Component)]
struct SettingsScrollThumb;

#[derive(Component)]
struct SettingsScrollContent;

struct ScrollDrag {
    track: Entity,
    grab_fraction: f32,
}

struct ScrollBounds {
    max_offset: f32,
    track: f32,
    thumb: f32,
}

impl ScrollBounds {
    fn new(viewport: f32, content: f32) -> Self {
        let track = (viewport - 2. * TRACK_INSET).max(0.);
        let thumb = (track * viewport / content.max(viewport).max(1.))
            .max(MIN_THUMB_HEIGHT)
            // Keep some travel even for a very short viewport.
            .min(track * 0.9);
        Self {
            max_offset: (content - viewport).max(0.),
            track,
            thumb,
        }
    }

    fn travel(&self) -> f32 {
        self.track - self.thumb
    }

    fn thumb_top(&self, offset: f32) -> f32 {
        offset / self.max_offset * self.travel()
    }

    fn drag_offset(&self, pointer: f32, grab_fraction: f32) -> f32 {
        ((pointer - grab_fraction * self.thumb) / self.travel()).clamp(0., 1.) * self.max_offset
    }
}

fn scroll(
    mut wheel: MessageReader<MouseWheel>,
    mut keyboard: MessageReader<KeyboardInput>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut panel: ResMut<SettingsView>,
    mut drag: Local<Option<ScrollDrag>>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    mut nodes: Query<(&ComputedNode, &mut Node), With<SettingsScrollContent>>,
    fields: Query<(&Click, &ComputedNode, &UiGlobalTransform)>,
    mut regions: Query<(
        &SettingsScroll,
        &RelativeCursorPosition,
        &ComputedNode,
        &UiGlobalTransform,
        &Children,
        &mut ScrollPosition,
    )>,
    mut tracks: Query<(
        Entity,
        &SettingsScrollbar,
        &RelativeCursorPosition,
        &Interaction,
        &Children,
        &mut Visibility,
    )>,
    mut thumbs: Query<
        (&mut Node, &mut BackgroundColor),
        (With<SettingsScrollThumb>, Without<SettingsScrollContent>),
    >,
    style: Res<chat::Style>,
) {
    let window = windows
        .single()
        .ok()
        .filter(|(_, window)| window.focused && panel.open)
        .map(|(entity, _)| entity);
    let mut lines = 0.;
    let mut pixels = 0.;
    for event in wheel.read().filter(|event| Some(event.window) == window) {
        match event.unit {
            MouseScrollUnit::Line => lines -= event.y,
            MouseScrollUnit::Pixel => pixels -= event.y,
        }
    }
    let mut pane_keys = Vec::new();
    for event in keyboard
        .read()
        .filter(|event| Some(event.window) == window && event.state.is_pressed())
    {
        match event.key_code {
            KeyCode::F6 if panel.page == Page::Providers && !event.repeat => {
                panel.scroll_focus = Some(if panel.scroll_focus == Some(0) { 1 } else { 0 });
                panel.focus = None;
                panel.reveal_focus = false;
            }
            KeyCode::PageUp | KeyCode::PageDown => pane_keys.push(event.key_code),
            KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::Home | KeyCode::End
                if panel.focus.is_none()
                    && !keys.any_pressed([
                        KeyCode::AltLeft,
                        KeyCode::AltRight,
                        KeyCode::ControlLeft,
                        KeyCode::ControlRight,
                        KeyCode::SuperLeft,
                        KeyCode::SuperRight,
                    ]) =>
            {
                pane_keys.push(event.key_code);
            }
            _ => {}
        }
    }
    if window.is_none() || !mouse.pressed(MouseButton::Left) || panel.dirty {
        *drag = None;
    }
    if !panel.open || panel.dirty {
        return;
    }

    if window.is_some() && mouse.just_pressed(MouseButton::Left) {
        if let Some((region, ..)) = regions.iter().find(|(_, cursor, ..)| cursor.cursor_over()) {
            panel.scroll_focus = Some(region.0);
            if region.0 == 0 {
                panel.focus = None;
            }
        }
    }
    let keyboard_region = if panel.focus.is_some() {
        1
    } else {
        panel.scroll_focus.unwrap_or(1)
    };
    let reveal = panel
        .focus
        .filter(|_| std::mem::take(&mut panel.reveal_focus));
    for (region, cursor, computed, transform, children, mut position) in &mut regions {
        let Some(content_entity) = children.iter().find(|entity| nodes.contains(*entity)) else {
            continue;
        };
        let Ok((content, mut content_node)) = nodes.get_mut(content_entity) else {
            continue;
        };
        let scale = computed.inverse_scale_factor();
        let viewport = computed.size().y * scale;
        let bounds = ScrollBounds::new(viewport, content.size().y * scale);
        let mut offset = position.0.y.clamp(0., bounds.max_offset);
        let track = tracks.iter_mut().find(|(_, track, ..)| track.0 == region.0);
        let over_track = track
            .as_ref()
            .is_some_and(|(_, _, cursor, _, _, visibility)| {
                **visibility != Visibility::Hidden && cursor.cursor_over()
            });
        if cursor.cursor_over() || over_track {
            offset += lines * SCROLL_STEP + pixels * scale;
        }
        if keyboard_region == region.0 {
            let page = (viewport - SCROLL_STEP).max(SCROLL_STEP);
            for key in &pane_keys {
                offset = match key {
                    KeyCode::ArrowUp => offset - SCROLL_STEP,
                    KeyCode::ArrowDown => offset + SCROLL_STEP,
                    KeyCode::PageUp => offset - page,
                    KeyCode::PageDown => offset + page,
                    KeyCode::Home => 0.,
                    KeyCode::End => bounds.max_offset,
                    _ => unreachable!(),
                }
                .clamp(0., bounds.max_offset);
            }
        }
        if let Some(index) = reveal.filter(|_| region.0 == 1) {
            if let Some((_, field, position_in_window)) = fields
                .iter()
                .find(|(click, ..)| matches!(click, Click::Focus(i) if *i == index))
            {
                let center = (position_in_window.affine().translation.y
                    - transform.affine().translation.y)
                    * scale;
                let top = center - field.size().y * scale / 2.;
                let bottom = center + field.size().y * scale / 2.;
                if top < -viewport / 2. {
                    offset = position.0.y + top + viewport / 2. - TRACK_INSET;
                } else if bottom > viewport / 2. {
                    offset = position.0.y + bottom - viewport / 2. + TRACK_INSET;
                }
            }
        }
        offset = offset.clamp(0., bounds.max_offset);

        if let Some((entity, _, cursor, interaction, children, mut visibility)) = track {
            let overflowing = bounds.max_offset > 0. && bounds.track > 0.;
            visibility.set_if_neq(if overflowing {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
            if overflowing {
                if let Some(relative) = cursor.normalized {
                    let pointer = relative.y * bounds.track;
                    if window.is_some()
                        && mouse.just_pressed(MouseButton::Left)
                        && *interaction == Interaction::Pressed
                    {
                        let top = bounds.thumb_top(position.0.y.clamp(0., bounds.max_offset));
                        let grab_fraction = if (top..=top + bounds.thumb).contains(&pointer) {
                            (pointer - top) / bounds.thumb
                        } else {
                            0.5
                        };
                        *drag = Some(ScrollDrag {
                            track: entity,
                            grab_fraction,
                        });
                        panel.focus = None;
                        panel.scroll_focus = Some(region.0);
                    }
                    if let Some(grab) = drag.as_ref().filter(|grab| grab.track == entity) {
                        offset = bounds.drag_offset(pointer, grab.grab_fraction);
                    }
                }
                if let Some((mut thumb, mut color)) = children
                    .first()
                    .and_then(|entity| thumbs.get_mut(*entity).ok())
                {
                    let top = Val::Px(bounds.thumb_top(offset));
                    let height = Val::Px(bounds.thumb);
                    if thumb.top != top || thumb.height != height {
                        thumb.top = top;
                        thumb.height = height;
                    }
                    let active = drag.as_ref().is_some_and(|d| d.track == entity)
                        || *interaction != Interaction::None
                        || (panel.focus.is_none() && panel.scroll_focus == Some(region.0));
                    color.set_if_neq(BackgroundColor(rgb(if active {
                        style.palette.primary
                    } else {
                        style.palette.muted
                    })));
                }
            } else if drag.as_ref().is_some_and(|d| d.track == entity) {
                *drag = None;
            }
        }
        if offset != position.0.y {
            position.0.y = offset;
        }
        if content_node.top != Val::Px(-offset) {
            content_node.top = Val::Px(-offset);
        }
        panel.offsets[region.0] = offset;
    }
}

fn rgb(value: u32) -> Color {
    Color::srgb_u8((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

fn column(gap: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(gap),
        ..default()
    }
}

fn row(gap: f32) -> Node {
    Node {
        flex_wrap: FlexWrap::Wrap,
        column_gap: Val::Px(gap),
        row_gap: Val::Px(gap),
        ..default()
    }
}

fn header(parent: &mut ChildSpawnerCommands, panel: &SettingsView, style: &chat::Style) {
    parent
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(22.), Val::Px(14.)),
                border: UiRect::bottom(Val::Px(1.)),
                ..column(12.)
            },
            BackgroundColor(rgb(style.palette.raised)),
            BorderColor::all(rgb(style.palette.border)),
        ))
        .with_children(|header| {
            header
                .spawn(Node {
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    ..row(10.)
                })
                .with_children(|bar| {
                    bar.spawn(column(2.)).with_children(|brand| {
                        brand.spawn(style.text("ARCANA STUDIO", 11., style.palette.primary));
                        brand.spawn(style.text("Settings", 26., style.palette.text));
                    });
                    button(bar, style, "Back to Editor", Click::Back, false);
                });
            header
                .spawn(Node {
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    ..row(8.)
                })
                .with_children(|bar| {
                    bar.spawn(Node {
                        min_width: Val::Px(0.),
                        ..row(6.)
                    })
                    .with_children(|tabs| {
                        for page in Page::ALL {
                            button(
                                tabs,
                                style,
                                page.title(),
                                Click::Page(page),
                                panel.page == page,
                            );
                        }
                    });
                    if panel.page == Page::Providers {
                        button(bar, style, "Refresh", Click::Refresh, false);
                    }
                });
        });
}

fn page_intro(parent: &mut ChildSpawnerCommands, style: &chat::Style, page: Page) {
    parent.spawn(column(4.)).with_children(|intro| {
        intro.spawn(style.text(page.title(), 27., style.palette.text));
        intro.spawn(style.text(page.description(), 14., style.palette.muted));
    });
}

fn card(
    parent: &mut ChildSpawnerCommands,
    style: &chat::Style,
    title: &str,
    description: &str,
    content: impl FnOnce(&mut ChildSpawnerCommands),
) {
    parent
        .spawn((
            Node {
                max_width: Val::Px(1000.),
                padding: UiRect::all(Val::Px(16.)),
                border: UiRect::all(Val::Px(1.)),
                border_radius: BorderRadius::all(Val::Px(10.)),
                ..column(12.)
            },
            BackgroundColor(rgb(style.palette.raised)),
            BorderColor::all(rgb(style.palette.border)),
        ))
        .with_children(|card| {
            card.spawn(column(4.)).with_children(|heading| {
                heading.spawn(style.text(title, 17., style.palette.text));
                if !description.is_empty() {
                    heading.spawn(style.text(description, 13., style.palette.muted));
                }
            });
            content(card);
        });
}

fn setting_row(
    parent: &mut ChildSpawnerCommands,
    style: &chat::Style,
    label: &str,
    control: impl FnOnce(&mut ChildSpawnerCommands),
) {
    parent
        .spawn((
            Node {
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                border: UiRect::top(Val::Px(1.)),
                padding: UiRect::top(Val::Px(8.)),
                ..row(10.)
            },
            BorderColor::all(rgb(style.palette.border)),
        ))
        .with_children(|item| {
            item.spawn(style.text(label, 14., style.palette.text));
            control(item);
        });
}

fn button(
    parent: &mut ChildSpawnerCommands,
    style: &chat::Style,
    label: impl Into<String>,
    click: Click,
    selected: bool,
) {
    let kind = if selected {
        chat::ButtonStyle::Accent
    } else {
        chat::ButtonStyle::Secondary
    };
    let text = if selected {
        style.palette.on_chip
    } else {
        style.palette.text
    };
    parent
        .spawn((
            Interaction::None,
            FocusPolicy::Block,
            click,
            ButtonKind(kind),
            Node {
                padding: UiRect::axes(Val::Px(12.), Val::Px(7.)),
                min_height: Val::Px(34.),
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.)),
                border_radius: BorderRadius::all(Val::Px(6.)),
                ..default()
            },
            BackgroundColor(style.button_color(kind, Interaction::None)),
            BorderColor::all(rgb(if selected {
                style.palette.primary
            } else {
                style.palette.border
            })),
        ))
        .with_child(style.text(label, 14., text));
}

fn scroll_region(
    parent: &mut ChildSpawnerCommands,
    panel: &SettingsView,
    style: &chat::Style,
    id: usize,
    sizing: Node,
    bg: Color,
    content: impl FnOnce(&mut ChildSpawnerCommands),
) {
    parent
        .spawn((
            Node {
                min_height: Val::Px(0.),
                ..sizing
            },
            BackgroundColor(bg),
            BorderColor::all(rgb(style.palette.border)),
        ))
        .with_children(|pane| {
            pane.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::ZERO,
                    bottom: Val::ZERO,
                    left: Val::ZERO,
                    right: Val::ZERO,
                    min_width: Val::Px(0.),
                    min_height: Val::Px(0.),
                    overflow: Overflow::clip(),
                    ..default()
                },
                SettingsScroll(id),
                RelativeCursorPosition::default(),
                ScrollPosition(Vec2::new(0., panel.offsets[id])),
            ))
            .with_children(|viewport| {
                viewport
                    .spawn((
                        SettingsScrollContent,
                        Node {
                            padding: UiRect::axes(Val::Px(22.), Val::Px(18.)),
                            position_type: PositionType::Absolute,
                            width: Val::Percent(100.),
                            top: Val::Px(-panel.offsets[id]),
                            ..column(14.)
                        },
                    ))
                    .with_children(content);
            });
            // Keep the rail stationary and inside the viewport's existing right padding.
            pane.spawn((
                Name::new(if id == 0 {
                    "Providers scrollbar"
                } else {
                    "Settings details scrollbar"
                }),
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(TRACK_INSET),
                    bottom: Val::Px(TRACK_INSET),
                    right: Val::Px(2.),
                    width: Val::Px(14.),
                    border_radius: BorderRadius::all(Val::Px(6.)),
                    ..default()
                },
                SettingsScrollbar(id),
                RelativeCursorPosition::default(),
                Interaction::None,
                FocusPolicy::Block,
                Visibility::Hidden,
                BackgroundColor(rgb(style.palette.border)),
            ))
            .with_child((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(2.),
                    right: Val::Px(2.),
                    border_radius: BorderRadius::all(Val::Px(5.)),
                    ..default()
                },
                SettingsScrollThumb,
                BackgroundColor(rgb(style.palette.muted)),
            ));
        });
}

fn render(
    mut commands: Commands,
    mut panel: ResMut<SettingsView>,
    style: Res<chat::Style>,
    prefs: Res<InteractionPreferences>,
    studio: Query<Entity, With<StudioRoot>>,
    mut editor: Query<&mut Node, With<EditorBody>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    let (Ok(studio), Ok(mut editor)) = (studio.single(), editor.single_mut()) else {
        return;
    };
    if !panel.open {
        if let Some(root) = panel.root.take() {
            commands.entity(root).despawn();
            editor.display = Display::Flex;
            window.ime_enabled = false;
        }
        return;
    }
    if !panel.dirty && !style.is_changed() {
        return;
    }
    editor.display = Display::None;
    window.ime_enabled = true;
    panel.dirty = false;
    if let Some(root) = panel.root.take() {
        commands.entity(root).despawn();
    }
    let root = commands
        .spawn((
            Name::new("Studio settings"),
            Node {
                width: Val::Percent(100.),
                flex_grow: 1.,
                min_height: Val::Px(0.),
                ..column(0.)
            },
            BackgroundColor(rgb(style.palette.bg)),
        ))
        .with_children(|root| {
            header(root, &panel, &style);
            if matches!(panel.page, Page::Controls | Page::Input | Page::Connections) {
                scroll_region(
                    root,
                    &panel,
                    &style,
                    1,
                    Node {
                        flex_grow: 1.,
                        min_height: Val::Px(0.),
                        ..default()
                    },
                    rgb(style.palette.bg),
                    |detail| {
                        page_intro(detail, &style, panel.page);
                        match panel.page {
                            Page::Input => {
                                input_bindings(detail, &style, prefs.input, panel.rebind);
                            }
                            Page::Connections => connections::render(detail, &panel, &style),
                            _ => controls(detail, &style, *prefs),
                        }
                    },
                );
            } else if let Some(settings) = &panel.data {
                root.spawn(Node {
                    flex_grow: 1.,
                    flex_basis: Val::ZERO,
                    min_height: Val::Px(0.),
                    ..default()
                })
                .with_children(|body| {
                    if panel.page == Page::Providers {
                        scroll_region(
                            body,
                            &panel,
                            &style,
                            0,
                            Node {
                                width: Val::Percent(31.),
                                max_width: Val::Px(275.),
                                border: UiRect::right(Val::Px(1.)),
                                ..default()
                            },
                            rgb(style.palette.raised),
                            |list| providers(list, &panel, settings, &style),
                        );
                    }
                    scroll_region(
                        body,
                        &panel,
                        &style,
                        1,
                        Node {
                            flex_grow: 1.,
                            min_width: Val::Px(0.),
                            ..default()
                        },
                        rgb(style.palette.bg),
                        |detail| {
                            page_intro(detail, &style, panel.page);
                            if panel.page == Page::Agent {
                                agent(detail, &panel, settings, &style);
                            } else {
                                provider_detail(detail, &panel, settings, &style);
                            }
                        },
                    );
                });
            } else {
                root.spawn(Node {
                    flex_grow: 1.,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    padding: UiRect::all(Val::Px(22.)),
                    ..column(12.)
                })
                .with_children(|empty| {
                    empty.spawn(style.text(
                        if panel.error {
                            "Settings are unavailable"
                        } else {
                            "Loading settings…"
                        },
                        20.,
                        style.palette.text,
                    ));
                    if panel.error {
                        button(empty, &style, "Try again", Click::Refresh, false);
                    }
                });
            }
            if !panel.message.is_empty() {
                root.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(22.), Val::Px(10.)),
                        border: UiRect::top(Val::Px(1.)),
                        align_items: AlignItems::Center,
                        ..row(10.)
                    },
                    BorderColor::all(rgb(style.palette.border)),
                    BackgroundColor(rgb(style.palette.raised_high)),
                ))
                .with_children(|status| {
                    let tone = if panel.error {
                        style.palette.error
                    } else {
                        style.palette.primary
                    };
                    status.spawn(style.text(
                        if panel.error { "Error" } else { "Status" },
                        12.,
                        tone,
                    ));
                    status.spawn(style.text(&panel.message, 13., style.palette.text));
                });
            }
        })
        .id();
    commands.entity(studio).add_child(root);
    panel.root = Some(root);
}

fn input_bindings(
    parent: &mut ChildSpawnerCommands,
    style: &chat::Style,
    input: InputBindings,
    pending: Option<Binding>,
) {
    card(
        parent,
        style,
        "Input bindings",
        "Select a binding to change it. Esc cancels; keys already in use are swapped.",
        |parent| {
            for (binding, label) in Binding::OPTIONS {
                setting_row(parent, style, label, |item| {
                    let active = pending == Some(binding);
                    let value = if active {
                        if binding == Binding::Orbit {
                            "Press a mouse button…"
                        } else {
                            "Press a key…"
                        }
                        .to_owned()
                    } else {
                        binding.label(input)
                    };
                    button(item, style, &value, Click::Rebind(binding), active);
                });
            }
            parent.spawn(row(8.)).with_children(|actions| {
                button(
                    actions,
                    style,
                    "Reset bindings",
                    Click::ResetBindings,
                    false,
                );
            });
        },
    );
}

fn controls(parent: &mut ChildSpawnerCommands, style: &chat::Style, prefs: InteractionPreferences) {
    card(
        parent,
        style,
        "Viewport navigation",
        match prefs.navigation {
            NavigationPreset::Blender => {
                "Middle mouse to orbit; Shift to pan, Ctrl to zoom. Numpad . frames selection."
            }
            NavigationPreset::IndustryCompatible => {
                "Alt + left/middle/right mouse to orbit/pan/zoom. F frames selection. Shift + F2 enters Live Play with the default binding."
            }
        },
        |parent| {
            setting_row(parent, style, "Keymap", |item| {
                for (preset, label) in NavigationPreset::OPTIONS {
                    button(
                        item,
                        style,
                        label,
                        Click::SetNavigation(preset),
                        prefs.navigation == preset,
                    );
                }
            });
        },
    );
    card(
        parent,
        style,
        "Studio behavior",
        "Startup settings take effect the next time you open Studio.",
        |parent| {
            for (option, label) in Preference::OPTIONS {
                setting_row(parent, style, label, |item| {
                    let on = option.value(prefs);
                    button(
                        item,
                        style,
                        if on { "On" } else { "Off" },
                        Click::TogglePreference(option),
                        on,
                    );
                });
            }
        },
    );
}

fn providers(
    parent: &mut ChildSpawnerCommands,
    panel: &SettingsView,
    settings: &Settings,
    style: &chat::Style,
) {
    parent.spawn(style.text("PROVIDER CATALOG", 11., style.palette.primary));
    parent.spawn(style.text("Subscriptions", 13., style.palette.muted));
    let chatgpt = if settings.chatgpt_account.is_some() {
        "ChatGPT  •  Connected"
    } else {
        "ChatGPT"
    };
    button(
        parent,
        style,
        chatgpt,
        Click::Provider(ProviderPage::ChatGpt),
        panel.provider == Some(ProviderPage::ChatGpt),
    );
    button(
        parent,
        style,
        "+ Add custom provider",
        Click::Provider(ProviderPage::Custom),
        panel.provider == Some(ProviderPage::Custom),
    );
    let mut all: Vec<_> = settings
        .providers
        .iter()
        .filter(|p| p.id != settings::CHATGPT_PROVIDER)
        .collect();
    all.sort_by(|a, b| (a.catalog.group, &a.name).cmp(&(b.catalog.group, &b.name)));
    let mut group = None;
    for provider in all {
        if group != Some(provider.catalog.group) {
            group = Some(provider.catalog.group);
            parent.spawn(style.text(provider.catalog.group.title(), 15., style.palette.muted));
        }
        let page = ProviderPage::Existing(provider.id.clone());
        let label = if provider.connected {
            format!("{}  ·  Connected", provider.name)
        } else {
            provider.name.clone()
        };
        button(
            parent,
            style,
            label,
            Click::Provider(page.clone()),
            panel.provider.as_ref() == Some(&page),
        );
    }
}

fn agent(
    parent: &mut ChildSpawnerCommands,
    panel: &SettingsView,
    settings: &Settings,
    style: &chat::Style,
) {
    let Some(defaults) = &panel.defaults else {
        return;
    };
    card(
        parent,
        style,
        "Agent defaults",
        "These settings apply to new Arcana chat turns and are shared with Mage.",
        |parent| {
            setting_row(parent, style, "Agent mode", |item| {
                item.spawn(row(6.)).with_children(|p| {
                    for agent in [Agent::Build, Agent::Plan] {
                        button(
                            p,
                            style,
                            agent.name(),
                            Click::Agent(agent),
                            agent == defaults.agent,
                        );
                    }
                });
            });
            parent.spawn(style.text(
                "Build can propose edits. Plan can inspect and playtest without staging edits.",
                13.,
                style.palette.muted,
            ));
            setting_row(parent, style, "Reasoning effort", |item| {
                item.spawn(row(6.)).with_children(|p| {
                    for effort in Effort::ALL {
                        button(
                            p,
                            style,
                            effort.as_str(),
                            Click::Effort(effort),
                            effort == defaults.effort,
                        );
                    }
                });
            });
        },
    );
    card(
        parent,
        style,
        "Model selection",
        defaults
            .model
            .as_deref()
            .unwrap_or("Current selection: Automatic"),
        |parent| {
            parent.spawn(row(6.)).with_children(|p| {
                button(
                    p,
                    style,
                    "Automatic model",
                    Click::Model(None),
                    defaults.model.is_none(),
                );
            });
            for provider in settings
                .providers
                .iter()
                .filter(|p| p.connected && !p.models.is_empty())
            {
                parent.spawn(style.text(&provider.name, 14., style.palette.muted));
                parent.spawn(row(6.)).with_children(|p| {
                    for model in &provider.models {
                        let id = format!("{}/{}", provider.id, model.id);
                        let selected = defaults.model.as_ref() == Some(&id);
                        button(p, style, &model.id, Click::Model(Some(id)), selected);
                    }
                });
            }
        },
    );
    parent.spawn(row(8.)).with_children(|actions| {
        button(actions, style, "Save defaults", Click::SaveDefaults, true);
    });
}

fn provider_detail(
    parent: &mut ChildSpawnerCommands,
    panel: &SettingsView,
    settings: &Settings,
    style: &chat::Style,
) {
    let provider = panel.selected_provider();
    let (name, description) = match (&panel.provider, provider) {
        (Some(ProviderPage::ChatGpt), _) => ("ChatGPT (your ChatGPT plan)", "Use your ChatGPT subscription instead of an API key. Arcana and Mage share the account connection."),
        (Some(ProviderPage::Custom), _) => ("Custom provider", "Configure an OpenAI-compatible endpoint."),
        (_, Some(provider)) => (provider.name.as_str(), provider.catalog.blurb),
        _ => ("Model providers", "Select a provider to configure it. Use ChatGPT to connect your subscription, or add a custom endpoint."),
    };
    card(parent, style, name, description, |parent| {
        provider_fields(parent, panel, settings, style);
    });
}

fn provider_fields(
    parent: &mut ChildSpawnerCommands,
    panel: &SettingsView,
    settings: &Settings,
    style: &chat::Style,
) {
    let provider = panel.selected_provider();
    let chatgpt = panel.provider == Some(ProviderPage::ChatGpt);
    if chatgpt {
        let account = settings.chatgpt_account.as_deref();
        parent.spawn(style.text(
            account.map_or_else(|| "Not connected".into(), |a| format!("Signed in as {a}")),
            16.,
            style.palette.text,
        ));
        parent.spawn(row(8.)).with_children(|row| {
            button(
                row,
                style,
                if account.is_some() {
                    "Switch account"
                } else {
                    "Sign in to ChatGPT"
                },
                Click::SignIn,
                true,
            );
            if account.is_some() {
                button(row, style, "Disconnect", Click::Disconnect, false);
            }
        });
        parent.spawn(style.text(
            "Choose your ChatGPT model under Agent after signing in.",
            14.,
            style.palette.muted,
        ));
        return;
    }
    if let Some(provider) = provider {
        if let Some(source) = &provider.source {
            parent.spawn(style.text(source, 13., style.palette.muted));
        }
        if let Some(note) = &provider.note {
            parent.spawn(style.text(note, 13., style.palette.muted));
        }
        parent.spawn(row(8.)).with_children(|row| {
            for &(name, url) in &provider.catalog.links {
                button(row, style, name, Click::Link(url), false);
            }
            if let Some(sign) = &provider.catalog.sign_in {
                button(row, style, sign.label, Click::SignIn, true);
                button(
                    row,
                    style,
                    "Install sign-in tool",
                    Click::Link(sign.install_url),
                    false,
                );
            }
        });
        if !provider.catalog.regions.is_empty() {
            parent.spawn(row(6.)).with_children(|row| {
                for &(label, url) in &provider.catalog.regions {
                    button(row, style, label, Click::BaseUrl(url), false);
                }
            });
        }
    }
    edit_fields(parent, panel, style, 0..panel.fields.len());
    if panel.provider.is_some() {
        parent.spawn(row(8.)).with_children(|row| {
            if !panel.fields.is_empty() {
                button(row, style, "Save provider", Click::SaveProvider, true);
            }
            button(row, style, "Test connection", Click::TestProvider, false);
            if provider.is_some_and(|p| p.connected || p.secret_present || p.custom) {
                button(row, style, "Disconnect", Click::Disconnect, false);
            }
        });
    }
}

fn edit_fields(
    parent: &mut ChildSpawnerCommands,
    panel: &SettingsView,
    style: &chat::Style,
    range: std::ops::Range<usize>,
) {
    for index in range {
        let field = &panel.active_fields()[index];
        parent.spawn(style.text(field.label, 15., style.palette.text));
        parent
            .spawn((
                Interaction::None,
                FocusPolicy::Block,
                Click::Focus(index),
                ButtonKind(chat::ButtonStyle::Secondary),
                Node {
                    padding: UiRect::all(Val::Px(9.)),
                    overflow: Overflow::clip(),
                    min_height: Val::Px(32.),
                    border_radius: BorderRadius::all(Val::Px(5.)),
                    ..default()
                },
                BackgroundColor(rgb(style.palette.prompt_bg)),
            ))
            .with_children(|parent| {
                let (text, font, color, node) = style.text("", 14., style.palette.text);
                parent.spawn((FieldLabel(index), text, font, color, node));
            });
        if !field.help.is_empty() {
            parent.spawn(style.text(field.help, 13., style.palette.muted));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Input;

    #[test]
    fn provider_input_replaces_unicode_selection_without_splitting_bytes() {
        let mut input = Input::new("aé猫".into());
        input.anchor = input.previous();
        input.insert("🦀");
        assert_eq!(input.value, "aé🦀");
        input.cursor = input.previous();
        input.anchor = input.previous();
        input.insert("");
        assert_eq!(input.value, "a🦀");
        assert_eq!(input.next(), input.value.len());
    }
}
