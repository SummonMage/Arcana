//! Camera2d examples presented inside the scene's HUD, not over the editor.
use bevy::{
    asset::RenderAssetUsages,
    camera::{visibility::RenderLayers, RenderTarget},
    color::palettes::css::GRAY,
    core_pipeline::{
        mip_generation::{
            generate_mips_for_phase, MipGenerationJobs, MipGenerationPhaseId, MipGenerationPipelines,
        },
        schedule::Core2d,
        tonemapping::{DebandDither, Tonemapping},
    },
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    math::Affine2,
    post_process::bloom::{Bloom, BloomCompositeMode},
    prelude::*,
    render::{
        render_asset::RenderAssets,
        render_resource::{Extent3d, PipelineCache, TextureDimension, TextureFormat, TextureUsages},
        renderer::RenderContext,
        texture::GpuImage,
        Extract, RenderApp,
    },
    sprite::{Anchor, Text2dShadow},
    text::{LineBreak, TextBounds},
    window::{WindowCloseRequested, WindowRef, WindowResolution},
};

const MAIN: RenderLayers = RenderLayers::layer(23);
const EXTRA: RenderLayers = RenderLayers::layer(24);
const WIDTH: u32 = 800;
const HEIGHT: u32 = 450;
const BACKDROP: Color = Color::srgb(0.035, 0.055, 0.11);
const CYAN: Color = Color::srgb(0.28, 0.9, 1.);
const GOLD: Color = Color::srgb(1., 0.75, 0.25);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            animate,
            fit_canvas,
            fit_pixels.run_if(any_with_component::<PixelGrid>),
            paint.run_if(any_with_component::<Brush>),
            adjust_bloom.run_if(any_with_component::<Glow>),
            regenerate.run_if(any_with_component::<Mips>),
            close_secondary.run_if(any_with_component::<Secondary>),
        ),
    );
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render.add_systems(ExtractSchedule, extract_mips);
        render.add_systems(Core2d, downsample);
    }
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let setup: fn(&mut World, Entity, Entity) = match id {
        "bloom_2d" => bloom,
        "cpu_draw" => cpu_draw,
        "text2d" => text,
        "multi_window_text" => windows,
        "mesh2d_repeated_texture" => repeated,
        "pixel_grid_snap" => pixels,
        "dynamic_mip_generation" => mips,
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err() || !world.contains_resource::<Assets<Image>>() {
            return;
        }
        let (camera, target) = surface(world, root, WIDTH, HEIGHT, MAIN, -1);
        let canvas = world
            .spawn((
                ChildOf(root),
                ImageNode::new(target),
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .id();
        world.entity_mut(root).insert((Canvas(canvas), BackgroundColor(BACKDROP)));
        setup(world, root, camera);
    });
    true
}

#[derive(Component)]
struct Canvas(Entity);

fn fit_canvas(
    roots: Query<(&Canvas, &ComputedNode), (Without<PixelGrid>, Or<(Added<Canvas>, Changed<ComputedNode>)>)>,
    mut nodes: Query<&mut Node>,
) {
    for (canvas, layout) in &roots {
        let size = layout.size();
        if size.min_element() <= 0. {
            continue;
        }
        let extent = Vec2::new(WIDTH as f32, HEIGHT as f32);
        let fraction = extent * (size / extent).min_element() / size;
        if let Ok(mut node) = nodes.get_mut(canvas.0) {
            node.width = percent(100. * fraction.x);
            node.height = percent(100. * fraction.y);
            node.left = percent(50. * (1. - fraction.x));
            node.top = percent(50. * (1. - fraction.y));
        }
    }
}

fn surface(
    world: &mut World,
    root: Entity,
    width: u32,
    height: u32,
    layer: RenderLayers,
    order: isize,
) -> (Entity, Handle<Image>) {
    let mut image = Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
    image.sampler = ImageSampler::nearest();
    let handle = world.resource_mut::<Assets<Image>>().add(image);
    let camera = world
        .spawn((
            ChildOf(root),
            Camera2d,
            Camera {
                order,
                clear_color: ClearColorConfig::Custom(BACKDROP),
                ..default()
            },
            RenderTarget::Image(handle.clone().into()),
            layer,
        ))
        .id();
    (camera, handle)
}

fn label(world: &mut World, root: Entity, words: &str, x: f32, y: f32) -> Entity {
    world
        .spawn((
            ChildOf(root),
            MAIN,
            Text2d::new(words),
            TextFont::from_font_size(22.),
            Text2dShadow::default(),
            Transform::from_xyz(x, y, 5.),
        ))
        .id()
}

fn mesh(
    world: &mut World,
    root: Entity,
    shape: impl Into<Mesh>,
    material: ColorMaterial,
    x: f32,
) {
    let geometry = world.get_resource_or_init::<Assets<Mesh>>().add(shape);
    let color = world.get_resource_or_init::<Assets<ColorMaterial>>().add(material);
    world.spawn((
        ChildOf(root),
        MAIN,
        Mesh2d(geometry),
        MeshMaterial2d(color),
        Transform::from_xyz(x, 0., 0.),
    ));
}

#[derive(Component)]
struct Glow {
    readout: Entity,
}

fn bloom(world: &mut World, root: Entity, camera: Entity) {
    let readout = label(world, root, "", 0., -158.);
    world.entity_mut(readout).insert(TextFont::from_font_size(17.));
    world.get_mut::<Camera>(camera).unwrap().clear_color = ClearColorConfig::Custom(Color::BLACK);
    world.entity_mut(camera).insert((
        Tonemapping::TonyMcMapface,
        DebandDither::Enabled,
        Glow { readout },
        Bloom::default(),
    ));
    mesh(world, root, Circle::new(63.), ColorMaterial::from_color(Color::linear_rgb(12., 0.2, 1.)), -220.);
    mesh(world, root, RegularPolygon::new(76., 6), ColorMaterial::from_color(Color::linear_rgb(0.1, 2., 16.)), 220.);
    world.spawn((
        ChildOf(root),
        MAIN,
        Sprite::from_color(Color::linear_rgb(1., 8., 2.), Vec2::splat(94.)),
        Transform::from_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_4)),
    ));
}

fn adjust_bloom(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut cameras: Query<(Entity, &Glow, &mut Tonemapping, Option<&mut Bloom>)>,
    mut labels: Query<&mut Text2d>,
) {
    for (camera, glow, mut tonemapping, effect) in &mut cameras {
        if keys.just_pressed(KeyCode::KeyO) {
            *tonemapping = next_tonemap(*tonemapping);
        }
        let toggle = keys.just_pressed(KeyCode::Space);
        let status = match effect {
            Some(_) if toggle => {
                commands.entity(camera).remove::<Bloom>();
                "Space: Bloom off".to_owned()
            }
            Some(mut bloom) => {
                tune_bloom(&mut bloom, &keys, time.delta_secs());
                bloom_status(&bloom)
            }
            None if toggle => {
                let bloom = Bloom::default();
                let status = bloom_status(&bloom);
                commands.entity(camera).insert(bloom);
                status
            }
            None => "Space: Bloom off".to_owned(),
        };
        if let Ok(mut label) = labels.get_mut(glow.readout) {
            let text = format!("{status}    O: Tonemapping {:?}", *tonemapping);
            if label.0 != text {
                label.0 = text;
            }
        }
    }
}

pub(super) fn tune_bloom(bloom: &mut Bloom, keys: &ButtonInput<KeyCode>, dt: f32) {
    use KeyCode::*;
    let adjust = |value: &mut f32, up, down, step: f32, max| {
        if keys.pressed(down) {
            *value -= step;
        }
        if keys.pressed(up) {
            *value += step;
        }
        *value = value.clamp(0., max);
    };
    adjust(&mut bloom.intensity, KeyQ, KeyA, dt / 10., 1.);
    adjust(&mut bloom.low_frequency_boost, KeyW, KeyS, dt / 10., 1.);
    adjust(&mut bloom.low_frequency_boost_curvature, KeyE, KeyD, dt / 10., 1.);
    adjust(&mut bloom.high_pass_frequency, KeyR, KeyF, dt / 10., 1.);
    adjust(&mut bloom.prefilter.threshold, KeyY, KeyH, dt, f32::INFINITY);
    adjust(&mut bloom.prefilter.threshold_softness, KeyU, KeyJ, dt / 10., 1.);
    adjust(&mut bloom.scale.x, KeyI, KeyK, dt * 2., 16.);
    if keys.pressed(KeyT) {
        bloom.composite_mode = BloomCompositeMode::EnergyConserving;
    } else if keys.pressed(KeyG) {
        bloom.composite_mode = BloomCompositeMode::Additive;
    }
}

pub(super) fn bloom_status(bloom: &Bloom) -> String {
    let mode = match bloom.composite_mode {
        BloomCompositeMode::EnergyConserving => "Energy-conserving",
        BloomCompositeMode::Additive => "Additive",
    };
    format!(
        "Q/A: Intensity {:.2}    W/S: Low-frequency boost {:.2}\n\
         E/D: Boost curvature {:.2}    R/F: High-pass frequency {:.2}\n\
         Y/H: Threshold {:.2}    U/J: Threshold softness {:.2}\n\
         I/K: Horizontal scale {:.2}    T/G: Mode {mode}\nSpace: Bloom on",
        bloom.intensity, bloom.low_frequency_boost, bloom.low_frequency_boost_curvature,
        bloom.high_pass_frequency, bloom.prefilter.threshold, bloom.prefilter.threshold_softness,
        bloom.scale.x,
    )
}

fn next_tonemap(current: Tonemapping) -> Tonemapping {
    use Tonemapping::*;
    match current {
        Linear => AcesFitted,
        AcesFitted => AgX,
        AgX => BlenderFilmic,
        BlenderFilmic => Reinhard,
        Reinhard => ReinhardLuminance,
        ReinhardLuminance => SomewhatBoringDisplayTransform,
        SomewhatBoringDisplayTransform => TonyMcMapface,
        TonyMcMapface => KhronosPbrNeutral,
        None | KhronosPbrNeutral => Linear,
    }
}

fn rgba(side: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Image {
    let mut bytes = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            bytes.extend(pixel(x, y));
        }
    }
    Image::new(
        Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::all(),
    )
}

#[derive(Component, Default)]
struct Brush(u32);

fn disc() -> Image {
    let mut image = rgba(256, |x, y| {
        let r = Vec2::new(x as f32 - 128., y as f32 - 128.).length() / 128.;
        [250, 235, 205, ((1. - r) * 255.) as u8]
    });
    image.sampler = ImageSampler::nearest();
    image
}

fn paint_steps(image: &mut Image, brush: &mut Brush, steps: u32) {
    let Some(data) = image.data.as_mut() else { return };
    for _ in 0..steps {
        let t = brush.0 as f32;
        let p = Vec2::splat(128.) + Vec2::from_angle(t * 0.0123) * (127. * (t * 0.12345).sin());
        let i = 4 * (p.x as usize + 256 * p.y as usize);
        let colors = [[12, 36, 90], [227, 29, 84], [12, 171, 155], [110, 44, 204]];
        data[i..i + 3].copy_from_slice(&colors[(brush.0 as usize / 512) % colors.len()]);
        brush.0 = brush.0.wrapping_add(1);
    }
}

fn cpu_draw(world: &mut World, root: Entity, _: Entity) {
    let mut image = disc();
    let mut brush = Brush::default();
    paint_steps(&mut image, &mut brush, 2048);
    let handle = world.resource_mut::<Assets<Image>>().add(image);
    world.spawn((
        ChildOf(root),
        MAIN,
        Sprite::from_image(handle),
        Transform::from_scale(Vec3::splat(1.65)),
        brush,
    ));
}

fn paint(mut images: ResMut<Assets<Image>>, mut brushes: Query<(&Sprite, &mut Brush)>) {
    for (sprite, mut brush) in &mut brushes {
        if let Some(mut image) = images.get_mut(&sprite.image) {
            paint_steps(&mut image, &mut brush, 24);
        }
    }
}

fn repeated(world: &mut World, root: Entity, _: Entity) {
    for (x, name, mode) in [
        (-182., "Repeat", ImageAddressMode::Repeat),
        (182., "Clamp to edge", ImageAddressMode::ClampToEdge),
    ] {
        let mut tile = rgba(64, |u, v| {
            let diamond = u.abs_diff(32) + v.abs_diff(32);
            match diamond {
                0..=10 => [250, 188, 72, 255],
                11..=23 => [36, 179, 196, 255],
                26..=29 => [216, 231, 243, 255],
                _ => [29, 55, 100, 255],
            }
        });
        tile.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: mode,
            address_mode_v: mode,
            ..ImageSamplerDescriptor::linear()
        });
        let texture = world.resource_mut::<Assets<Image>>().add(tile);
        let material = ColorMaterial {
            texture: Some(texture),
            uv_transform: Affine2::from_scale(Vec2::new(2., 3.)),
            ..default()
        };
        mesh(world, root, Rectangle::new(280., 280.), material, x);
        label(world, root, name, x, 173.);
    }
}

#[derive(Component)]
enum Motion {
    Translate,
    Rotate,
    Scale,
    Spin,
}

fn text(world: &mut World, root: Entity, _: Entity) {
    for (x, name, motion) in [
        (-236., "Translation", Motion::Translate),
        (0., "Rotation", Motion::Rotate),
        (236., "Scale", Motion::Scale),
    ] {
        let id = label(world, root, name, x, 72.);
        world.entity_mut(id).insert((motion, TextColor(CYAN), TextFont::from_font_size(31.)));
    }
    for (name, anchor) in [("Top right ", Anchor::TOP_RIGHT), (" Bottom left", Anchor::BOTTOM_LEFT)] {
        let id = label(world, root, name, 0., 168.);
        world.entity_mut(id).insert((anchor, TextColor(GOLD)));
    }
    for (x, mode, name) in [
        (-175., LineBreak::WordBoundary, "Word boundaries keep whole words together within the box."),
        (175., LineBreak::AnyCharacter, "Character wrapping can split even extraordinarilylongwords."),
    ] {
        world.spawn((
            ChildOf(root),
            MAIN,
            Sprite::from_color(Color::srgb(0.1, 0.18, 0.29), Vec2::new(308., 146.)),
            Transform::from_xyz(x, -103., 0.),
        ));
        let id = label(world, root, name, x, -103.);
        world.entity_mut(id).insert((
            TextBounds::new(264., 128.),
            TextLayout::new(Justify::Center, mode),
        ));
    }
}

fn animate(time: Res<Time>, mut items: Query<(&Motion, &mut Transform)>) {
    let t = time.elapsed_secs();
    for (motion, mut transform) in &mut items {
        match *motion {
            Motion::Translate => transform.translation.x = -236. + t.sin() * 42.,
            Motion::Rotate => transform.rotation = Quat::from_rotation_z(t.sin() * 0.65),
            Motion::Scale => transform.scale = Vec3::splat(1. + 0.4 * t.sin()),
            Motion::Spin => transform.rotate_z(time.delta_secs()),
        }
    }
}

const GRID: UVec2 = UVec2::new(160, 90);

#[derive(Component)]
struct PixelGrid {
    outer: Entity,
}

// The two 16×12 pixel birds use the same mask with the dark and light grays swapped.
// Keep it local so a studio project doesn't need the upstream example asset directory.
fn pixel_bird(body: u8, wing: u8) -> Image {
    let mask = concat!(
        "........BBB.....",
        ".......BB.BB....",
        "..BBBB.BBBBmmm..",
        "...BBBBBBBBm.m..",
        "....BBBBBBBBmmm.",
        "...BBBBBBBBBmWWW",
        ".BBBBBBBBBBBmW.W",
        "BBBBBBBBBBBBmWWW",
        "......BBBBBBmW.W",
        "......BBBBBmWW..",
        ".....BBBBBWWW...",
        "...BBBBB........",
    );
    let bytes = mask.bytes().flat_map(|pixel| {
        let shade = match pixel {
            b'B' => body,
            b'W' => wing,
            b'm' => 117,
            _ => return [0; 4],
        };
        [shade, shade, shade, 255]
    }).collect();
    let mut image = Image::new(
        Extent3d { width: 16, height: 12, depth_or_array_layers: 1 },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::all(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

fn pixel_scale(size: UVec2) -> f32 {
    // A target smaller than the grid clips at 1× instead of dividing by zero.
    1. / (size / GRID).min_element().max(1) as f32
}

fn pixels(world: &mut World, root: Entity, outer: Entity) {
    let (inner, target) = surface(world, root, GRID.x, GRID.y, EXTRA, -2);
    world.entity_mut(inner).insert(Msaa::Off);
    world.get_mut::<Camera>(inner).unwrap().clear_color = ClearColorConfig::Custom(GRAY.into());
    world.entity_mut(outer).insert((
        Msaa::Off,
        Projection::Orthographic(OrthographicProjection {
            scale: pixel_scale(UVec2::new(WIDTH, HEIGHT)),
            ..OrthographicProjection::default_2d()
        }),
    ));
    world.entity_mut(root).insert(PixelGrid { outer });
    world.spawn((ChildOf(root), MAIN, Sprite::from_image(target)));
    for (layer, y, bird) in [(EXTRA, 20., pixel_bird(195, 40)), (MAIN, -20., pixel_bird(40, 195))] {
        let image = world.resource_mut::<Assets<Image>>().add(bird);
        world.spawn((
            ChildOf(root),
            layer,
            Sprite::from_image(image),
            Transform::from_xyz(-45., y, 2.),
            Motion::Spin,
        ));
    }
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Capsule2d::default());
    let material = world.resource_mut::<Assets<ColorMaterial>>().add(Color::BLACK);
    world.spawn((
        ChildOf(root),
        EXTRA,
        Mesh2d(mesh),
        MeshMaterial2d(material),
        Transform::from_xyz(25., 0., 2.).with_scale(Vec3::splat(32.)),
        Motion::Spin,
    ));
}

// The HUD can target an editor viewport or an offscreen preview image. Keep the
// outer pass at its physical size: stretching a fixed 800×450 image blurs both layers.
fn fit_pixels(
    roots: Query<(&PixelGrid, &ComputedNode, Option<&UiTargetCamera>)>,
    cameras: Query<(&Camera, &RenderTarget)>,
    mut projections: Query<&mut Projection>,
    mut images: ResMut<Assets<Image>>,
) {
    for (grid, layout, ui_camera) in &roots {
        let size = ui_camera.and_then(|ui| cameras.get(ui.entity()).ok())
            .and_then(|(camera, target)| {
                camera.viewport.as_ref().map(|view| view.physical_size)
                    .or_else(|| images.get(target.as_image()?).map(Image::size))
                    .or_else(|| camera.physical_viewport_size())
            })
            .unwrap_or_else(|| layout.size().as_uvec2());
        let Ok((_, target)) = cameras.get(grid.outer) else { continue };
        let Some(handle) = target.as_image() else { continue };
        if size.min_element() == 0 || images.get(handle).is_none_or(|image| image.size() == size) {
            continue;
        }
        let Ok(mut projection) = projections.get_mut(grid.outer) else { continue };
        let Projection::Orthographic(projection) = &mut *projection else { continue };
        projection.scale = pixel_scale(size);
        images.get_mut(handle).unwrap().resize(Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        });
    }
}

#[derive(Component)]
struct Secondary;

fn windows(world: &mut World, root: Entity, _: Entity) {
    let secondary = world
        .spawn((
            ChildOf(root),
            Secondary,
            Window {
                title: "Text at 2x".into(),
                resolution: WindowResolution::new(WIDTH, HEIGHT).with_scale_factor_override(2.),
                ..default()
            },
            Transform::default(),
            Visibility::default(),
        ))
        .id();
    let camera = world
        .spawn((
            ChildOf(secondary),
            Camera2d,
            EXTRA,
            RenderTarget::Window(WindowRef::Entity(secondary)),
        ))
        .id();
    for (parent, name, layer) in [
        (root, "Primary", MAIN),
        (secondary, "Secondary", EXTRA),
    ] {
        let id = label(world, parent, &format!("Text2d: {name}"), 0., 24.);
        world.entity_mut(id).insert((layer, TextColor(GOLD)));
        let mut ui = world.spawn((
            ChildOf(parent),
            Node {
                position_type: PositionType::Absolute,
                left: px(12.),
                bottom: px(12.),
                ..default()
            },
            Text::new(format!("UI: {name}")),
            TextFont::from_font_size(22.),
            Pickable::IGNORE,
        ));
        if parent == secondary {
            ui.insert(UiTargetCamera(camera));
        }
    }
    let id = label(world, root, "Text2d: both windows", 0., -24.);
    world.entity_mut(id).insert((RenderLayers::from_layers(&[23, 24]), TextColor(CYAN)));
}

fn close_secondary(
    mut commands: Commands,
    requests: Option<MessageReader<WindowCloseRequested>>,
    windows: Query<(), With<Secondary>>,
) {
    let Some(mut requests) = requests else { return };
    for request in requests.read() {
        if windows.contains(request.window) {
            commands.entity(request.window).try_despawn();
        }
    }
}

const PHASE: MipGenerationPhaseId = MipGenerationPhaseId(0x4152_4332);

#[derive(Component, Clone, Copy)]
struct Mips {
    side: u32,
    enabled: bool,
    reversed: bool,
}

#[derive(Component)]
struct MipPreview(Entity);

fn source(settings: &Mips) -> Image {
    let side = settings.side;
    let mut image = rgba(side, |x, y| {
        let p = Vec2::new(x as f32, y as f32) * 2. / side as f32 - Vec2::ONE;
        if p.length_squared() > 1. {
            [0; 4]
        } else if (p.length_squared() < 0.25) ^ settings.reversed {
            [245, 104, 14, 255]
        } else {
            [4, 98, 215, 255]
        }
    });
    // Upload the top level only with blank lower levels for Bevy's compute pass.
    let levels = side.ilog2() + 1;
    let pixels: u32 = (0..levels).map(|level| (side >> level).pow(2)).sum();
    image.data.as_mut().unwrap().resize((pixels * 4) as usize, 0);
    image.texture_descriptor.format = TextureFormat::Rgba8Unorm;
    image.texture_descriptor.usage |= TextureUsages::STORAGE_BINDING;
    image.texture_descriptor.mip_level_count = levels;
    image.sampler = ImageSampler::linear();
    image
}

fn mips(world: &mut World, root: Entity, _: Entity) {
    let settings = Mips { side: 256, enabled: true, reversed: false };
    let image = world.resource_mut::<Assets<Image>>().add(source(&settings));
    let mut x = -340.;
    for level in 0..5 {
        let side = 256. / (1 << level) as f32;
        let id = world.spawn((
            ChildOf(root),
            MAIN,
            MipPreview(root),
            Sprite { image: image.clone(), custom_size: Some(Vec2::splat(side)), ..default() },
            Transform::from_xyz(x + side * 0.5, 20., 0.),
        )).id();
        if level == 0 {
            world.entity_mut(id).insert(settings);
        }
        label(world, root, &format!("{side}px"), x + side * 0.5, -138.);
        x += side + 44.;
    }
    label(world, root, "M: mipmaps    R: recolor    Left / Right: source size", 0., -190.);
}

fn regenerate(
    keys: Res<ButtonInput<KeyCode>>,
    mut images: ResMut<Assets<Image>>,
    mut sources: Query<(&mut Mips, &MipPreview)>,
    mut previews: Query<(&MipPreview, &mut Sprite)>,
) {
    for (mut settings, source_preview) in &mut sources {
        if keys.just_pressed(KeyCode::KeyM) {
            settings.enabled = !settings.enabled;
        } else if keys.just_pressed(KeyCode::KeyR) {
            settings.reversed = !settings.reversed;
        } else if keys.just_pressed(KeyCode::ArrowRight) {
            settings.side = (settings.side * 2).min(512);
        } else if keys.just_pressed(KeyCode::ArrowLeft) {
            settings.side = (settings.side / 2).max(64);
        } else {
            continue;
        }
        // Bevy caches the mip bind groups by image ID; a resized or recolored
        // source needs a fresh ID, shared by all previews of this root.
        let image = images.add(source(&settings));
        for (preview, mut sprite) in &mut previews {
            if preview.0 == source_preview.0 {
                sprite.image = image.clone();
            }
        }
    }
}

fn extract_mips(sources: Extract<Query<(&Mips, &Sprite)>>, mut jobs: ResMut<MipGenerationJobs>) {
    for (settings, sprite) in &sources {
        if settings.enabled {
            jobs.add(PHASE, sprite.image.id());
        }
    }
}

fn downsample(
    jobs: Res<MipGenerationJobs>,
    cache: Res<PipelineCache>,
    pipelines: Option<Res<MipGenerationPipelines>>,
    images: Res<RenderAssets<GpuImage>>,
    mut context: RenderContext,
) {
    if let Some(pipelines) = pipelines {
        generate_mips_for_phase(PHASE, &jobs, &cache, &pipelines, &images, &mut context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_bloom_controls_use_the_examples_rates_and_limits() {
        use KeyCode::*;
        let mut bloom = Bloom::default();
        let mut keys = ButtonInput::default();
        for key in [KeyA, KeyS, KeyD, KeyF, KeyG, KeyH, KeyJ, KeyK] {
            keys.press(key);
        }
        tune_bloom(&mut bloom, &keys, 20.);
        assert_eq!(bloom.composite_mode, BloomCompositeMode::Additive);
        assert_eq!(bloom.scale, Vec2::Y);
        keys.reset_all();
        for key in [KeyQ, KeyW, KeyE, KeyR, KeyT, KeyY, KeyU, KeyI] {
            keys.press(key);
        }
        tune_bloom(&mut bloom, &keys, 2.);
        assert_eq!(bloom.composite_mode, BloomCompositeMode::EnergyConserving);
        assert_eq!(bloom.prefilter.threshold, 2.);
        assert_eq!(bloom.scale, Vec2::new(4., 1.));
        let normalized = |b: &Bloom| [
            b.intensity, b.low_frequency_boost, b.low_frequency_boost_curvature,
            b.high_pass_frequency, b.prefilter.threshold_softness,
        ];
        assert_eq!(normalized(&bloom), [0.2; 5]);
        tune_bloom(&mut bloom, &keys, 20.);
        assert_eq!(normalized(&bloom), [1.; 5]);
        assert_eq!(bloom.scale, Vec2::new(16., 1.));
    }

    #[test]
    fn bloom_toggles_back_to_defaults_and_tonemapping_works_while_off() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<ButtonInput<KeyCode>>();
        let root = world.spawn_empty().id();
        let camera = world.spawn((Camera2d, ChildOf(root))).id();
        bloom(&mut world, root, camera);
        let readout = world.get::<Glow>(camera).unwrap().readout;
        world.get_mut::<Bloom>(camera).unwrap().intensity = 1.;
        let press = |world: &mut World, key| {
            let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(key);
            world.run_system_once(adjust_bloom).unwrap();
        };
        press(&mut world, KeyCode::Space);
        assert!(world.get::<Bloom>(camera).is_none());
        assert!(world.get::<Text2d>(readout).unwrap().0.contains("Bloom off"));
        press(&mut world, KeyCode::KeyO);
        assert_eq!(world.get::<Tonemapping>(camera), Some(&Tonemapping::KhronosPbrNeutral));
        press(&mut world, KeyCode::Space);
        assert_eq!(world.get::<Bloom>(camera).unwrap().intensity, Bloom::default().intensity);
        assert!(world.get::<Text2d>(readout).unwrap().0.contains("KhronosPbrNeutral"));
        world.despawn(root);
        assert!(world.get_entity(camera).is_err());
        assert!(world.get_entity(readout).is_err());
    }

    #[test]
    fn drawing_preserves_the_discs_alpha() {
        let mut image = disc();
        let before = image.data.clone().unwrap();
        paint_steps(&mut image, &mut Brush::default(), 512);
        let after = image.data.unwrap();
        assert!(before != after);
        assert!(before.chunks_exact(4).zip(after.chunks_exact(4)).all(|(a, b)| a[3] == b[3]));
    }

    #[test]
    fn all_levels_are_allocated_but_only_the_top_is_painted() {
        let image = source(&Mips { side: 4, enabled: true, reversed: false });
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
        let bytes = image.data.unwrap();
        assert_eq!(bytes.len(), 4 * (16 + 4 + 1));
        assert!(bytes[..64].iter().any(|&x| x != 0));
        assert!(bytes[64..].iter().all(|&x| x == 0));
    }

    #[test]
    fn pixel_grid_resizes_the_outer_view_only_and_rotates_both_layers() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<ColorMaterial>>()
            .init_resource::<Time>()
            .add_systems(Update, (animate, fit_pixels));
        let world = app.world_mut();
        let host = world.spawn(Camera2d).id();
        let root = world.spawn((Node::default(), UiTargetCamera(host))).id();
        assert!(spawn("pixel_grid_snap", root, &mut world.commands()));
        world.flush();
        let outer = world.query::<&ImageNode>().single(world).unwrap().image.clone();
        let grid = world.get::<PixelGrid>(root).unwrap().outer;
        let mut rotating = world.query_filtered::<&Transform, With<Motion>>();
        let mut low = world.query::<&RenderTarget>();
        for (size, zoom) in [
            (UVec2::new(1024, 768), 6.),
            (UVec2::new(1920, 360), 4.),
            (UVec2::new(64, 48), 1.),
        ] {
            app.world_mut().get_mut::<Camera>(host).unwrap().viewport = Some(bevy::camera::Viewport {
                physical_size: size,
                ..default()
            });
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(100));
            app.update();
            let world = app.world();
            let projection = world.get::<Projection>(grid).unwrap();
            let Projection::Orthographic(ortho) = projection else { panic!() };
            assert_eq!(ortho.scale, 1. / zoom);
            assert_eq!(world.get::<RenderTarget>(grid).unwrap().as_image(), Some(&outer));
            let images = world.resource::<Assets<Image>>();
            assert_eq!(images.get(&outer).unwrap().size(), size);
            let inner = low.iter(world).filter_map(RenderTarget::as_image).find(|h| **h != outer).unwrap();
            assert_eq!(images.get(inner).unwrap().size(), GRID);
            assert_eq!(rotating.iter(world).count(), 3);
            assert!(rotating.iter(world).all(|t| t.rotation != Quat::IDENTITY));
        }
        app.world_mut().despawn(root);
        assert!(app.world().get_entity(grid).is_err());
        assert!(app.world().get::<Camera>(host).is_some());
    }

    #[test]
    fn views_and_secondary_window_die_with_the_root() {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<ColorMaterial>>();
        for id in [
            "bloom_2d", "cpu_draw", "text2d", "multi_window_text", "mesh2d_repeated_texture",
            "pixel_grid_snap", "dynamic_mip_generation",
        ] {
            let root = world.spawn((Node::default(), Transform::default())).id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            assert!(world.get::<Canvas>(root).is_some(), "{id}");
            assert_eq!(world.query::<&Window>().iter(&world).count(), usize::from(id == "multi_window_text"));
            let children = world.query_filtered::<Entity, With<ChildOf>>().iter(&world).collect::<Vec<_>>();
            assert!(!children.is_empty());
            world.despawn(root);
            world.flush();
            assert!(children.into_iter().all(|child| world.get_entity(child).is_err()), "{id}");
        }
    }
}
