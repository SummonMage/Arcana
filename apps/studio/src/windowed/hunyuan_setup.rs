use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
};

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::{DeprecatedInteraction as Interaction, FocusPolicy, RelativeCursorPosition};

use super::{
    chat::{color, ButtonStyle, Style},
    viewport::PointerOverlay,
};
use crate::hunyuan_model::{self, DOWNLOAD_BYTES, LICENSE_URL};

pub(super) struct SetupPlugin;

impl Plugin for SetupPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, offer_setup.after(super::build_ui))
            .add_systems(
                Update,
                (actions, poll).chain().run_if(resource_exists::<Setup>),
            );
    }
}

#[derive(Resource)]
struct Setup {
    directory: PathBuf,
    card: Entity,
    status: Entity,
    download: Option<Download>,
}

struct Download {
    shared: Arc<DownloadState>,
    worker: JoinHandle<anyhow::Result<()>>,
}

#[derive(Default)]
struct DownloadState {
    cancelled: AtomicBool,
    latest_progress: Mutex<Option<String>>,
}

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Download cancelled.")
    }
}

impl std::error::Error for Cancelled {}

impl Download {
    fn start(directory: PathBuf) -> anyhow::Result<Self> {
        let shared = Arc::new(DownloadState::default());
        let state = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("hunyuan-download".into())
            .spawn(move || {
                hunyuan_model::install(&directory, |progress| {
                    if state.cancelled.load(Ordering::Relaxed) {
                        return Err(Cancelled.into());
                    }
                    *state.latest_progress.lock().unwrap() = Some(progress.into());
                    Ok(())
                })
            })
            .map_err(|error| anyhow::anyhow!("Could not start the model download: {error}"))?;
        Ok(Self { shared, worker })
    }

    fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Component, Clone, Copy)]
enum Action {
    Start,
    CopyLicense,
    Dismiss,
    Cancel,
}

enum View<'a> {
    Offer,
    Running,
    Installed,
    Cancelled,
    Failed(&'a str),
}

fn offer_setup(mut commands: Commands, style: Res<Style>) {
    let directory = hunyuan_model::directory();
    if !hunyuan_model::is_installed(&directory) {
        let (card, status) = spawn_card(&mut commands, &style, View::Offer);
        commands.insert_resource(Setup {
            directory,
            card,
            status,
            download: None,
        });
    }
}

impl Setup {
    fn show(&mut self, commands: &mut Commands, style: &Style, view: View) {
        commands.entity(self.card).despawn();
        (self.card, self.status) = spawn_card(commands, style, view);
    }
}

fn actions(
    mut commands: Commands,
    style: Res<Style>,
    mut setup: ResMut<Setup>,
    mut buttons: Query<
        (&Interaction, &Action, &ButtonStyle, &mut BackgroundColor),
        Changed<Interaction>,
    >,
    mut labels: Query<&mut Text>,
    mut clipboard: Local<Option<arboard::Clipboard>>,
) {
    for (interaction, action, kind, mut background) in &mut buttons {
        background.0 = style.button_color(*kind, *interaction);
        if *interaction != Interaction::Pressed {
            continue;
        }
        match action {
            Action::Start => {
                match Download::start(setup.directory.clone()) {
                    Ok(download) => {
                        setup.download = Some(download);
                        setup.show(&mut commands, &style, View::Running);
                    }
                    Err(error) => {
                        setup.show(&mut commands, &style, View::Failed(&format!("{error:#}")));
                    }
                }
                return;
            }
            Action::CopyLicense => {
                let result = (|| {
                    if clipboard.is_none() {
                        *clipboard = Some(arboard::Clipboard::new()?);
                    }
                    clipboard.as_mut().unwrap().set_text(LICENSE_URL)
                })();
                if let Ok(mut label) = labels.get_mut(setup.status) {
                    label.0 = match result {
                        Ok(()) => "License URL copied.".into(),
                        Err(error) => format!("Could not copy the license URL: {error}"),
                    };
                }
            }
            Action::Dismiss => {
                commands.entity(setup.card).despawn();
                commands.remove_resource::<Setup>();
                return;
            }
            Action::Cancel => {
                if let Some(download) = &setup.download {
                    download.cancel();
                    if let Ok(mut label) = labels.get_mut(setup.status) {
                        label.0 = "Cancelling when the current operation can stop…".into();
                    }
                }
            }
        }
    }
}

fn poll(
    mut commands: Commands,
    style: Res<Style>,
    setup: Option<ResMut<Setup>>,
    mut labels: Query<&mut Text>,
) {
    // The preceding action system can remove Setup when the user dismisses the card.
    let Some(mut setup) = setup else { return };
    let Some(download) = &setup.download else {
        return;
    };
    if download.worker.is_finished() {
        let download = setup.download.take().unwrap();
        match download.worker.join() {
            Ok(Ok(())) => setup.show(&mut commands, &style, View::Installed),
            Ok(Err(error)) if error.is::<Cancelled>() => {
                setup.show(&mut commands, &style, View::Cancelled);
            }
            Ok(Err(error)) => {
                setup.show(&mut commands, &style, View::Failed(&format!("{error:#}")));
            }
            Err(_) => {
                setup.show(
                    &mut commands,
                    &style,
                    View::Failed("The download worker stopped unexpectedly."),
                );
            }
        }
    } else if !download.shared.cancelled.load(Ordering::Relaxed) {
        let progress = download
            .shared
            .latest_progress
            .try_lock()
            .ok()
            .and_then(|mut latest| latest.take());
        if let (Some(progress), Ok(mut label)) = (progress, labels.get_mut(setup.status)) {
            label.0 = progress;
        }
    }
}

fn spawn_card(commands: &mut Commands, style: &Style, view: View) -> (Entity, Entity) {
    let mut status = None;
    let card = commands
        .spawn((
            Name::new("Hunyuan model setup"),
            PointerOverlay,
            RelativeCursorPosition::default(),
            FocusPolicy::Block,
            GlobalZIndex(90),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(super::TITLE_HEIGHT + 12.0),
                right: Val::Px(12.0),
                width: Val::Px(500.0),
                max_width: Val::Percent(95.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(16.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                row_gap: Val::Px(9.0),
                ..default()
            },
            BackgroundColor(style.surface()),
            BorderColor::all(color(style.palette.border)),
        ))
        .with_children(|parent| {
            let (heading, progress) = match view {
                View::Offer => ("Set up local 3D generation", ""),
                View::Running => ("Downloading Hunyuan3D", "Starting download…"),
                View::Installed => ("Hunyuan3D installed", "The checkpoint is ready for GPU inference."),
                View::Cancelled => ("Hunyuan3D download cancelled", ""),
                View::Failed(error) => ("Hunyuan3D download stopped", error),
            };
            parent.spawn(style.heading(heading, 19.0));
            if matches!(view, View::Offer) {
                parent.spawn(style.body(
                    &format!(
                        "Download Tencent’s Hunyuan3D checkpoint (about {:.1} GB)? \
                         It requires a compatible GPU ONNX Runtime. Model inputs are processed locally.",
                        DOWNLOAD_BYTES as f64 / 1_000_000_000.0,
                    ),
                    14.0,
                ));
                parent.spawn(style.body(
                    "The Tencent license does not permit use in the European Union (EU), United \
                     Kingdom (UK), or South Korea. Download only if you can comply with the license:",
                    14.0,
                ));
                parent.spawn((
                    style.text(LICENSE_URL, 13.0, style.palette.md_link),
                    TextLayout::new(Justify::Left, LineBreak::WordOrCharacter),
                ));
            }
            let text_color = if matches!(view, View::Failed(_)) {
                style.palette.error
            } else {
                style.palette.muted
            };
            status = Some(
                parent
                    .spawn((
                        style.text(progress, 14.0, text_color),
                        TextLayout::new(Justify::Left, LineBreak::WordOrCharacter),
                    ))
                    .id(),
            );
            parent
                .spawn(Node {
                    justify_content: JustifyContent::End,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(5.0),
                    ..default()
                })
                .with_children(|row| match view {
                    View::Offer => {
                        button(row, style, "Copy license URL", Action::CopyLicense, ButtonStyle::Secondary);
                        button(row, style, "Not now", Action::Dismiss, ButtonStyle::Secondary);
                        button(row, style, "Download", Action::Start, ButtonStyle::Accent);
                    }
                    View::Running => {
                        button(row, style, "Cancel", Action::Cancel, ButtonStyle::Secondary);
                    }
                    View::Installed => {
                        button(row, style, "Close", Action::Dismiss, ButtonStyle::Secondary);
                    }
                    View::Cancelled | View::Failed(_) => {
                        button(row, style, "Not now", Action::Dismiss, ButtonStyle::Secondary);
                        button(row, style, "Retry", Action::Start, ButtonStyle::Accent);
                    }
                });
        })
        .id();
    (card, status.unwrap())
}

fn button(
    row: &mut ChildSpawnerCommands,
    style: &Style,
    label: &str,
    action: Action,
    kind: ButtonStyle,
) {
    row.spawn((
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
        let text = if matches!(kind, ButtonStyle::Accent) {
            style.palette.on_chip
        } else {
            style.palette.text
        };
        parent.spawn(style.text(label, 14.0, text));
    });
}
