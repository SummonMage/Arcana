//! Mage's streaming conversation, overlaid on the scene.

use super::{
    author, composer, preferences::InteractionPreferences, viewport::PointerOverlay, Action,
    Editor, Readout,
};
use arcana_studio::session::StudioSession;
use bevy::{
    input::mouse::{MouseScrollUnit, MouseWheel},
    prelude::*,
    ui::{
        DeprecatedInteraction as Interaction, FocusPolicy, RelativeCursorPosition, ScrollPosition,
    },
    window::{CursorIcon, PrimaryWindow, SystemCursorIcon},
};
use pulldown_cmark::{Event as MarkdownEvent, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

fn scoped_history_path(root: &Path, modeling: bool) -> Result<PathBuf, String> {
    let home = dirs::data_local_dir().ok_or("No user data directory for chat history.")?;
    let name = if modeling { "modeling-chat" } else { "scene-chat" };
    arcana_studio::project_git::private_project_path(root, &home, name)
}

#[derive(Default)]
pub(super) struct ChatState {
    pub(super) command: composer::Composer,
    pub(super) references: Vec<super::reference_images::ReferenceImage>,
    pub(super) reference_job: Option<super::ReferenceJob>,
    pub(super) reference_error: Option<String>,
    pub(super) chat_history: History,
    pub(super) chat_open: bool,
    pub(super) chat_focus: bool,
    pub(super) chat_epoch: u64,
}

impl ChatState {
    pub(super) fn clear_references(&mut self) {
        self.references.clear();
        self.reference_job = None;
        self.reference_error = None;
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Conversation {
    id: u64,
    turns: Vec<author::Turn>,
    #[serde(skip)]
    draft: composer::Composer,
    #[serde(skip)]
    draft_references: Vec<super::reference_images::ReferenceImage>,
}

impl Conversation {
    fn title(&self) -> String {
        self.turns
            .first()
            .map(|turn| {
                let title = turn.prompt.split_whitespace().collect::<Vec<_>>().join(" ");
                let mut short: String = title.chars().take(36).collect();
                if short.len() < title.len() {
                    short.push('…');
                }
                short
            })
            .unwrap_or_else(|| "New conversation".into())
    }

    fn matches(&self, query: &str) -> bool {
        query.split_whitespace().all(|word| {
            self.title().to_lowercase().contains(word)
                || self.turns.iter().any(|turn| {
                    turn.prompt.to_lowercase().contains(word)
                        || author::visible_reply(&turn.reply, true)
                            .to_lowercase()
                            .contains(word)
                })
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Archive {
    active: u64,
    tabs: Vec<u64>,
    conversations: Vec<Conversation>,
}

pub(super) struct History {
    archive: Archive,
    root: Option<PathBuf>,
    picker: bool,
    query: String,
    revision: u64,
}

impl Default for History {
    fn default() -> Self {
        let mut history = Self {
            archive: Archive::default(),
            root: None,
            picker: false,
            query: String::new(),
            revision: 0,
        };
        history.create();
        history
    }
}

impl History {
    fn load(root: &Path) -> Result<Self, String> {
        Self::load_scoped(root, false)
    }

    fn load_scoped(root: &Path, modeling: bool) -> Result<Self, String> {
        let path = scoped_history_path(root, modeling)?;
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    root: Some(root.into()),
                    ..Self::default()
                });
            }
            Err(error) => return Err(error.to_string()),
        };
        let mut archive: Archive =
            serde_json::from_reader(io::BufReader::new(file)).map_err(|e| e.to_string())?;
        let mut ids = std::collections::HashSet::new();
        let mut tabs = std::collections::HashSet::new();
        if archive
            .conversations
            .iter()
            .any(|item| !ids.insert(item.id))
            || !archive.tabs.contains(&archive.active)
            || archive
                .tabs
                .iter()
                .any(|id| !ids.contains(id) || !tabs.insert(id))
            || ids.contains(&u64::MAX)
        {
            return Err("the file contains invalid conversation IDs or tabs".into());
        }
        for item in &mut archive.conversations {
            for turn in &mut item.turns {
                if turn.streaming {
                    turn.streaming = false;
                    turn.error = Some("This reply was interrupted when Studio closed.".into());
                }
            }
        }
        Ok(Self {
            archive,
            root: Some(root.into()),
            picker: false,
            query: String::new(),
            revision: 1,
        })
    }

    fn save(&self) -> Result<(), String> {
        self.save_scoped(false)
    }

    fn save_scoped(&self, modeling: bool) -> Result<(), String> {
        let Some(root) = &self.root else {
            return Ok(());
        };
        let path = scoped_history_path(root, modeling)?;
        std::fs::create_dir_all(path.parent().expect("archive has a directory"))
            .map_err(|error| error.to_string())?;
        let json = serde_json::to_vec(&self.archive).map_err(|e| e.to_string())?;
        // Stage beside the archive for atomic replacement, with private permissions.
        use std::sync::atomic::{AtomicU64, Ordering};
        static TEMP_ID: AtomicU64 = AtomicU64::new(0);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let (temp, mut file) = loop {
            let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), id));
            match options.open(&temp) {
                Ok(file) => break (temp, file),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        };
        let result = file.write_all(&json).and_then(|_| file.sync_all());
        drop(file);
        let result = result.and_then(|_| std::fs::rename(&temp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result.map_err(|e| e.to_string())
    }

    fn create(&mut self) {
        let id = self
            .archive
            .conversations
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(0)
            + 1;
        self.archive
            .conversations
            .push(Conversation { id, ..default() });
        self.open(id);
    }

    fn open(&mut self, id: u64) {
        if !self.archive.tabs.contains(&id) {
            self.archive.tabs.push(id);
        }
        self.archive.active = id;
        self.picker = false;
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn active_id(&self) -> u64 {
        self.archive.active
    }

    fn item(&self, id: u64) -> Option<&Conversation> {
        self.archive.conversations.iter().find(|item| item.id == id)
    }

    fn item_mut(&mut self, id: u64) -> &mut Conversation {
        self.archive
            .conversations
            .iter_mut()
            .find(|item| item.id == id)
            .unwrap()
    }

    pub(super) fn turns(&self) -> &[author::Turn] {
        &self.item(self.active_id()).unwrap().turns
    }

    pub(super) fn turns_mut(&mut self, id: u64) -> &mut Vec<author::Turn> {
        &mut self.item_mut(id).turns
    }

    fn matches(&self) -> impl Iterator<Item = &Conversation> {
        let query = self.query.to_lowercase();
        self.archive
            .conversations
            .iter()
            .rev()
            .filter(move |item| item.matches(&query))
    }
}

pub(super) fn persist(editor: &mut Editor) {
    let history = &mut editor.scene_chat.chat_history;
    history.revision = history.revision.wrapping_add(1);
    if let Err(error) = history.save() {
        editor.status = format!("Could not save chat history: {error}");
    }
}

pub(super) fn persist_model_chat(chat: &mut ChatState) {
    chat.chat_history.revision = chat.chat_history.revision.wrapping_add(1);
    if let Err(error) = chat.chat_history.save_scoped(true) {
        chat.reference_error = Some(format!("Could not save chat history: {error}"));
    }
}

pub(super) fn finish_model_turn(chat: &mut ChatState, id: u64, response: String, error: bool) {
    if let Some(turn) = chat.chat_history.turns_mut(id).last_mut() {
        if error {
            turn.error = Some(response);
        } else {
            turn.reply = response;
        }
        turn.streaming = false;
        persist_model_chat(chat);
    }
}

pub(super) fn reset_project(editor: &mut Editor, session: &StudioSession) {
    editor.author_job = None;
    editor.model_draft = None;
    editor.pending_chat = None;
    for (chat, modeling) in [(&mut editor.scene_chat, false), (&mut editor.model_chat, true)] {
        chat.chat_focus = false;
        chat.command = default();
        chat.clear_references();
        let revision = chat.chat_history.revision.wrapping_add(1);
        chat.chat_history = session
            .project_root()
            .map(|root| if modeling { History::load_scoped(root, true) } else { History::load(root) })
            .transpose()
            .unwrap_or_else(|error| {
                editor.status =
                    format!("Could not load chat history (original left untouched): {error}");
                None
            })
            .unwrap_or_default();
        chat.chat_history.revision = revision;
        chat.chat_epoch = chat.chat_epoch.wrapping_add(1);
    }
}

pub(super) fn adopt_project(editor: &mut Editor, session: &StudioSession) {
    if let Some(root) = session.project_root() {
        // Keep an archive already at a chosen destination intact.
        for (chat, modeling) in [(&mut editor.scene_chat, false), (&mut editor.model_chat, true)] {
            match scoped_history_path(root, modeling) {
                Ok(path) if path.exists() => {
                    editor.status =
                        "Chat history not moved: the destination already has an archive.".into();
                    continue;
                }
                Err(error) => {
                    editor.status = error;
                    continue;
                }
                _ => {}
            }
            chat.chat_history.root = Some(root.into());
            chat.chat_history.revision = chat.chat_history.revision.wrapping_add(1);
            if let Err(error) = chat.chat_history.save_scoped(modeling) {
                editor.status = format!("Could not save chat history: {error}");
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum TabAction {
    New,
    Open(u64),
    Close(u64),
    History,
    Search,
}

pub(super) fn tab_action(editor: &mut Editor, action: TabAction) {
    let modeling = editor.modeling.open;
    let chat = editor.chat_mut();
    let history = &mut chat.chat_history;
    let previous = history.active_id();
    match action {
        TabAction::New => history.create(),
        TabAction::Open(id) if history.item(id).is_some() => history.open(id),
        TabAction::Close(id) => {
            history.archive.tabs.retain(|tab| *tab != id);
            if previous == id {
                if let Some(next) = history.archive.tabs.last().copied() {
                    history.open(next);
                } else {
                    history.create();
                }
            }
        }
        TabAction::History | TabAction::Search => {
            history.picker = matches!(action, TabAction::Search) || !history.picker;
            history.revision = history.revision.wrapping_add(1);
            chat.chat_focus = false;
            return;
        }
        _ => return,
    }
    let next = history.active_id();
    if previous != next {
        history.item_mut(previous).draft = std::mem::take(&mut chat.command);
        chat.command = std::mem::take(&mut history.item_mut(next).draft);
        history.item_mut(previous).draft_references = std::mem::take(&mut chat.references);
        chat.references = std::mem::take(&mut history.item_mut(next).draft_references);
        chat.reference_job = None;
        chat.reference_error = None;
        chat.chat_focus = false;
        chat.chat_epoch = chat.chat_epoch.wrapping_add(1);
    }
    if modeling {
        persist_model_chat(chat);
    } else {
        persist(editor);
    }
}

pub(super) fn history_input(
    editor: &mut Editor,
    event: &bevy::input::keyboard::KeyboardInput,
    shortcut: bool,
    paste: Option<String>,
) -> bool {
    use bevy::input::keyboard::Key;
    let history = &mut editor.chat_mut().chat_history;
    if !history.picker {
        return false;
    }
    match &event.logical_key {
        Key::Escape => history.picker = false,
        Key::Enter => {
            let id = history.matches().next().map(|item| item.id);
            if let Some(id) = id {
                tab_action(editor, TabAction::Open(id));
            }
            return true;
        }
        Key::Backspace => {
            if shortcut {
                history.query.clear();
            } else {
                history.query.pop();
            }
        }
        _ => {
            if let Some(text) = paste.as_deref().or_else(|| match &event.logical_key {
                Key::Character(text) if !shortcut => Some(text.as_str()),
                Key::Space if !shortcut => Some(" "),
                _ => None,
            }) {
                history
                    .query
                    .extend(text.chars().filter(|c| !c.is_control()));
            }
        }
    }
    history.revision = history.revision.wrapping_add(1);
    true
}

pub(super) fn history_open(editor: &Editor) -> bool {
    editor.chat().chat_history.picker
}

#[derive(Resource)]
pub(super) struct Style {
    pub(super) palette: Palette,
    font: Handle<Font>,
}

// The roles used here are a subset of Mage's native UI palette.
macro_rules! palette {
    ($($role:ident: $dark:expr, $light:expr;)*) => {
        pub(super) struct Palette { $(pub(super) $role: u32,)* }
        impl Palette {
            const DARK: Self = Self { $($role: $dark,)* };
            const LIGHT: Self = Self { $($role: $light,)* };

            fn custom(table: &toml::Table) -> Option<Self> {
                let mut palette = match table.get("base").and_then(toml::Value::as_str) {
                    None | Some("dark") => Self::DARK,
                    Some("light") => Self::LIGHT,
                    _ => return None,
                };
                $(if let Some(value) = table.get(stringify!($role)) {
                    palette.$role =
                        u32::from_str_radix(value.as_str()?.trim_start_matches('#'), 16).ok()?;
                })*
                Some(palette)
            }
        }
    };
}

palette! {
    bg:          0x15121E, 0xCFC8E4;
    raised:      0x1F182C, 0xD8D2EA;
    raised_high: 0x2B243D, 0xE8E4F4;
    prompt_bg:   0x2B243D, 0xE8E4F4;
    text:        0xE8E6F2, 0x2D2242;
    muted:       0xA29EC0, 0x6D58AF;
    border:      0x312A43, 0xD0C9E6;
    primary:     0xC4A9FF, 0x4F3795;
    secondary:   0x9ED3FF, 0x1F5F99;
    selected_bg: 0x4C3F73, 0xD7D2EF;
    error:       0xFF6B6B, 0xB51A17;
    chip:        0x623DA6, 0x422B7A;
    on_chip:     0xE8E6F2, 0xE8E6F2;
    md_heading:  0xC4A9FF, 0x4F3795;
    md_code:     0xA4F0C1, 0x24753A;
    md_strong:   0xFFCF8E, 0x996100;
    md_emphasis: 0xBCA8FF, 0x6D58AF;
    md_link:     0x9ED3FF, 0x1F5F99;
    md_list:     0x957FD1, 0x6D58AF;
}

pub(super) fn color(rgb: u32) -> Color {
    Color::srgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn table(path: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

fn setting(table: &toml::Table, key: &str) -> Option<String> {
    table.get(key)?.as_str().map(str::to_owned)
}

fn mage_state(dir: &Path) -> Option<serde_json::Value> {
    // Query only the appearance state, without creating or updating Mage's database.
    let db = rusqlite::Connection::open_with_flags(
        dir.join("mage.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let state: String = db
        .query_row("SELECT value FROM kv WHERE key = 'state'", [], |row| {
            row.get(0)
        })
        .ok()?;
    serde_json::from_str(&state).ok()
}

pub(super) fn load_style(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    let config = std::env::var_os("MAGE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::config_dir().map(|dir| dir.join("mage")));
    let profile = std::env::var("MAGE_PROFILE").ok().and_then(|name| {
        let name = name.trim();
        (!name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)))
        .then(|| name.to_owned())
    });
    let profile_config = config
        .as_ref()
        .zip(profile.as_ref())
        .and_then(|(dir, name)| table(&dir.join("profiles").join(format!("{name}.toml"))));
    let mut data = std::env::var_os("MAGE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("mage")
        });
    if let Some(profile) = profile {
        let shared = profile_config
            .as_ref()
            .and_then(|config| config.get("shared_data"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(false);
        if !shared {
            data = data.join("profiles").join(profile);
        }
    }
    let state = mage_state(&data).unwrap_or_default();
    let name = std::env::var("MAGE_THEME")
        .ok()
        .or_else(|| state["theme"].as_str().map(str::to_owned))
        .or_else(|| {
            profile_config
                .as_ref()
                .and_then(|profile| setting(profile, "theme"))
        })
        .or_else(|| setting(&table(&config.as_ref()?.join("config.toml"))?, "theme"));
    let palette = match name.as_deref() {
        Some("light") => Palette::LIGHT,
        Some(name) if name != "dark" && !name.contains(['/', '\\']) => config
            .and_then(|dir| table(&dir.join("themes").join(format!("{name}.toml"))))
            .and_then(|table| Palette::custom(&table))
            .unwrap_or(Palette::DARK),
        _ => Palette::DARK,
    };
    let preferred = std::env::var("MAGE_FONT").ok();
    let font = studio_font(preferred.as_deref().or_else(|| state["font"].as_str()))
        .map(|font| fonts.add(font))
        .unwrap_or_default();
    commands.insert_resource(Style { palette, font });
}

fn studio_font(preferred: Option<&str>) -> Option<Font> {
    use fontdb::{Database, Family, Query};

    let mut db = Database::new();
    db.load_system_fonts();
    let candidates = [
        "Inter",
        "Segoe UI",
        "Fira Sans",
        "Noto Sans",
        "DejaVu Sans",
        "Arial",
        "Liberation Sans",
    ];
    for family in preferred
        .into_iter()
        .chain(candidates)
        .map(Family::Name)
        .chain([Family::SansSerif])
    {
        if let Some(id) = db.query(&Query {
            families: &[family],
            ..default()
        }) {
            if let Some(font) = db
                .with_face_data(id, |bytes, index| {
                    // Bevy's Font uses the first face in a collection.
                    (index == 0).then(|| Font::from_bytes(bytes.to_vec()))
                })
                .flatten()
            {
                return Some(font);
            }
        }
    }
    None
}

#[derive(Component, Clone, Copy)]
pub(super) enum ButtonStyle {
    Composer,
    Accent,
    Secondary,
    Tab,
    ActiveTab,
}

impl Style {
    pub(super) fn surface(&self) -> Color {
        color(self.palette.bg)
    }

    pub(super) fn raised(&self) -> Color {
        color(self.palette.raised)
    }

    pub(super) fn canvas(&self) -> Color {
        color(self.palette.prompt_bg)
    }

    pub(super) fn heading(&self, value: &str, size: f32) -> impl Bundle {
        self.text(value, size, self.palette.md_heading)
    }

    pub(super) fn body(&self, value: &str, size: f32) -> impl Bundle {
        self.text(value, size, self.palette.text)
    }

    pub(super) fn quiet(&self, value: &str, size: f32) -> impl Bundle {
        self.text(value, size, self.palette.muted)
    }

    pub(super) fn button_color(&self, button: ButtonStyle, interaction: Interaction) -> Color {
        let p = &self.palette;
        color(match (button, interaction) {
            (_, Interaction::Pressed) => p.selected_bg,
            (ButtonStyle::Accent, Interaction::Hovered) => p.selected_bg,
            (_, Interaction::Hovered) => p.raised_high,
            (ButtonStyle::Composer, Interaction::None) => p.prompt_bg,
            (ButtonStyle::Accent, Interaction::None) => p.chip,
            (ButtonStyle::Secondary, Interaction::None) => p.raised,
            (ButtonStyle::Tab, Interaction::None) => p.bg,
            (ButtonStyle::ActiveTab, Interaction::None) => p.selected_bg,
        })
    }

    pub(super) fn text(
        &self,
        value: impl Into<String>,
        size: f32,
        rgb: u32,
    ) -> (Text, TextFont, TextColor, Node) {
        (
            Text::new(value),
            TextFont {
                font: self.font.clone().into(),
                font_size: size.into(),
                ..default()
            },
            TextColor(color(rgb)),
            Node {
                max_width: Val::Percent(100.0),
                ..default()
            },
        )
    }

    fn label(
        &self,
        value: impl Into<String>,
        size: f32,
        rgb: u32,
    ) -> (Text, TextFont, TextColor, Node) {
        let (text, font, color, node) = self.text(value, size, rgb);
        (
            text,
            font.with_font_weight(FontWeight::SEMIBOLD),
            color,
            node,
        )
    }

    pub(super) fn scene_colors(&self) -> (Color, Color, Color) {
        (
            color(self.palette.primary),
            color(self.palette.md_strong),
            color(self.palette.selected_bg),
        )
    }

    pub(super) fn button(
        &self,
        parent: &mut ChildSpawnerCommands,
        label: &str,
        action: Action,
        kind: ButtonStyle,
    ) {
        let tab = matches!(kind, ButtonStyle::Tab | ButtonStyle::ActiveTab);
        let active = matches!(kind, ButtonStyle::ActiveTab);
        parent
            .spawn((
                Interaction::None,
                FocusPolicy::Block,
                action,
                kind,
                Node {
                    padding: UiRect::axes(Val::Px(9.0), Val::Px(5.0)),
                    min_height: Val::Px(28.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border: if tab {
                        UiRect::bottom(Val::Px(2.0))
                    } else {
                        UiRect::all(Val::Px(1.0))
                    },
                    border_radius: BorderRadius::all(Val::Px(if tab { 2.0 } else { 6.0 })),
                    ..default()
                },
                BackgroundColor(self.button_color(kind, Interaction::None)),
                BorderColor::all(color(if active {
                    self.palette.primary
                } else {
                    self.palette.border
                })),
            ))
            .with_children(|parent| {
                let rgb = match kind {
                    ButtonStyle::Accent => self.palette.on_chip,
                    ButtonStyle::Tab => self.palette.muted,
                    _ => self.palette.text,
                };
                parent.spawn(self.label(label, 13.0, rgb));
            });
    }
}

#[derive(Component)]
pub(super) struct Transcript;

#[derive(Component)]
pub(super) struct TabBar;

#[derive(Component)]
pub(super) struct Scrollback {
    follows_tail: bool,
    drag_anchor: Option<f32>,
    chat_epoch: (u64, bool),
}

impl Scrollback {
    pub(super) fn jump(&mut self, position: &mut ScrollPosition, to_end: bool) {
        self.follows_tail = to_end;
        self.drag_anchor = None;
        if !to_end {
            position.0.y = 0.0;
        }
    }
}

#[derive(Component)]
pub(super) struct ScrollTrack;

#[derive(Component)]
pub(super) struct ScrollThumb;

#[derive(Component)]
pub(super) struct ProposalScroll;

#[derive(Component)]
pub(super) struct Review;

#[derive(Component)]
pub(super) struct ActivityIndicator;

#[derive(Component)]
pub(super) struct ActivityDot(usize);

#[derive(Component)]
pub(super) struct ChatOverlay;

#[derive(Component)]
pub(super) struct ReferenceReadout;

#[derive(Component)]
pub(super) struct ClearReferenceButton;

#[derive(Component)]
pub(super) struct StatusFooter;

const CHAT_INITIAL_HEIGHT: f32 = 320.0;

fn chat_height(height: f32, available: f32) -> f32 {
    let max = available.max(0.0);
    height.clamp(164.0_f32.min(max), max)
}

fn over_resize_border(relative: &RelativeCursorPosition, height: f32) -> bool {
    // Bevy's normalized coordinates start at -0.5 at the top edge.
    relative.cursor_over()
        && relative
            .normalized
            .is_some_and(|point| (0.0..=6.0).contains(&((point.y + 0.5) * height)))
}

pub(super) fn resize_panel(
    mut commands: Commands,
    editor: Res<Editor>,
    settings: Res<super::settings::SettingsView>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<(Entity, &Window, Option<&CursorIcon>), With<PrimaryWindow>>,
    mut panel: Single<
        (&ChildOf, &mut Node, &RelativeCursorPosition, &ComputedNode),
        With<ChatOverlay>,
    >,
    bounds: Query<&ComputedNode>,
    mut state: Local<(Option<f32>, Option<(f32, f32)>)>,
) {
    let (entity, window, icon) = *window;
    let (parent, node, relative, computed) = &mut *panel;
    let available = bounds
        .get(parent.parent())
        .map(|n| (n.size().y - 24.0 / n.inverse_scale_factor()) * n.inverse_scale_factor())
        .unwrap_or(window.height());
    let current = state.0.unwrap_or(CHAT_INITIAL_HEIGHT);
    let enabled = editor.chat().chat_open && !settings.is_open() && window.focused;
    let cursor = window.cursor_position();
    let hovered = enabled
        && cursor.is_some()
        && over_resize_border(
            relative,
            computed.size().y * computed.inverse_scale_factor(),
        );
    if !enabled || !mouse.pressed(MouseButton::Left) {
        state.1 = None;
    } else if let Some(cursor) = cursor {
        if hovered && mouse.just_pressed(MouseButton::Left) {
            state.1 = Some((cursor.y, chat_height(current, available)));
        }
        if let Some((start, height)) = state.1 {
            state.0 = Some(chat_height(height + start - cursor.y, available));
        }
    }
    let height = Val::Px(chat_height(
        state.0.unwrap_or(CHAT_INITIAL_HEIGHT),
        available,
    ));
    if node.height != height {
        node.height = height;
    }
    let has_cursor = matches!(icon, Some(CursorIcon::System(SystemCursorIcon::NsResize)));
    if hovered && !has_cursor {
        commands
            .entity(entity)
            .insert(CursorIcon::System(SystemCursorIcon::NsResize));
    } else if !hovered && has_cursor {
        commands.entity(entity).insert(CursorIcon::default());
    }
}

#[derive(Component)]
pub(super) struct ChatLauncher;

#[derive(Component, PartialEq, Eq)]
pub(super) enum Mount {
    Scene,
    Modeling,
}

#[derive(Component)]
pub(super) struct OverlayRoot;

#[derive(Component)]
pub(super) struct ChatHeading;

pub(super) fn move_overlay(
    mut commands: Commands,
    editor: Res<Editor>,
    mounts: Query<(Entity, &Mount)>,
    overlay: Single<(Entity, &ChildOf), With<OverlayRoot>>,
    mut heading: Single<&mut Text, With<ChatHeading>>,
) {
    let (entity, parent) = *overlay;
    let modeling = editor.modeling.open;
    let mount = if modeling { Mount::Modeling } else { Mount::Scene };
    if let Some((target, _)) = mounts.iter().find(|(_, candidate)| **candidate == mount) {
        if parent.parent() != target {
            commands.entity(entity).insert(ChildOf(target));
        }
    }
    let title = if modeling { "MODELING CHAT" } else { "SCENE CHAT" };
    if heading.0 != title {
        heading.0 = title.into();
    }
}

pub(super) fn build(root: &mut ChildSpawnerCommands, style: &Style, open: bool) {
    root.spawn((
        OverlayRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::ZERO,
            right: Val::ZERO,
            top: Val::ZERO,
            bottom: Val::ZERO,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::End,
            padding: UiRect::all(Val::Px(12.0)),
            ..default()
        },
        FocusPolicy::Pass,
    ))
    .with_children(|overlay| {
        build_panel(overlay, style, open);
        overlay
            .spawn((
                ChatLauncher,
                PointerOverlay,
                RelativeCursorPosition::default(),
                visibility(!open),
                Name::new("Open chat"),
                Interaction::None,
                FocusPolicy::Block,
                Action::OpenChat,
                ButtonStyle::Secondary,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(12.0),
                    bottom: Val::Px(12.0),
                    width: Val::Px(36.0),
                    height: Val::Px(32.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    ..default()
                },
                BackgroundColor(style.raised()),
                BorderColor::all(color(style.palette.border)),
            ))
            .with_children(|icon| {
                let ink = color(style.palette.primary);
                // Draw the bubble with nodes so the icon works with any theme font.
                icon.spawn((
                    Node {
                        width: Val::Px(20.0),
                        height: Val::Px(14.0),
                        bottom: Val::Px(2.0),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        column_gap: Val::Px(2.0),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    BackgroundColor(ink),
                ))
                .with_children(|bubble| {
                    for _ in 0..3 {
                        bubble.spawn((
                            Node {
                                width: Val::Px(2.0),
                                height: Val::Px(2.0),
                                border_radius: BorderRadius::MAX,
                                ..default()
                            },
                            BackgroundColor(style.raised()),
                        ));
                    }
                    bubble.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            bottom: Val::Px(-3.0),
                            left: Val::Px(4.0),
                            width: Val::Px(4.0),
                            height: Val::Px(4.0),
                            ..default()
                        },
                        BackgroundColor(ink),
                    ));
                });
            });
    });
}

pub(super) fn visibility(show: bool) -> Visibility {
    if show {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    }
}

pub(super) fn dismiss_on_click_away(
    clicks: Res<ButtonInput<MouseButton>>,
    preferences: Res<InteractionPreferences>,
    chat: Query<&RelativeCursorPosition, With<ChatOverlay>>,
    mut editor: ResMut<Editor>,
) {
    if editor.chat().chat_open
        && preferences.dismiss_chat_on_click_away
        && clicks.just_pressed(MouseButton::Left)
        && chat.single().is_ok_and(|cursor| !cursor.cursor_over())
    {
        // Observe the click without consuming it from buttons or viewport picking.
        dismiss(&mut editor);
    }
}

pub(super) fn dismiss(editor: &mut Editor) {
    editor.chat_mut().chat_open = false;
    editor.chat_mut().chat_focus = false;
}

pub(super) fn sync_visibility(
    editor: Res<Editor>,
    mut chat: Query<&mut Visibility, With<ChatOverlay>>,
    mut launcher: Query<&mut Visibility, (With<ChatLauncher>, Without<ChatOverlay>)>,
) {
    for mut current in &mut chat {
        current.set_if_neq(visibility(editor.chat().chat_open));
    }
    for mut current in &mut launcher {
        current.set_if_neq(visibility(!editor.chat().chat_open));
    }
}

fn build_panel(root: &mut ChildSpawnerCommands, style: &Style, open: bool) {
    let p = &style.palette;
    root.spawn((
        ChatOverlay,
        PointerOverlay,
        RelativeCursorPosition::default(),
        visibility(open),
        FocusPolicy::Block,
        BackgroundColor(style.raised()),
        BorderColor::all(color(p.border)),
        Node {
            width: Val::Percent(100.0),
            max_width: Val::Px(700.0),
            height: Val::Px(CHAT_INITIAL_HEIGHT),
            max_height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(10.0),
            padding: UiRect::all(Val::Px(12.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(6.0)),
            overflow: Overflow::clip(),
            ..default()
        },
    ))
    .with_children(|panel| {
        panel
            .spawn(Node {
                min_height: Val::Px(36.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|heading| {
                heading
                    .spawn(Node {
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(8.0),
                        ..default()
                    })
                    .with_children(|title| {
                        title.spawn(style.label("MAGE", 14.0, p.primary));
                        title.spawn((ChatHeading, style.text("SCENE CHAT", 11.0, p.muted)));
                    });
                heading
                    .spawn(Node {
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::FlexEnd,
                        column_gap: Val::Px(5.0),
                        flex_wrap: FlexWrap::Wrap,
                        ..default()
                    })
                    .with_children(|actions| {
                        for (label, action) in [
                            ("+ New", TabAction::New),
                            ("History", TabAction::History),
                            ("Search", TabAction::Search),
                        ] {
                            style.button(
                                actions,
                                label,
                                Action::ChatTab(action),
                                ButtonStyle::Secondary,
                            );
                        }
                    });
            });
        panel.spawn((
            TabBar,
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                ..default()
            },
        ));
        panel
            .spawn(Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(30.0),
                // Keep line wrapping independent of scrollbar visibility.
                padding: UiRect::right(Val::Px(11.0)),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_width: Val::Px(0.0),
                        flex_direction: FlexDirection::Column,
                        overflow: Overflow::scroll_y(),
                        ..default()
                    },
                    RelativeCursorPosition::default(),
                    ScrollPosition::default(),
                    Scrollback {
                        follows_tail: true,
                        drag_anchor: None,
                        chat_epoch: (0, false),
                    },
                ))
                .with_children(|scroll| {
                    scroll
                        .spawn((
                            Transcript,
                            Node {
                                width: Val::Percent(100.0),
                                flex_shrink: 0.0,
                                flex_direction: FlexDirection::Column,
                                row_gap: Val::Px(12.0),
                                padding: UiRect::vertical(Val::Px(4.0)),
                                ..default()
                            },
                        ))
                        .with_children(|log| {
                            log.spawn(style.text(
                                "Ask about the scene or request edits.",
                                14.0,
                                p.muted,
                            ));
                        });
                });
                row.spawn((
                    ScrollTrack,
                    RelativeCursorPosition::default(),
                    Visibility::Hidden,
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::ZERO,
                        right: Val::ZERO,
                        bottom: Val::ZERO,
                        width: Val::Px(6.0),
                        border_radius: BorderRadius::all(Val::Px(3.0)),
                        ..default()
                    },
                    BackgroundColor(color(p.raised)),
                ))
                .with_children(|track| {
                    track.spawn((
                        ScrollThumb,
                        Node {
                            position_type: PositionType::Absolute,
                            width: Val::Percent(100.0),
                            border_radius: BorderRadius::all(Val::Px(3.0)),
                            ..default()
                        },
                        BackgroundColor(color(p.muted)),
                    ));
                });
            });
        panel
            .spawn((
                Review,
                Node {
                    display: Display::None,
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(4.0)),
                    row_gap: Val::Px(6.0),
                    border: UiRect::all(Val::Px(1.0)),
                    max_height: Val::Percent(40.0),
                    border_radius: BorderRadius::all(Val::Px(6.0)),
                    ..default()
                },
                BackgroundColor(color(p.raised)),
                BorderColor::all(color(p.border)),
            ))
            .with_children(|review| {
                review.spawn(style.text("Proposal", 14.0, p.primary));
                review
                    .spawn((
                        ProposalScroll,
                        RelativeCursorPosition::default(),
                        ScrollPosition::default(),
                        Node {
                            min_height: Val::Px(0.0),
                            overflow: Overflow::scroll_y(),
                            ..default()
                        },
                    ))
                    .with_children(|body| {
                        body.spawn((style.text("", 13.0, p.text), Readout::Proposal));
                    });
                review.spawn(super::row()).with_children(|row| {
                    style.button(row, "Apply", Action::Apply, ButtonStyle::Accent);
                    style.button(row, "Discard", Action::Reject, ButtonStyle::Secondary);
                });
            });
        panel
            .spawn((
                StatusFooter,
                Node {
                    display: Display::None,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(8.0),
                    ..default()
                },
            ))
            .with_children(|footer| {
                footer.spawn(style.text("Working on it", 12.0, p.muted));
                style.button(
                    footer,
                    "Cancel",
                    Action::CancelAuthor,
                    ButtonStyle::Secondary,
                );
                footer
                    .spawn((
                        ActivityIndicator,
                        Node {
                            display: Display::None,
                            column_gap: Val::Px(3.0),
                            ..default()
                        },
                    ))
                    .with_children(|indicator| {
                        for index in 0..3 {
                            indicator.spawn((
                                ActivityDot(index),
                                Node {
                                    width: Val::Px(5.0),
                                    height: Val::Px(5.0),
                                    border_radius: BorderRadius::MAX,
                                    ..default()
                                },
                                BackgroundColor(color(p.primary)),
                            ));
                        }
                    });
            });
        panel
            .spawn(composer_frame(style))
            .with_children(|composer| {
                composer.spawn(super::row()).with_children(|row| {
                    style.button(row, "↑", Action::AttachReferences, ButtonStyle::Secondary);
                    row.spawn((
                        Interaction::None,
                        FocusPolicy::Block,
                        Action::Compose,
                        ButtonStyle::Composer,
                        composer_input(),
                        BackgroundColor(color(p.prompt_bg)),
                    ))
                    .with_children(|field| {
                        // Bevy only measures text on leaf nodes. Put the
                        // caret and selection beside the text in this wrapper.
                        field
                            .spawn(Node {
                                flex_grow: 1.0,
                                min_width: Val::ZERO,
                                flex_direction: FlexDirection::Column,
                                ..default()
                            })
                            .with_children(|layer| {
                                layer.spawn((
                                    style.text("", 14.0, p.text),
                                    Readout::Input,
                                    super::composer::Field,
                                ));
                            });
                    });
                    row.spawn(Node {
                        align_self: AlignSelf::Center,
                        flex_shrink: 0.0,
                        ..default()
                    })
                    .with_children(|send| {
                        style.button(send, "Send", Action::Author, ButtonStyle::Accent);
                    });
                });
                composer.spawn(super::row()).with_children(|row| {
                    row.spawn((style.text("", 11.0, p.muted), ReferenceReadout))
                        .insert(Node {
                            flex_grow: 1.0,
                            min_width: Val::ZERO,
                            ..default()
                        });
                    row.spawn((ClearReferenceButton, Node::default()))
                        .with_children(|clear| {
                            style.button(
                                clear,
                                "Clear images",
                                Action::ClearReferences,
                                ButtonStyle::Secondary,
                            );
                        });
                });
                composer.spawn(style.text(
                    "Enter to send  ·  Shift+Enter for a new line",
                    11.0,
                    p.muted,
                ));
            });
    });
}

pub(super) fn composer_frame(style: &Style) -> (Node, BackgroundColor, BorderColor) {
    (
        Node {
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(8.0)),
            row_gap: Val::Px(6.0),
            border: UiRect::left(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(color(style.palette.bg)),
        BorderColor::all(color(style.palette.primary)),
    )
}

pub(super) fn composer_input() -> Node {
    Node {
        flex_grow: 1.0,
        min_width: Val::ZERO,
        min_height: Val::Px(38.0),
        max_height: Val::Px(120.0),
        align_items: AlignItems::Center,
        overflow: Overflow::clip(),
        padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
        ..default()
    }
}

pub(super) fn sync_references(
    editor: Res<Editor>,
    mut readout: Query<&mut Text, With<ReferenceReadout>>,
    mut clear: Query<&mut Node, With<ClearReferenceButton>>,
) {
    let chat = editor.chat();
    let names = reference_names(chat.references.iter().map(|image| image.name.as_str()));
    let mut label = if chat.reference_job.is_some() {
        "Loading reference images…".to_owned()
    } else if names.is_empty() {
        "Drop reference images here or click ↑ to upload.".to_owned()
    } else {
        format!("{names} · Kept for follow-ups in this chat until cleared.")
    };
    if let Some(error) = &chat.reference_error {
        label.push('\n');
        label.push_str(error);
    }
    for mut text in &mut readout {
        if text.0 != label {
            text.0.clone_from(&label);
        }
    }
    for mut node in &mut clear {
        let display = if chat.references.is_empty() && chat.reference_job.is_none() {
            Display::None
        } else {
            Display::Flex
        };
        if node.display != display {
            node.display = display;
        }
    }
}

fn reference_names<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let names = names
        .into_iter()
        .map(|name| {
            let mut chars = name.chars().filter(|c| !c.is_control());
            let mut short: String = chars.by_ref().take(27).collect();
            if chars.next().is_some() {
                short.push('…');
            }
            short
        })
        .collect::<Vec<_>>();
    if names.is_empty() {
        String::new()
    } else {
        format!("References: {}", names.join(", "))
    }
}

#[derive(Default)]
pub(super) struct Rendered {
    identity: Option<(Entity, u64, bool)>,
    count: usize,
    reply: Option<Entity>,
    reply_visible: bool,
    latest: Option<Entity>,
    captures: Option<Entity>,
    capture_count: usize,
    text: String,
    error: Option<String>,
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct TabReadout {
    active: u64,
    tabs: Vec<(u64, String)>,
    picker: Option<(String, Vec<(u64, String)>)>,
}

pub(super) fn refresh_tabs(
    mut commands: Commands,
    editor: Res<Editor>,
    style: Res<Style>,
    bar: Single<Entity, With<TabBar>>,
    mut previous: Local<Option<(Entity, TabReadout)>>,
) {
    let history = &editor.chat().chat_history;
    if !editor.is_changed() && previous.as_ref().is_some_and(|(entity, _)| *entity == *bar) {
        return;
    }
    let readout = TabReadout {
        active: history.active_id(),
        tabs: history
            .archive
            .tabs
            .iter()
            .filter_map(|id| history.item(*id).map(|item| (*id, item.title())))
            .collect(),
        picker: history.picker.then(|| {
            (
                history.query.clone(),
                history
                    .matches()
                    .map(|item| (item.id, item.title()))
                    .collect(),
            )
        }),
    };
    if previous
        .as_ref()
        .is_some_and(|(entity, old)| *entity == *bar && *old == readout)
    {
        return;
    }
    commands
        .entity(*bar)
        .despawn_children()
        .with_children(|bar| {
            bar.spawn(Node {
                flex_wrap: FlexWrap::Wrap,
                ..super::row()
            })
            .with_children(|row| {
                for (id, title) in &readout.tabs {
                    row.spawn(super::row()).with_children(|tab| {
                        style.button(
                            tab,
                            title,
                            Action::ChatTab(TabAction::Open(*id)),
                            if *id == readout.active {
                                ButtonStyle::ActiveTab
                            } else {
                                ButtonStyle::Tab
                            },
                        );
                        style.button(
                            tab,
                            "×",
                            Action::ChatTab(TabAction::Close(*id)),
                            if *id == readout.active {
                                ButtonStyle::ActiveTab
                            } else {
                                ButtonStyle::Tab
                            },
                        );
                    });
                }
            });
            if let Some((query, matches)) = &readout.picker {
                bar.spawn(style.text(
                    &if query.is_empty() {
                        "Chat history · Type to search".into()
                    } else {
                        format!("Search: {query}")
                    },
                    12.0,
                    style.palette.text,
                ));
                if matches.is_empty() {
                    bar.spawn(style.text("No matching conversations", 12.0, style.palette.muted));
                }
                bar.spawn(Node {
                    flex_wrap: FlexWrap::Wrap,
                    ..super::row()
                })
                .with_children(|row| {
                    for (id, title) in matches {
                        style.button(
                            row,
                            title,
                            Action::ChatTab(TabAction::Open(*id)),
                            ButtonStyle::Secondary,
                        );
                    }
                });
            }
        });
    *previous = Some((*bar, readout));
}

pub(super) fn animate_activity(
    editor: Res<Editor>,
    style: Res<Style>,
    time: Res<Time<Real>>,
    mut indicator: Single<&mut Node, (With<ActivityIndicator>, Without<StatusFooter>)>,
    mut footer: Single<&mut Node, (With<StatusFooter>, Without<ActivityIndicator>)>,
    mut dots: Query<(&ActivityDot, &mut BackgroundColor)>,
) {
    let active = (!editor.modeling.open && editor.author_job.is_some())
        || (editor.modeling.open && super::modeling::chat_running(&editor))
        || editor
            .chat()
            .chat_history
            .turns()
            .last()
            .is_some_and(|turn| turn.streaming);
    let footer_display = if active { Display::Flex } else { Display::None };
    if footer.display != footer_display {
        footer.display = footer_display;
    }
    let display = if active { Display::Flex } else { Display::None };
    if indicator.display != display {
        indicator.display = display;
    }
    if active {
        let phase = (time.elapsed().as_millis() / 160 % 3) as usize;
        for (dot, mut background) in &mut dots {
            let tint = if dot.0 == phase {
                style.palette.primary
            } else {
                style.palette.muted
            };
            let tint = BackgroundColor(color(tint));
            if *background != tint {
                *background = tint;
            }
        }
    }
}

pub(super) fn refresh(
    mut commands: Commands,
    editor: Res<Editor>,
    style: Res<Style>,
    transcript: Single<Entity, With<Transcript>>,
    mut review: Single<&mut Node, With<Review>>,
    mut rendered: Local<Rendered>,
) {
    let display = if !editor.modeling.open && editor.has_visible_proposal() {
        Display::Flex
    } else {
        Display::None
    };
    if review.display != display {
        review.display = display;
    }
    let identity = Some((*transcript, editor.chat().chat_epoch, editor.modeling.open));
    if rendered.identity != identity {
        commands.entity(*transcript).despawn_children();
        *rendered = Rendered {
            identity,
            ..default()
        };
    }
    let turns = editor.chat().chat_history.turns();
    for (index, turn) in turns
        .iter()
        .enumerate()
        .skip(rendered.count.min(turns.len().saturating_sub(1)))
    {
        let new_turn = index >= rendered.count;
        render_turn(
            &mut commands,
            *transcript,
            &style,
            &mut rendered,
            turn,
            new_turn,
        );
    }
}

fn render_turn(
    commands: &mut Commands,
    transcript: Entity,
    style: &Style,
    rendered: &mut Rendered,
    turn: &author::Turn,
    new_turn: bool,
) {
    let text = reply_text(turn, turn.streaming);
    let reply_visible = !text.is_empty() || turn.error.is_some() || !turn.screenshots.is_empty();
    let p = &style.palette;
    if new_turn {
        commands.entity(transcript).with_children(|log| {
            bubble(
                log,
                &style,
                "You",
                p.secondary,
                p.prompt_bg,
                true,
                |parent| {
                    parent.spawn(style.text(&turn.prompt, 14.0, p.text));
                    if !turn.references.is_empty() {
                        parent.spawn(style.text(
                            &reference_names(turn.references.iter().map(String::as_str)),
                            11.0,
                            p.muted,
                        ));
                    }
                },
            );
            let reply = bubble(log, &style, "MAGE", p.primary, p.bg, false, |parent| {
                rendered.captures = Some(
                    parent
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            display: Display::None,
                            row_gap: Val::Px(6.0),
                            ..default()
                        })
                        .id(),
                );
                let mut body = parent.spawn(style.text("", 14.0, p.text));
                body.with_children(|spans| {
                    reply_spans(spans, &style, &text, turn.error.as_deref())
                });
                rendered.latest = Some(body.id());
            });
            rendered.reply = Some(reply);
        });
        rendered.count += 1;
        rendered.capture_count = 0;
    } else if text != rendered.text || turn.error != rendered.error {
        if let Some(entity) = rendered.latest {
            commands
                .entity(entity)
                .despawn_children()
                .with_children(|spans| reply_spans(spans, &style, &text, turn.error.as_deref()));
        }
    }
    if new_turn || reply_visible != rendered.reply_visible {
        if let Some(reply) = rendered.reply {
            commands.entity(reply).insert(bubble_node(
                if reply_visible {
                    Display::Flex
                } else {
                    Display::None
                },
                false,
            ));
        }
        rendered.reply_visible = reply_visible;
    }
    if let Some(entity) = rendered
        .captures
        .filter(|_| rendered.capture_count < turn.screenshots.len())
    {
        if rendered.capture_count == 0 {
            commands.entity(entity).insert(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                ..default()
            });
        }
        commands.entity(entity).with_children(|captures| {
            for (index, (image, size)) in turn
                .screenshots
                .iter()
                .enumerate()
                .skip(rendered.capture_count)
            {
                captures.spawn(style.text(
                    &format!("Game screenshot {}", index + 1),
                    11.0,
                    p.muted,
                ));
                captures.spawn((
                    ImageNode::new(image.clone()),
                    Node {
                        width: Val::Px(128.0 * size.x as f32 / size.y as f32),
                        max_width: Val::Percent(100.0),
                        aspect_ratio: Some(size.x as f32 / size.y as f32),
                        ..default()
                    },
                ));
            }
        });
        rendered.capture_count = turn.screenshots.len();
    }
    rendered.text = text;
    rendered.error.clone_from(&turn.error);
}

fn reply_text(turn: &author::Turn, streaming: bool) -> String {
    author::visible_reply(&turn.reply, !streaming)
        .trim()
        .to_owned()
}

fn reply_spans(parent: &mut ChildSpawnerCommands, style: &Style, text: &str, error: Option<&str>) {
    let p = &style.palette;
    let mut span = |text: &str, rgb| {
        parent.spawn((
            TextSpan::new(text),
            TextFont {
                font: style.font.clone().into(),
                font_size: 14.0.into(),
                ..default()
            },
            TextColor(color(rgb)),
        ));
    };
    let mut heading = false;
    let mut code = false;
    let mut inline = Vec::new();
    let mut lists = Vec::new();
    let mut line_break = "";
    for event in Parser::new(text) {
        match event {
            MarkdownEvent::Start(Tag::Heading { .. }) => heading = true,
            MarkdownEvent::Start(Tag::CodeBlock(_)) => code = true,
            MarkdownEvent::Start(Tag::Emphasis) => inline.push(p.md_emphasis),
            MarkdownEvent::Start(Tag::Strong) => inline.push(p.md_strong),
            MarkdownEvent::Start(Tag::Link { .. }) => inline.push(p.md_link),
            MarkdownEvent::Start(Tag::List(first)) => lists.push(first),
            MarkdownEvent::Start(Tag::Item) => {
                span(line_break, p.text);
                line_break = "";
                if let Some(Some(number)) = lists.last_mut() {
                    span(&format!("{number}. "), p.md_list);
                    *number += 1;
                } else {
                    span("• ", p.md_list);
                }
            }
            MarkdownEvent::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Link) => {
                inline.pop();
            }
            MarkdownEvent::End(TagEnd::Heading(_)) => {
                heading = false;
                line_break = "\n\n";
            }
            MarkdownEvent::End(TagEnd::CodeBlock) => {
                code = false;
                line_break = "\n";
            }
            MarkdownEvent::End(TagEnd::List(_)) => {
                lists.pop();
                line_break = "\n\n";
            }
            MarkdownEvent::End(TagEnd::Item) => line_break = "\n",
            MarkdownEvent::End(TagEnd::Paragraph) => line_break = "\n\n",
            MarkdownEvent::SoftBreak => span(" ", p.text),
            MarkdownEvent::HardBreak => span("\n", p.text),
            MarkdownEvent::Rule => line_break = "\n\n",
            MarkdownEvent::Code(content) => {
                span(line_break, p.text);
                line_break = "";
                span(&content, p.md_code);
            }
            MarkdownEvent::Text(content)
            | MarkdownEvent::Html(content)
            | MarkdownEvent::InlineHtml(content) => {
                span(line_break, p.text);
                line_break = "";
                let rgb = if heading {
                    p.md_heading
                } else if code {
                    p.md_code
                } else {
                    inline.last().copied().unwrap_or(p.text)
                };
                span(&content, rgb);
            }
            _ => {}
        }
    }
    if let Some(error) = error {
        if !text.is_empty() {
            span("\n\n", p.text);
        }
        span(error, p.error);
    }
}

fn bubble(
    log: &mut ChildSpawnerCommands,
    style: &Style,
    title: &str,
    title_color: u32,
    background: u32,
    outgoing: bool,
    body: impl FnOnce(&mut ChildSpawnerCommands),
) -> Entity {
    log.spawn((
        bubble_node(Display::Flex, outgoing),
        BackgroundColor(color(background)),
        BorderColor::all(color(style.palette.border)),
    ))
    .with_children(|parent| {
        parent.spawn(style.label(title, 13.0, title_color));
        body(parent);
    })
    .id()
}

fn bubble_node(display: Display, outgoing: bool) -> Node {
    Node {
        display,
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(5.0),
        align_self: if outgoing {
            AlignSelf::FlexEnd
        } else {
            AlignSelf::FlexStart
        },
        max_width: Val::Percent(if outgoing { 82.0 } else { 94.0 }),
        padding: UiRect::axes(Val::Px(12.0), Val::Px(9.0)),
        border: UiRect::all(Val::Px(1.0)),
        border_radius: BorderRadius::all(Val::Px(12.0)),
        ..default()
    }
}

pub(super) fn scroll(
    mut wheel: MessageReader<MouseWheel>,
    primary: Single<Entity, With<bevy::window::PrimaryWindow>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut scrollback: Single<
        (
            &mut ScrollPosition,
            &ComputedNode,
            &RelativeCursorPosition,
            &mut Scrollback,
        ),
        Without<ProposalScroll>,
    >,
    mut proposal: Single<
        (
            &mut ScrollPosition,
            &ComputedNode,
            &RelativeCursorPosition,
            &Children,
        ),
        With<ProposalScroll>,
    >,
    transcript: Single<&ComputedNode, With<Transcript>>,
    nodes: Query<&ComputedNode>,
    mut track: Single<(&ComputedNode, &RelativeCursorPosition, &mut Visibility), With<ScrollTrack>>,
    mut thumb: Single<&mut Node, With<ScrollThumb>>,
    editor: Res<Editor>,
) {
    let (position, viewport, cursor, state) = &mut *scrollback;
    let epoch = (editor.chat().chat_epoch, editor.modeling.open);
    if state.chat_epoch != epoch {
        **position = default();
        state.jump(position, true);
        state.chat_epoch = epoch;
    }
    if !editor.chat().chat_open {
        wheel.clear();
        state.drag_anchor = None;
        return;
    }
    let max =
        ((transcript.size().y - viewport.size().y) * viewport.inverse_scale_factor()).max(0.0);
    let movement: f32 = wheel
        .read()
        .filter(|event| event.window == *primary)
        .map(|event| {
            event.y
                * if event.unit == MouseScrollUnit::Line {
                    32.0
                } else {
                    1.0
                }
        })
        .sum();
    let (proposal_position, viewport, pointer, children) = &mut *proposal;
    if let Ok(content) = nodes.get(children[0]) {
        let max =
            ((content.size().y - viewport.size().y) * viewport.inverse_scale_factor()).max(0.0);
        let delta = if pointer.cursor_over() { movement } else { 0.0 };
        let next = (proposal_position.0.y - delta).clamp(0.0, max);
        if next != proposal_position.0.y {
            proposal_position.0.y = next;
        }
    }
    let (track_node, pointer, visibility) = &mut *track;
    let overflowing = max > 0.0;
    visibility.set_if_neq(if overflowing {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    });
    let track_height = track_node.size().y * track_node.inverse_scale_factor();
    let handle = scroll_handle(track_height, max);
    let travel = (track_height - handle).max(0.0);
    let top = if max > 0.0 {
        travel * (position.0.y / max).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pointer_y = pointer.normalized.map(|point| point.y * track_height);
    if !mouse.pressed(MouseButton::Left) || travel == 0.0 {
        state.drag_anchor = None;
    } else if mouse.just_pressed(MouseButton::Left) && pointer.cursor_over() {
        if let Some(y) = pointer_y {
            let hit = y - top;
            state.drag_anchor = Some(if (0.0..=handle).contains(&hit) {
                hit
            } else {
                handle / 2.0
            });
        }
    }
    let delta = if cursor.cursor_over() || (overflowing && pointer.cursor_over()) {
        movement
    } else {
        0.0
    };
    let next = if let Some((anchor, y)) = state.drag_anchor.zip(pointer_y) {
        let next = ((y - anchor) / travel).clamp(0.0, 1.0) * max;
        state.follows_tail = next >= max - 1.0;
        next
    } else if delta != 0.0 && max > 0.0 {
        let next = (position.0.y - delta).clamp(0.0, max);
        state.follows_tail = next >= max - 1.0;
        next
    } else if state.follows_tail {
        max
    } else {
        position.0.y.min(max)
    };
    if next != position.0.y {
        position.0.y = next;
    }
    let height = Val::Px(handle);
    let top = Val::Px(if max > 0.0 { travel * next / max } else { 0.0 });
    if thumb.height != height || thumb.top != top {
        thumb.height = height;
        thumb.top = top;
    }
}

fn scroll_handle(track_height: f32, overflow: f32) -> f32 {
    if track_height <= 0.0 {
        return 0.0;
    }
    (track_height * (track_height / (track_height + overflow)))
        .clamp(20.0_f32.min(track_height), track_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_activity_is_not_inserted_in_the_conversation() {
        let turn = author::Turn {
            prompt: "Look at the sky".into(),
            references: Vec::new(),
            reply: "The sky is clear.".into(),
            tools: vec!["Inspecting scene".into(), "Screenshot complete".into()],
            screenshots: Vec::new(),
            error: None,
            streaming: false,
        };
        assert_eq!(reply_text(&turn, false), "The sky is clear.");
    }
    use std::time::Duration;

    fn with_turn(turn: author::Turn) -> Editor {
        let mut editor = Editor::default();
        let active = editor.scene_chat.chat_history.active_id();
        editor.scene_chat.chat_history.turns_mut(active).push(turn);
        editor
    }

    #[test]
    fn resize_stays_within_the_available_height() {
        assert_eq!(chat_height(420.0, 700.0), 420.0);
        assert_eq!(chat_height(10.0, 700.0), 164.0);
        assert_eq!(chat_height(900.0, 700.0), 700.0);
        assert_eq!(chat_height(320.0, 100.0), 100.0);
    }

    #[test]
    fn resize_hover_is_limited_to_the_top_border() {
        for height in [164.0, 320.0, 700.0] {
            let hit = |y: f32, cursor_over| {
                over_resize_border(
                    &RelativeCursorPosition {
                        cursor_over,
                        normalized: Some(Vec2::new(0.0, y / height - 0.5)),
                    },
                    height,
                )
            };
            assert!(hit(0.0, true));
            assert!(hit(5.0, true));
            assert!(!hit(7.0, true));
            assert!(!hit(height / 2.0, true));
            assert!(!hit(height - 1.0, true));
            assert!(!hit(0.0, false));
        }
    }

    #[test]
    fn screenshots_are_above_the_assistant_response() {
        let mut app = App::new();
        app.insert_resource(with_turn(author::Turn {
            prompt: "Show me the scene".into(),
            reply: "Here it is".into(),
            screenshots: vec![(Handle::default(), UVec2::new(640, 480))],
            ..default()
        }))
        .insert_resource(Style {
            palette: Palette::DARK,
            font: Handle::default(),
        })
        .add_systems(Update, refresh);
        let transcript = app.world_mut().spawn(Transcript).id();
        app.world_mut().spawn((Review, Node::default()));
        app.update();
        let world = app.world();
        let reply = world.get::<Children>(transcript).unwrap()[1];
        let children = world.get::<Children>(reply).unwrap();
        let capture = world.get::<Children>(children[1]).unwrap()[1];
        assert!(world.get::<ImageNode>(capture).is_some());
        assert!(world.get::<Text>(children[2]).is_some());
    }

    #[test]
    fn waiting_stays_in_the_footer_until_reply_content_arrives() {
        let mut app = App::new();
        app.insert_resource(with_turn(author::Turn {
            prompt: "Hello".into(),
            reply: " \n".into(),
            streaming: true,
            ..default()
        }))
        .insert_resource(Style {
            palette: Palette::DARK,
            font: Handle::default(),
        })
        .init_resource::<Time<Real>>()
        .add_systems(Update, (refresh, animate_activity));
        let world = app.world_mut();
        let transcript = world.spawn(Transcript).id();
        world.spawn((Review, Node::default()));
        let indicator = world.spawn((ActivityIndicator, Node::default())).id();
        let footer = world.spawn((StatusFooter, Node::default())).id();
        let dot = world
            .spawn((ActivityDot(0), BackgroundColor::default()))
            .id();

        app.update();
        let world = app.world_mut();
        let bubbles = world.get::<Children>(transcript).unwrap();
        assert_eq!(bubbles.len(), 2);
        assert_eq!(
            world.get::<Node>(bubbles[0]).unwrap().display,
            Display::Flex
        );
        let reply = bubbles[1];
        assert_eq!(world.get::<Node>(reply).unwrap().display, Display::None);
        assert_eq!(world.get::<Node>(indicator).unwrap().display, Display::Flex);
        assert_eq!(world.get::<Node>(footer).unwrap().display, Display::Flex);
        let bright = *world.get::<BackgroundColor>(dot).unwrap();
        world
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_millis(160));
        let mut editor = world.resource_mut::<Editor>();
        let active = editor.scene_chat.chat_history.active_id();
        editor.scene_chat.chat_history.turns_mut(active)[0].reply = "Hi there!".into();

        app.update();
        let world = app.world_mut();
        assert_eq!(world.get::<Node>(reply).unwrap().display, Display::Flex);
        assert_ne!(*world.get::<BackgroundColor>(dot).unwrap(), bright);
        world
            .resource_mut::<Editor>()
            .scene_chat
            .chat_history
            .turns_mut(active)[0]
            .streaming = false;
        world.resource_mut::<Editor>().status = "Project saved to disk".into();

        app.update();
        let world = app.world();
        assert_eq!(world.get::<Node>(indicator).unwrap().display, Display::None);
        assert_eq!(world.get::<Node>(footer).unwrap().display, Display::None);
        assert_eq!(world.get::<Node>(reply).unwrap().display, Display::Flex);
    }

    #[test]
    fn mage_theme_uses_light_base_with_custom_roles() {
        let table = "base = 'light'\nprimary = '#abcDEF'\nmd_heading = '#123456'"
            .parse()
            .unwrap();
        let palette = Palette::custom(&table).unwrap();
        assert_eq!(palette.bg, Palette::LIGHT.bg);
        assert_eq!(palette.primary, 0xABCDEF);
    }
}
