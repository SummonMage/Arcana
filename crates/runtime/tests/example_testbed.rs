//! CPU-side scenes from the Bevy testbeds. No window runner or render device.

use bevy::{
    camera::{
        CameraPlugin, RenderTargetInfo,
        primitives::{Aabb, Frustum, Sphere},
    },
    image::TextureAtlasPlugin,
    input::InputPlugin,
    light::update_spot_light_frusta,
    mesh::MeshPlugin,
    picking::{
        DefaultPickingPlugins,
        pointer::{Location, PointerAction, PointerId, PointerInput},
    },
    prelude::*,
    sprite::{Anchor, SpritePlugin},
    text::{
        ComputedTextBlock, FontCx, FontSource, FontVariationTag, FontVariations, GenericFontFamily,
        TextLayoutInfo, TextPlugin,
    },
    ui::UiPlugin,
    window::{PrimaryWindow, WindowPlugin},
};

fn ui() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        InputPlugin,
        WindowPlugin {
            primary_window: Some(Window {
                resolution: (800, 600).into(),
                ..default()
            }),
            ..default()
        },
        TransformPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        TextureAtlasPlugin,
        CameraPlugin,
        TextPlugin,
        DefaultPickingPlugins,
        SpritePlugin,
        UiPlugin,
    ));
    app.finish();
    app.cleanup();
    app.world_mut().spawn((
        Camera2d,
        Camera {
            computed: bevy::camera::ComputedCameraValues {
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(800, 600),
                    scale_factor: 1.,
                }),
                ..default()
            },
            ..default()
        },
    ));
    app
}

#[test]
fn testbed_2d() {
    // Sprite scene: all four flipped copies meet at their shared origin.
    let mut app = ui();
    let mut image = Image::default();
    image.resize(bevy::render::render_resource::Extent3d {
        width: 80,
        height: 40,
        depth_or_array_layers: 1,
    });
    let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let mut sprites = Vec::new();
    for (anchor, flip_x, flip_y, x, y) in [
        (Anchor::BOTTOM_LEFT, false, false, 1., 1.),
        (Anchor::BOTTOM_RIGHT, true, false, -1., 1.),
        (Anchor::TOP_LEFT, false, true, 1., -1.),
        (Anchor::TOP_RIGHT, true, true, -1., -1.),
    ] {
        let entity = app
            .world_mut()
            .spawn((
                Sprite {
                    image: image.clone(),
                    flip_x,
                    flip_y,
                    ..default()
                },
                anchor,
            ))
            .id();
        sprites.push((entity, Vec2::new(x, y)));
    }
    app.update();
    for (entity, quadrant) in sprites {
        let world = app.world();
        let bounds = world.get::<Aabb>(entity).unwrap();
        assert_eq!(bounds.center.truncate(), quadrant * Vec2::new(40., 20.));
        assert_eq!(bounds.half_extents.truncate(), Vec2::new(40., 20.));
        // The same source pixel must be sampled in all four quadrants.
        let point = world
            .get::<Sprite>(entity)
            .unwrap()
            .compute_pixel_space_point(
                quadrant * Vec2::new(10., 15.),
                *world.get::<Anchor>(entity).unwrap(),
                world.resource(),
                world.resource(),
            )
            .unwrap();
        assert_eq!(point, Vec2::new(10., 25.));
    }
}

#[test]
fn testbed_3d() {
    // Lighting scene: aim the shadow-casting red spot at the center of the
    // ground plane. Test shadow culling as the lamp turns and its range changes.
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin))
        .add_systems(Last, update_spot_light_frusta);
    let origin = Vec3::new(2., 1., 1.);
    let lamp = app
        .world_mut()
        .spawn((
            SpotLight {
                color: Color::srgb(1., 0., 0.),
                intensity: 100_000.,
                range: 20.,
                shadow_maps_enabled: true,
                outer_angle: 0.6,
                ..default()
            },
            Transform::from_translation(origin).looking_at(Vec3::ZERO, Vec3::Y),
        ))
        .id();
    app.world_mut()
        .entity_mut(lamp)
        .insert(ViewVisibility::VISIBLE);
    let inside = |app: &App, center: Vec3| {
        app.world().get::<Frustum>(lamp).unwrap().intersects_sphere(
            &Sphere {
                center: center.into(),
                radius: 0.1,
            },
            true,
        )
    };
    app.update();
    assert!(inside(&app, Vec3::ZERO));
    assert!(!inside(&app, origin * 2.));
    assert!(!inside(&app, origin + Vec3::X * 3.));
    app.world_mut()
        .get_mut::<Transform>(lamp)
        .unwrap()
        .look_at(origin + Vec3::X, Vec3::Y);
    app.update();
    assert!(!inside(&app, Vec3::ZERO));
    assert!(inside(&app, origin + Vec3::X * 3.));
    app.world_mut().get_mut::<SpotLight>(lamp).unwrap().range = 2.;
    app.update();
    assert!(!inside(&app, origin + Vec3::X * 3.));
    assert!(inside(&app, origin + Vec3::X));
}

#[test]
fn testbed_ui() {
    // The grid scene cycles a fixed track, a fractional track and gaps.
    let mut app = ui();
    let root = app
        .world_mut()
        .spawn(Node {
            display: Display::Grid,
            width: px(500.),
            height: px(400.),
            grid_template_columns: vec![GridTrack::px(100.), GridTrack::flex(1.)],
            grid_template_rows: vec![GridTrack::px(100.), GridTrack::flex(1.)],
            row_gap: px(10.),
            column_gap: px(10.),
            ..default()
        })
        .id();
    let cells = [(); 4].map(|_| app.world_mut().spawn((Node::default(), ChildOf(root))).id());
    for fixed in [100., 180., 0., 100.] {
        {
            let mut grid = app.world_mut().get_mut::<Node>(root).unwrap();
            grid.grid_template_columns[0] = GridTrack::px(fixed);
            grid.grid_template_rows[0] = GridTrack::px(fixed);
            grid.column_gap = px(fixed / 10.);
            grid.row_gap = px(fixed / 10.);
        }
        app.update();
        let size = |i: usize| app.world().get::<ComputedNode>(cells[i]).unwrap().size();
        let rest = Vec2::new(500., 400.) - Vec2::splat(fixed + fixed / 10.);
        assert_eq!(size(0), Vec2::splat(fixed));
        assert_eq!(size(1), Vec2::new(rest.x, fixed));
        assert_eq!(size(2), Vec2::new(fixed, rest.y));
        assert_eq!(size(3), rest);
    }
}

#[test]
fn testbed_text() {
    // Wrapping scene: nested text sections have distinct font sizes. Mutate
    // the layout without respawning so stale line breaks would be observable.
    let mut app = ui();
    let text = app
        .world_mut()
        .spawn((
            Node {
                width: px(150.),
                ..default()
            },
            Text::new("First line\n"),
            TextFont::from_font_size(12.),
            TextLayout::linebreak(LineBreak::WordBoundary),
        ))
        .id();
    let child = app
        .world_mut()
        .spawn((
            TextSpan::new("a much larger section of text "),
            TextFont::from_font_size(26.),
            ChildOf(text),
        ))
        .id();
    app.world_mut().spawn((
        TextSpan::new("and a final nested section."),
        TextFont::from_font_size(16.),
        ChildOf(child),
    ));
    app.update();
    let lines = |app: &App| {
        app.world()
            .get::<ComputedTextBlock>(text)
            .unwrap()
            .buffer()
            .len()
    };
    let wrapped = lines(&app);
    assert!(wrapped > 2);
    let info = app.world().get::<TextLayoutInfo>(text).unwrap();
    for index in 0..3 {
        assert!(info.glyphs.iter().any(|glyph| glyph.section_index == index));
    }
    app.world_mut()
        .entity_mut(text)
        .insert(TextLayout::no_wrap());
    app.update();
    assert_eq!(lines(&app), 2, "explicit newline must survive NoWrap");
    app.world_mut()
        .entity_mut(text)
        .insert(TextLayout::linebreak(LineBreak::WordBoundary));
    app.update();
    assert_eq!(lines(&app), wrapped);
}

#[derive(Resource, Default)]
struct Clicks(Vec<Entity>);

#[test]
fn window_fallthrough() {
    let mut app = ui();
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    let node = world
        .spawn(Node {
            width: px(150.),
            height: px(65.),
            margin: UiRect::all(auto()),
            ..default()
        })
        .id();
    world.init_resource::<Clicks>();
    for target in [window, node] {
        world
            .entity_mut(target)
            .observe(|click: On<PointerClick>, mut clicks: ResMut<Clicks>| {
                clicks.0.push(click.entity)
            });
    }
    app.update();
    app.update();
    let click = |app: &mut App, position| {
        for action in [
            PointerAction::Move { delta: Vec2::ZERO },
            PointerAction::Press(PointerButton::Primary),
            PointerAction::Release(PointerButton::Primary),
        ] {
            app.world_mut().write_message(PointerInput {
                pointer_id: PointerId::Mouse,
                location: Location {
                    target: bevy::camera::RenderTarget::default()
                        .normalize(Some(window))
                        .unwrap(),
                    position,
                },
                action,
            });
            app.update();
        }
    };
    click(&mut app, Vec2::new(20., 20.));
    assert_eq!(app.world().resource::<Clicks>().0, [window]);
    app.world_mut().resource_mut::<Clicks>().0.clear();
    click(&mut app, Vec2::new(400., 300.));
    // A click that hits UI first also bubbles to the window.
    assert_eq!(app.world().resource::<Clicks>().0, [node, window]);
    app.world_mut().resource_mut::<Clicks>().0.clear();
    app.world_mut().entity_mut(node).insert(Pickable::IGNORE);
    click(&mut app, Vec2::new(400., 300.));
    assert_eq!(app.world().resource::<Clicks>().0, [window]);
}

fn mona_sans(app: &mut App) -> Handle<Font> {
    let root = std::env::var_os("BEVY_ASSETS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../bevy/assets")
        });
    let bytes = std::fs::read(root.join("fonts/MonaSans-VariableFont.ttf"))
        .expect("set BEVY_ASSETS to the Bevy assets directory");
    app.world_mut()
        .resource_mut::<Assets<Font>>()
        .add(Font::from_bytes(bytes))
}

fn sample(app: &mut App, font: TextFont) -> Entity {
    app.world_mut()
        .spawn((
            Text::new("Hamburgefonts"),
            TextLayout::no_wrap(),
            TextFont {
                font_size: FontSize::Px(32.),
                ..font
            },
        ))
        .id()
}

fn run_metrics(app: &App, text: Entity) -> (f32, Vec<i16>) {
    let block = app.world().get::<ComputedTextBlock>(text).unwrap();
    let line = block.buffer().lines().next().unwrap();
    let run = line.runs().next().unwrap();
    assert!(run.advance() > 0.);
    (run.advance(), run.normalized_coords().to_vec())
}

#[test]
#[ignore = "needs Bevy assets/fonts/MonaSans-VariableFont.ttf"]
fn font_query() {
    let mut app = ui();
    let font = mona_sans(&mut app);
    let texts = [FontWidth::CONDENSED, FontWidth::NORMAL, FontWidth::EXPANDED].map(|width| {
        sample(
            &mut app,
            TextFont {
                font: font.clone().into(),
                width,
                ..default()
            },
        )
    });
    app.update();
    let [narrow, normal, wide] = texts.map(|text| run_metrics(&app, text));
    assert!(narrow.0 < normal.0 && normal.0 < wide.0);
    assert_ne!(narrow.1, wide.1);
    // This face has weight and width axes but no italic axis. The font
    // resolver synthesizes italic by skewing the run, not by changing axes.
    let skew = |app: &App| {
        let block = app.world().get::<ComputedTextBlock>(texts[1]).unwrap();
        let line = block.buffer().lines().next().unwrap();
        line.runs().next().unwrap().synthesis().skew()
    };
    assert_eq!(skew(&app), None);
    app.world_mut().get_mut::<TextFont>(texts[1]).unwrap().style = FontStyle::Italic;
    app.update();
    assert!(skew(&app).is_some_and(|degrees| degrees != 0.));
    assert_eq!(run_metrics(&app, texts[1]).1, normal.1);
}

#[test]
#[ignore = "needs Bevy assets/fonts/MonaSans-VariableFont.ttf"]
fn font_weights() {
    let mut app = ui();
    let font = mona_sans(&mut app);
    let texts = [200, 300, 400, 500, 600, 700, 800, 900].map(|weight| {
        sample(
            &mut app,
            TextFont {
                font: font.clone().into(),
                weight: FontWeight(weight),
                ..default()
            },
        )
    });
    app.update();
    let metrics = texts.map(|text| run_metrics(&app, text));
    for pair in metrics.windows(2) {
        assert_ne!(pair[0].1, pair[1].1);
    }
    assert!(metrics[0].0 < metrics[7].0);
    let first_glyph = |text| {
        let layout = app.world().get::<TextLayoutInfo>(text).unwrap();
        layout.glyphs[0].atlas_info.texture
    };
    assert_ne!(first_glyph(texts[0]), first_glyph(texts[7]));
}

#[test]
#[ignore = "needs Bevy assets/fonts/MonaSans-VariableFont.ttf"]
fn font_variations() {
    let mut app = ui();
    let font = mona_sans(&mut app);
    let text = sample(&mut app, TextFont::default().with_font(font.clone()));
    let reference = sample(
        &mut app,
        TextFont {
            font: font.into(),
            width: FontWidth::EXPANDED,
            weight: FontWeight(700),
            ..default()
        },
    );
    app.update();
    let original = run_metrics(&app, text);
    let target = run_metrics(&app, reference);
    assert_ne!(original, target);
    app.world_mut()
        .get_mut::<TextFont>(text)
        .unwrap()
        .font_variations = FontVariations::builder()
        .set(FontVariationTag::WEIGHT, 700.)
        .set(FontVariationTag::WIDTH, 125.)
        .build();
    app.update();
    assert_eq!(run_metrics(&app, text), target);
    app.world_mut()
        .get_mut::<TextFont>(text)
        .unwrap()
        .font_variations = default();
    app.update();
    assert_eq!(run_metrics(&app, text), original);
}

#[test]
fn generic_font_families() {
    // Use the embedded font, not the host's system font catalogue. Removing
    // an unrelated asset forces Bevy to rebuild the family mappings.
    let mut app = ui();
    let copy = app
        .world_mut()
        .resource_mut::<Assets<Font>>()
        .add(Font::from_bytes(bevy::text::DEFAULT_FONT_DATA.to_vec()));
    app.update();
    let family = {
        let mut cx = app.world_mut().resource_mut::<FontCx>();
        let family = cx
            .collection
            .family_names()
            .find(|name| !name.starts_with("asset_id:"))
            .unwrap()
            .to_owned();
        cx.set_generic_family(GenericFontFamily::Monospace, &family)
            .unwrap();
        assert!(cx.set_monospace_family("No such family").is_err());
        family
    };
    let generic = FontSource::Generic(GenericFontFamily::Monospace);
    let direct = sample(&mut app, TextFont::default().with_family(family.clone()));
    let mapped = sample(
        &mut app,
        TextFont {
            font: generic.clone(),
            ..default()
        },
    );
    for remove in [false, true] {
        if remove {
            app.world_mut()
                .resource_mut::<Assets<Font>>()
                .remove(copy.id());
        }
        app.update();
        assert_eq!(
            app.world_mut()
                .resource_mut::<FontCx>()
                .get_family(&generic)
                .as_deref(),
            Some(family.as_str())
        );
        assert_eq!(run_metrics(&app, mapped), run_metrics(&app, direct));
    }
}
