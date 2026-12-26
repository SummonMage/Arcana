//! Paint the displayed image in place. Only F5 creates a file; R reads it back.
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use bevy::{
    asset::saver::{AssetSaver, SavedAsset},
    color::palettes::tailwind,
    image::{CompressedImageFormats, ImageSampler, ImageSaver, ImageType},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    tasks::block_on,
    ui::RelativeCursorPosition,
};

use crate::bevy_controls::ControlsBlocked;

const SIDE: u32 = 100;
const PALETTE: [(KeyCode, Color); 9] = [
    (KeyCode::Digit1, Color::srgb(1., 1., 1.)),
    (KeyCode::Digit2, Color::Srgba(tailwind::RED_500)),
    (KeyCode::Digit3, Color::Srgba(tailwind::ORANGE_500)),
    (KeyCode::Digit4, Color::Srgba(tailwind::YELLOW_500)),
    (KeyCode::Digit5, Color::Srgba(tailwind::GREEN_500)),
    (KeyCode::Digit6, Color::Srgba(tailwind::BLUE_500)),
    (KeyCode::Digit7, Color::Srgba(tailwind::INDIGO_500)),
    (KeyCode::Digit8, Color::Srgba(tailwind::VIOLET_500)),
    (KeyCode::Digit9, Color::BLACK),
];
const HELP: &str = "Palette or 1–9: color   Left drag: paint   Right drag: erase\nF5: save new PNG   R: reload latest PNG";

#[derive(Component)]
struct Canvas {
    directory: Option<PathBuf>,
    status: Entity,
    ink: usize,
}

#[derive(Component)]
struct Swatch {
    canvas: Entity,
    ink: usize,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(Update, edit);
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "asset_saving" {
        return false;
    }
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err() {
            return;
        }
        let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
            return;
        };
        let handle = images.add(blank());
        let panel = world.spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                top: percent(20),
                bottom: percent(3),
                left: percent(6),
                right: percent(6),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(8),
                padding: UiRect::all(px(12)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.025, 0.045, 0.075)),
        )).id();
        let status = world.spawn((
            ChildOf(panel),
            Text::new(format!("{HELP}\n100 × 100")),
            TextFont::from_font_size(16.),
        )).id();
        let canvas = world.spawn((
            ChildOf(panel),
            Canvas { directory: data_directory(), status, ink: 0 },
            ImageNode::new(handle),
            RelativeCursorPosition::default(),
            Node {
                height: percent(65),
                aspect_ratio: Some(1.),
                max_width: percent(100),
                ..default()
            },
        )).id();
        let palette = world.spawn((
            ChildOf(panel),
            Node { column_gap: px(4), ..default() },
        )).id();
        for (ink, (_, color)) in PALETTE.into_iter().enumerate() {
            world.spawn((
                ChildOf(palette),
                Swatch { canvas, ink },
                RelativeCursorPosition::default(),
                BackgroundColor(color),
                BorderColor::all(Color::BLACK),
                Node {
                    width: px(30),
                    height: px(30),
                    border: UiRect::all(px(3)),
                    ..default()
                },
            ));
        }
    });
    true
}

fn blank() -> Image {
    let mut image = Image::new_fill(
        Extent3d { width: SIDE, height: SIDE, ..default() },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

fn edit(
    blocked: Option<Res<ControlsBlocked>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    images: Option<ResMut<Assets<Image>>>,
    mut canvases: Query<(Entity, &mut Canvas, &RelativeCursorPosition, &ImageNode)>,
    mut swatches: Query<(&Swatch, &RelativeCursorPosition, &mut BorderColor)>,
    mut labels: Query<&mut Text>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let Some(mut images) = images else { return };
    let pressed = |key| keys.as_ref().is_some_and(|k| k.just_pressed(key));
    let held = |button| mouse.as_ref().is_some_and(|m| m.pressed(button));
    for (entity, mut canvas, cursor, node) in &mut canvases {
        let Ok(mut label) = labels.get_mut(canvas.status) else { continue };
        if let Some(ink) = PALETTE.iter().position(|&(key, _)| pressed(key)) {
            canvas.ink = ink;
        }
        if mouse.as_ref().is_some_and(|m| m.just_pressed(MouseButton::Left)) {
            for (swatch, pos, _) in &swatches {
                if swatch.canvas == entity && pos.cursor_over() {
                    canvas.ink = swatch.ink;
                }
            }
        }
        for (swatch, pos, mut border) in &mut swatches {
            if swatch.canvas == entity {
                border.set_if_neq(BorderColor::all(if canvas.ink == swatch.ink {
                    Color::Srgba(tailwind::RED_600)
                } else if pos.cursor_over() {
                    Color::Srgba(tailwind::NEUTRAL_500)
                } else {
                    Color::BLACK
                }));
            }
        }
        let Some(mut image) = images.get_mut(&node.image) else { continue };
        let erase = held(MouseButton::Right);
        if let Some(pos) = cursor.normalized.filter(|_| cursor.cursor_over() && (erase || held(MouseButton::Left))) {
            let pixel = ((pos + Vec2::splat(0.5)) * SIDE as f32).as_uvec2().min(UVec2::splat(SIDE - 1));
            let color = if erase { Color::BLACK } else { PALETTE[canvas.ink].1 };
            if image.set_color_at(pixel.x, pixel.y, color).is_ok() {
                label.0 = format!("{HELP}\nEdited pixel ({}, {})", pixel.x, pixel.y);
            }
        }
        let save = pressed(KeyCode::F5);
        if !save && !pressed(KeyCode::KeyR) {
            continue;
        }
        let Some(dir) = &canvas.directory else {
            label.0 = format!("{HELP}\nNo user data directory available");
            continue;
        };
        let result = if save { save_new(dir, &image) } else { reload(dir, &mut image) };
        let action = if save { "Save" } else { "Reload" };
        label.0 = match result {
            Ok(path) => format!("{HELP}\n{action} complete: {}", path.display()),
            Err(error) => format!("{HELP}\n{action} failed: {error}"),
        };
    }
}

pub(super) fn data_directory() -> Option<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
    };
    #[cfg(windows)]
    let home = absolute("LOCALAPPDATA");
    #[cfg(target_os = "macos")]
    let home = absolute("HOME").map(|p| p.join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let home = absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|p| p.join(".local/share")));
    home.map(|p| p.join("arcana/bevy-examples/asset_saving"))
}

fn latest(dir: &Path) -> io::Result<u64> {
    let mut latest = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(n) = name.to_str()
            .and_then(|s| s.strip_prefix("sprite-"))
            .and_then(|s| s.strip_suffix(".png"))
            .and_then(|s| s.parse::<u64>().ok())
        else { continue };
        if name == format!("sprite-{n}.png").as_str() && entry.file_type()?.is_file() {
            latest = latest.max(n);
        }
    }
    Ok(latest)
}

fn save_new(dir: &Path, image: &Image) -> io::Result<PathBuf> {
    let mut bytes = Vec::new();
    block_on(ImageSaver.save(
        &mut bytes,
        SavedAsset::from_asset(image),
        &default(),
        "sprite.png".into(),
    )).map_err(|e| io::Error::other(format!("{e:?}")))?;
    fs::create_dir_all(dir)?;
    let next = latest(dir)?.checked_add(1).ok_or_else(|| io::Error::other("No free save slot"))?;
    let path = dir.join(format!("sprite-{next}.png"));
    let mut file = fs::File::create_new(&path)?;
    if let Err(error) = file.write_all(&bytes) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

fn reload(dir: &Path, image: &mut Image) -> io::Result<PathBuf> {
    let n = latest(dir)?;
    if n == 0 {
        return Err(io::Error::other("No saved sprite yet"));
    }
    let path = dir.join(format!("sprite-{n}.png"));
    let bytes = fs::read(&path)?;
    let decoded = Image::from_buffer(
        &bytes,
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        true,
        ImageSampler::nearest(),
        default(),
    ).map_err(|e| io::Error::other(format!("{e:?}")))?;
    if decoded.size() != UVec2::splat(SIDE) || decoded.texture_descriptor.format != TextureFormat::Rgba8UnormSrgb {
        return Err(io::Error::other("Unexpected sprite size or format"));
    }
    *image = decoded;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("arcana-saving-{}-{now}", std::process::id()))
    }

    fn demo(directory: &Path) -> (App, Handle<Image>) {
        let mut app = App::new();
        plugin(&mut app);
        app.init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ControlsBlocked>();
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(spawn("asset_saving", root, &mut world.commands()));
        world.flush();
        let mut canvases = world.query::<(&mut Canvas, &mut RelativeCursorPosition, &ImageNode)>();
        let (mut canvas, mut cursor, node) = canvases.single_mut(world).unwrap();
        canvas.directory = Some(directory.to_owned());
        cursor.cursor_over = true;
        cursor.normalized = Some(Vec2::ZERO);
        let handle = node.image.clone();
        (app, handle)
    }

    fn key(app: &mut App, key: KeyCode) {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
    }

    fn center(app: &App, handle: &Handle<Image>) -> [u8; 4] {
        app.world().resource::<Assets<Image>>().get(handle).unwrap()
            .pixel_bytes(UVec3::new(SIDE / 2, SIDE / 2, 0)).unwrap().try_into().unwrap()
    }

    #[test]
    fn only_unblocked_f5_writes_and_new_session_requires_r() {
        let dir = temp_dir();
        let (mut app, image) = demo(&dir);
        app.update();
        key(&mut app, KeyCode::KeyR);
        app.world_mut().resource_mut::<ControlsBlocked>().0 = true;
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        key(&mut app, KeyCode::F5);
        assert_eq!(center(&app, &image), [0, 0, 0, 255]);
        app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
        app.update();
        assert_eq!(center(&app, &image), [255; 4]);
        assert!(!dir.exists());
        key(&mut app, KeyCode::F5);
        let bytes = fs::read(dir.join("sprite-1.png")).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let (mut fresh, restored) = demo(&dir);
        fresh.update();
        assert_eq!(center(&fresh, &restored), [0, 0, 0, 255]);
        key(&mut fresh, KeyCode::KeyR);
        assert_eq!(center(&fresh, &restored), [255; 4]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saves_preserve_older_png_and_failed_reload_preserves_edits() {
        let dir = temp_dir();
        let mut image = blank();
        let first = save_new(&dir, &image).unwrap();
        let bytes = fs::read(&first).unwrap();
        image.set_color_at(0, 0, Color::WHITE).unwrap();
        let second = save_new(&dir, &image).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(first).unwrap(), bytes);
        let mut restored = blank();
        assert_eq!(reload(&dir, &mut restored).unwrap(), second);
        assert_eq!(restored.data, image.data);
        fs::write(dir.join("sprite-3.png"), b"broken").unwrap();
        assert!(reload(&dir, &mut restored).is_err());
        assert_eq!(restored.data, image.data);
        fs::remove_dir_all(dir).unwrap();
    }
}
