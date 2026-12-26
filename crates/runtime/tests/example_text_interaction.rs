//! Headless text layout and focused keyboard interaction through Bevy's UI systems.

use bevy::{
    asset::AssetPlugin,
    camera::{CameraPlugin, RenderTargetInfo},
    image::{ImagePlugin, TextureAtlasPlugin},
    input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput},
    },
    input_focus::{FocusCause, InputDispatchPlugin, InputFocus, InputFocusPlugin},
    mesh::MeshPlugin,
    picking::DefaultPickingPlugins,
    prelude::*,
    text::{ComputedTextBlock, EditableText, FontSource, TextLayoutInfo, TextPlugin},
    ui::UiPlugin,
    ui_widgets::{TextInput, TextInputPlugin},
    window::{PrimaryWindow, WindowPlugin},
};

fn text_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        WindowPlugin::default(),
        InputPlugin,
        AssetPlugin::default(),
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        CameraPlugin,
        DefaultPickingPlugins,
        InputFocusPlugin,
        InputDispatchPlugin,
        TextPlugin,
        UiPlugin::default(),
        TextInputPlugin,
    ));
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.,
    });
    app.world_mut().spawn((Camera2d, camera, IsDefaultUiCamera));
    app
}

#[cfg(target_os = "linux")]
fn installed_face(app: &mut App, languages: &str) -> (FontSource, u64) {
    use bevy::text::FontCx;
    use std::{fs, process::Command};

    // Arcana doesn't enable system_font_discovery. Ask Fontconfig for installed
    // faces and register a local one under its embedded family, not a handle.
    let output = Command::new("fc-list")
        .arg(format!(":lang={languages}:scalable=true"))
        .args(["-f", "%{file}\\n"])
        .output()
        .expect("system_fonts needs Fontconfig's fc-list");
    assert!(output.status.success());
    let files = String::from_utf8(output.stdout).unwrap();
    let mut paths: Vec<_> = files
        .lines()
        .filter(|path| path.ends_with(".ttf") || path.ends_with(".otf"))
        .collect();
    paths.sort_unstable();
    paths.dedup();

    let mut fonts = app.world_mut().resource_mut::<FontCx>();
    paths
        .into_iter()
        .find_map(|path| {
            let data = Font::from_bytes(fs::read(path).ok()?).data;
            let registered = fonts.collection.register_fonts(data.clone(), None);
            let name = fonts.collection.family_name(registered.first()?.0)?;
            Some((FontSource::family(name), data.id()))
        })
        .unwrap_or_else(|| panic!("no readable TTF or OTF for {languages}"))
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires Fontconfig and an installed Latin font"]
fn system_fonts() {
    let mut app = text_app();
    app.update();
    let (family, id) = installed_face(&mut app, "en");
    let sample = app
        .world_mut()
        .spawn((Text::new("Bevy"), TextFont::from_font_size(32.)))
        .id();
    app.update();
    let run_fonts = |app: &App| {
        let text = app.world().get::<ComputedTextBlock>(sample).unwrap();
        let line = text.buffer().lines().next().unwrap();
        line.runs().map(|run| run.font().data.id()).collect::<Vec<_>>()
    };
    let default_runs = run_fonts(&app);
    assert!(!default_runs.is_empty() && !default_runs.contains(&id));

    app.world_mut().get_mut::<TextFont>(sample).unwrap().font = family;
    app.update();
    let runs = run_fonts(&app);
    assert!(!runs.is_empty() && runs.iter().all(|face| *face == id));
    glyph_masks(&app, sample);
}

fn glyph_masks(app: &App, sample: Entity) -> Vec<Vec<u8>> {
    let info = app.world().get::<TextLayoutInfo>(sample).unwrap();
    assert!(info.size.min_element() > 0.);
    assert!(!info.glyphs.is_empty());
    let images = app.world().resource::<Assets<Image>>();
    let mut masks = Vec::new();
    for glyph in &info.glyphs {
        let atlas = images.get(glyph.atlas_info.texture).unwrap();
        let rect = glyph.atlas_info.rect;
        let min = rect.min.as_uvec2();
        let max = rect.max.as_uvec2();
        let mut mask = Vec::new();
        for y in min.y..max.y {
            for x in min.x..max.x {
                mask.push((atlas.get_color_at(x, y).unwrap().alpha() * 255.) as u8);
            }
        }
        assert!(mask.iter().any(|alpha| *alpha != 0));
        masks.push(mask);
    }
    masks
}

fn fixture_face(app: &mut App, path: &str) -> (Handle<Font>, u64) {
    let root = std::env::var_os("BEVY_ASSETS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bevy/assets")
        });
    let bytes = std::fs::read(root.join(path))
        .expect("set BEVY_ASSETS to the Bevy assets directory");
    let font = Font::from_bytes(bytes);
    let id = font.data.id();
    (app.world_mut().resource_mut::<Assets<Font>>().add(font), id)
}

// The runtime doesn't enable `bevy_feathers`. Use its real Firava face and dark
// palette on Bevy UI controls; this tests shaping, not Feathers theme resolution.
fn themed_label(app: &mut App, text: &str, font: FontSource) -> Entity {
    app.world_mut()
        .spawn((
            Text::new(text),
            TextFont {
                font,
                ..TextFont::from_font_size(14.)
            },
            TextColor(Color::srgb_u8(0xb1, 0xb1, 0xb2)),
            TextLayout::no_wrap(),
        ))
        .id()
}

fn assert_faces(app: &App, label: Entity, expected: &[(&str, u64)]) {
    let text = &app.world().get::<Text>(label).unwrap().0;
    let block = app.world().get::<ComputedTextBlock>(label).unwrap();
    let mut actual = Vec::new();
    for line in block.buffer().lines() {
        for run in line.runs() {
            for cluster in run.clusters() {
                let part = &text[cluster.text_range()];
                assert!(
                    cluster.is_ligature_continuation() || cluster.glyphs().next().is_some(),
                    "empty cluster: {part}"
                );
                assert!(cluster.glyphs().all(|g| g.id != 0), ".notdef: {part}");
                actual.extend(part.chars().map(|ch| (ch, run.font().data.id())));
            }
        }
    }
    let expected: Vec<_> = expected
        .iter()
        .flat_map(|(part, id)| part.chars().map(move |ch| (ch, *id)))
        .collect();
    assert_eq!(actual, expected);
}

fn check_themed_controls(app: &mut App, fallback: FontSource, face: u64) {
    let (firava, primary) = fixture_face(app, "../crates/bevy_feathers/src/assets/fonts/Firava.ttf");
    let (keys, symbols) = fixture_face(
        app,
        "../crates/bevy_feathers/src/assets/fonts/KeySymbols.ttf",
    );
    let stack = FontSource::list([firava.into(), keys.into(), fallback.clone()]);
    let label = themed_label(app, "Greek:καφέ/Cyrillic:лиса", stack.clone());
    let caption = themed_label(app, "Сохранить⌘S", stack);
    app.world_mut()
        .entity_mut(caption)
        .insert(TextColor(Color::WHITE));
    app.world_mut()
        .spawn((
            bevy::ui_widgets::Button,
            Node {
                padding: UiRect::axes(px(12), px(6)),
                ..default()
            },
            BackgroundColor(Color::srgb_u8(0x46, 0x47, 0x4d)),
        ))
        .add_child(caption);
    let direct = themed_label(app, "Сохранить", fallback);
    app.update();
    assert_faces(
        app,
        label,
        &[
            ("Greek:", primary),
            ("καφέ", face),
            ("/Cyrillic:", primary),
            ("лиса", face),
        ],
    );
    assert_faces(
        app,
        caption,
        &[("Сохранить", face), ("⌘", symbols), ("S", primary)],
    );
    // Only the Cyrillic prefix should match direct rendering in the fallback
    // family. The shortcut is shaped with Key Symbols and Firava instead.
    let masks = glyph_masks(app, caption);
    let reference = glyph_masks(app, direct);
    assert_eq!(masks.len(), reference.len() + 2);
    assert_eq!(masks[..reference.len()], reference);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires Bevy's Feathers fonts and installed Greek, Cyrillic, Hindi, Thai and Japanese fonts"]
fn feathers_system_fonts() {
    let mut app = text_app();
    app.update();
    let (system, local) = installed_face(&mut app, "el:lang=ru");
    check_themed_controls(&mut app, system, local);
    for (language, text) in [("hi", "लोमड़ी"), ("th", "สุนัข"), ("ja", "素早い茶色の狐")] {
        let (fallback, face) = installed_face(&mut app, language);
        let stack = FontSource::list([FontSource::family("Firava"), fallback]);
        let label = themed_label(&mut app, text, stack);
        app.update();
        assert_faces(&app, label, &[(text, face)]);
    }
}

#[test]
#[ignore = "requires Bevy's Feathers and Fira Sans font fixtures"]
fn feathers_fallback_fonts() {
    let mut app = text_app();
    let (_fallback, fira) = fixture_face(&mut app, "fonts/FiraSans-Bold.ttf");
    // This Bevy version lacks add_fallback_family. Use a single ordered
    // family stack, not separate spans manually assigned to each script.
    check_themed_controls(&mut app, FontSource::family("Fira Sans"), fira);
}

#[test]
fn text_edit_selection_replacement() {
    use ButtonState::{Pressed, Released};
    let mut app = text_app();
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    let field = world
        .spawn((
            TextInput,
            Node {
                width: px(250),
                height: px(40),
                ..default()
            },
        ))
        .id();
    world.resource_mut::<InputFocus>().set(field, FocusCause::Navigated);
    app.update();
    let key = |app: &mut App, key_code, logical_key: Key, state| {
        app.world_mut().write_message(KeyboardInput {
            key_code,
            text: match &logical_key {
                Key::Character(text) => Some(text.clone()),
                _ => None,
            },
            logical_key,
            state,
            repeat: false,
            window,
        });
        app.update();
    };
    let tap = |app: &mut App, code, logical: Key| {
        key(app, code, logical.clone(), Pressed);
        key(app, code, logical, Released);
    };
    let caret = |app: &App| {
        let layout = app.world().get::<TextLayoutInfo>(field).unwrap();
        layout.cursor.unwrap().1.min.x
    };
    tap(&mut app, KeyCode::KeyA, Key::Character("a".into()));
    let start = caret(&app);
    tap(&mut app, KeyCode::KeyB, Key::Character("b".into()));
    tap(&mut app, KeyCode::KeyC, Key::Character("c".into()));
    let end = caret(&app);
    tap(&mut app, KeyCode::KeyD, Key::Character("d".into()));
    tap(&mut app, KeyCode::ArrowLeft, Key::ArrowLeft);
    key(&mut app, KeyCode::ShiftLeft, Key::Shift, Pressed);
    for _ in 0..2 {
        tap(&mut app, KeyCode::ArrowLeft, Key::ArrowLeft);
    }
    key(&mut app, KeyCode::ShiftLeft, Key::Shift, Released);
    let selected = app.world().get::<TextLayoutInfo>(field).unwrap();
    assert_eq!(selected.selection_rects.len(), 1);
    let rect = selected.selection_rects[0];
    assert!((rect.min.x - start).abs() < 1. && (rect.max.x - end).abs() < 1.);

    tap(&mut app, KeyCode::KeyX, Key::Character("x".into()));
    assert_eq!(app.world().get::<EditableText>(field).unwrap().value(), "axd");
    let replaced = app.world().get::<TextLayoutInfo>(field).unwrap();
    assert!(replaced.selection_rects.is_empty());
    assert_eq!(replaced.glyphs.len(), 3);
    assert!(replaced.cursor.unwrap().1.min.x > start);
}
