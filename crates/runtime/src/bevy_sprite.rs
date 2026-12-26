//! Scene-authored UI sprites on the existing game camera, shared by Studio and Player.

use arcana_project::{
    bevy_sprite::{
        parse, AtlasSampler, Cursor, Flipbook, ImageMode, Shape, Sprite as Spec, StripTrigger,
        TextureFrame, TextureScale, TextureStrip, KIND,
    },
    Scene,
};
use bevy::{
    camera::{CameraUpdateSystems, RenderTarget},
    image::{ImageSampler, TextureAtlasBuilder},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::{FocusPolicy, UiScale, UiSystems, Val2},
    window::{PrimaryWindow, WindowRef},
};
use std::{collections::HashMap, f32::consts::TAU, time::Duration};
use arcana_project::bevy_sprite::PadIndicator;

/// Despawn this root on scene replacement to also remove its sprites.
#[derive(Component)]
pub struct SpriteRoot;

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (resolve_textures, animate_strips).chain());
    app.add_systems(Update, resolve_samples);
    app.add_systems(Update, update_pad_indicators);
    app.add_systems(
        PostUpdate,
        animate.after(CameraUpdateSystems).before(UiSystems::Layout),
    );
}

/// A single clipped layer below the HUD; scenes without sprites need no layer.
pub fn spawn(commands: &mut Commands, camera: Entity, scene: &Scene) -> Option<Entity> {
    let mut sprites = scene
        .entities
        .iter()
        .flat_map(|entity| &entity.components)
        .filter(|component| component.kind == KIND)
        .filter_map(|component| parse(&component.data))
        // Only the player owns its window cursor; never replace the editor's.
        .filter(|sprite| sprite.cursor_grid.is_none())
        .peekable();
    sprites.peek()?;
    let mut root = commands.spawn((
        SpriteRoot,
        UiTargetCamera(camera),
        GlobalZIndex(-1),
        Pickable::IGNORE,
        FocusPolicy::Pass,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            overflow: Overflow::clip(),
            ..default()
        },
    ));
    root.with_children(|parent| {
        for mut spec in sprites {
            let mut sprite = parent.spawn((
                Pickable::IGNORE,
                FocusPolicy::Pass,
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(50),
                    top: percent(50),
                    width: px(spec.size[0]),
                    height: px(spec.size[1]),
                    border_radius: if spec.shape == Shape::Circle {
                        BorderRadius::MAX
                    } else {
                        BorderRadius::ZERO
                    },
                    ..default()
                },
            ));
            let color = |[r, g, b, a]: [f32; 4]| Color::srgba(r, g, b, a);
            if let Some(book) = spec.flipbook.take() {
                let tint = color(spec.color);
                sprite.queue(move |mut entity: EntityWorldMut| {
                    insert_flipbook(&mut entity, book, tint);
                });
            } else if let Some(end) = spec.gradient {
                sprite.insert(BackgroundGradient::from(LinearGradient::to_right(vec![
                    color(spec.color).into(),
                    color(end).into(),
                ])));
            } else {
                sprite.insert(BackgroundColor(color(spec.color)));
                if spec.texture_scale.is_some() || spec.texture_atlas.is_some() {
                    let (paths, packing, index) = match spec.texture_atlas.take() {
                        Some(atlas) => (
                            atlas.paths,
                            Some((u32::from(atlas.padding), atlas.sampler)),
                            atlas.index,
                        ),
                        None => (vec![spec.texture.take().unwrap()], None, None),
                    };
                    let mode = spec.texture_scale.unwrap_or(TextureScale::FitCenter);
                    let target = Vec2::from(spec.size);
                    let image = ImageNode {
                        flip_x: spec.texture_flip_x,
                        flip_y: spec.texture_flip_y,
                        color: color(spec.texture_tint.unwrap_or([1.; 4])),
                        ..default()
                    };
                    sprite.queue(move |mut entity: EntityWorldMut| {
                        let server = entity.world().get_resource::<AssetServer>();
                        let inputs = paths.iter().map(|path| {
                            server.filter(|_| local_png(path)).map(|s| s.load(path.clone()))
                        }).collect();
                        entity.insert(PendingSamples {
                            paths, inputs, packing, index, mode, image, target,
                        });
                    });
                } else if let Some(path) = spec.texture.take() {
                    let (flip_x, flip_y) = (spec.texture_flip_x, spec.texture_flip_y);
                    let tint = color(spec.texture_tint.unwrap_or([1.; 4]));
                    let frame = spec.texture_frame;
                    let strip = spec.texture_strip;
                    sprite.queue(move |mut entity: EntityWorldMut| {
                        let Some(server) = entity.world().get_resource::<AssetServer>() else {
                            return;
                        };
                        if local_png(&path) {
                            let handle = if strip.is_some() {
                                server.load_builder().with_settings(|s: &mut bevy::image::ImageLoaderSettings| {
                                    s.sampler = bevy::image::ImageSampler::nearest();
                                }).load(path)
                            } else {
                                server.load(path)
                            };
                            entity.insert(PendingTexture {
                                image: ImageNode { flip_x, flip_y, color: tint, ..ImageNode::new(handle) },
                                frame,
                                strip,
                            });
                        }
                    });
                }
            }
            let moving = spec.cursor != Cursor::None
                || spec.velocity != [0.0; 2]
                || spec.spin != 0.0
                || spec.pulse.is_some();
            let mut motion = Motion {
                position: spec.position.into(),
                velocity: spec.velocity.into(),
                angle: spec.rotation,
                phase: 0.0,
                spec,
            };
            let transform = motion.step(0.0, Vec2::INFINITY, None);
            if let Some(input) = motion.spec.gamepad {
                sprite.insert(PadDisplay {
                    input,
                    rest: transform.translation,
                    color: color(motion.spec.color),
                });
            }
            sprite.insert(transform);
            if moving {
                sprite.insert(motion);
            }
        }
    });
    Some(root.id())
}

#[derive(Component)]
struct PadDisplay {
    input: PadIndicator,
    rest: Val2,
    color: Color,
}

fn update_pad_indicators(
    pads: Query<(Entity, &Gamepad)>,
    mut indicators: Query<(&PadDisplay, &mut UiTransform, &mut BackgroundColor)>,
) {
    use PadIndicator::*;
    // Never combine values from different devices. Prefer a device with live
    // input over an idle joystick interface exposed by some keyboards.
    let pad = pads.iter().max_by_key(|(id, pad)| {
        let active = pad.get_pressed().next().is_some()
            || pad.left_stick() != Vec2::ZERO || pad.right_stick() != Vec2::ZERO
            || [GamepadButton::LeftTrigger2, GamepadButton::RightTrigger2].iter()
                .any(|key| pad.get(*key).unwrap_or_default() > 0.);
        (active, *id)
    }).map(|(_, pad)| pad);
    for (display, mut transform, mut fill) in &mut indicators {
        let key = match display.input {
            LeftStick | RightStick => {
                let offset = pad.map_or(Vec2::ZERO, |pad| match display.input {
                    LeftStick => pad.left_stick(),
                    _ => pad.right_stick(),
                }) * 100.;
                if let (Val::Px(x), Val::Px(y)) = (display.rest.x, display.rest.y) {
                    transform.translation = Val2::px(x + offset.x, y - offset.y);
                }
                continue;
            }
            North => GamepadButton::North, South => GamepadButton::South,
            East => GamepadButton::East, West => GamepadButton::West,
            DPadRight => GamepadButton::DPadRight, DPadLeft => GamepadButton::DPadLeft,
            DPadUp => GamepadButton::DPadUp, DPadDown => GamepadButton::DPadDown,
            Start => GamepadButton::Start, Select => GamepadButton::Select,
            LeftThumb => GamepadButton::LeftThumb, RightThumb => GamepadButton::RightThumb,
            LeftTrigger => GamepadButton::LeftTrigger, RightTrigger => GamepadButton::RightTrigger,
            LeftTrigger2 => GamepadButton::LeftTrigger2, RightTrigger2 => GamepadButton::RightTrigger2,
        };
        let pressure = pad.map_or(0., |pad| {
            if matches!(key, GamepadButton::LeftTrigger2 | GamepadButton::RightTrigger2) {
                pad.get(key).unwrap_or_default().clamp(0., 1.)
            } else {
                f32::from(pad.pressed(key))
            }
        });
        fill.0 = display.color.mix(&Color::srgb(0.5, 0., 0.5), pressure);
    }
}

fn local_png(path: &str) -> bool {
    let files = bevy::asset::io::file::FileAssetReader::new("assets");
    let Ok(root) = files.root_path().canonicalize() else { return false };
    root.join(path).canonicalize().is_ok_and(|file| file.starts_with(root) && file.is_file())
}

#[derive(Component)]
struct PendingSamples {
    paths: Vec<String>,
    inputs: Vec<Option<Handle<Image>>>,
    packing: Option<(u32, AtlasSampler)>,
    index: Option<usize>,
    mode: TextureScale,
    image: ImageNode,
    target: Vec2,
}

// A contrasting border reveals cropping; the circle reveals nonuniform stretching.
fn sample_pattern(path: &str) -> Image {
    let (width, height) = if path.contains("banner") { (96, 32) } else { (32, 32) };
    let hue = path.bytes().fold(0u8, |h, b| h.wrapping_mul(31).wrapping_add(b));
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let dx = x as i32 - width as i32 / 2;
            let dy = y as i32 - height as i32 / 2;
            let pixel = if x.min(y).min(width - 1 - x).min(height - 1 - y) < 2 {
                [255, 190, 65, 255]
            } else if dx * dx + dy * dy < 100 {
                [238, 248, 255, 255]
            } else {
                [hue, 75, 255 - hue, 255]
            };
            pixels.extend_from_slice(&pixel);
        }
    }
    Image::new(
        Extent3d { width, height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    )
}

fn pack_samples(
    images: &Assets<Image>,
    handles: &[Handle<Image>],
    padding: u32,
    sampler: AtlasSampler,
) -> Option<(TextureAtlasLayout, Image)> {
    let mut builder = TextureAtlasBuilder::default();
    builder.initial_size(UVec2::splat(64)).padding(UVec2::splat(padding));
    for handle in handles {
        builder.add_texture(None, images.get(handle)?);
    }
    let (layout, _, mut atlas) = builder.build().ok()?;
    atlas.sampler = match sampler {
        AtlasSampler::Nearest => ImageSampler::nearest(),
        AtlasSampler::Linear => ImageSampler::linear(),
    };
    Some((layout, atlas))
}

fn sample_bounds(mode: TextureScale, source: Rect, target: Vec2) -> (Rect, Rect) {
    use TextureScale::*;
    let alignment = match mode {
        FitStart | FillStart => 0.,
        FitEnd | FillEnd => 1.,
        _ => 0.5,
    };
    let ratio = target / source.size();
    let full = Rect::from_corners(Vec2::ZERO, target);
    match mode {
        Stretch => (source, full),
        FitStart | FitCenter | FitEnd => {
            let size = source.size() * ratio.min_element();
            let start = (target - size) * alignment;
            (source, Rect::from_corners(start, start + size))
        }
        FillStart | FillCenter | FillEnd => {
            let size = target / ratio.max_element();
            let start = source.min + (source.size() - size) * alignment;
            (Rect::from_corners(start, start + size), full)
        }
    }
}

fn resolve_samples(
    mut commands: Commands,
    mut images: Option<ResMut<Assets<Image>>>,
    server: Option<Res<AssetServer>>,
    pending: Query<(Entity, &PendingSamples)>,
) {
    let Some(images) = images.as_deref_mut() else { return };
    // Sheet previews and individual cells can share a single packed image.
    let mut sheets = HashMap::new();
    for (entity, samples) in &pending {
        if samples.inputs.iter().flatten().any(|h| {
            !images.contains(h) && server.as_ref().is_some_and(|s| !s.load_state(h.id()).is_failed())
        }) {
            continue;
        }
        commands.entity(entity).remove::<PendingSamples>();
        let key = (&samples.paths, samples.packing);
        let sheet = sheets.entry(key).or_insert_with(|| {
            let handles: Vec<_> = samples.inputs.iter().zip(&samples.paths).map(|(input, path)| {
                input.as_ref().filter(|h| images.contains(*h)).cloned()
                    .unwrap_or_else(|| images.add(sample_pattern(path)))
            }).collect();
            if let Some((padding, sampler)) = samples.packing {
                let (layout, atlas) = pack_samples(images, &handles, padding, sampler)?;
                Some((images.add(atlas), layout.textures))
            } else {
                Some((handles[0].clone(), Vec::new()))
            }
        });
        let Some((handle, cells)) = sheet.as_ref() else { continue };
        let source = match samples.index {
            Some(i) => cells[i].as_rect(),
            None => Rect::from_corners(Vec2::ZERO, images.get(handle).unwrap().size_f32()),
        };
        let (crop, bounds) = sample_bounds(samples.mode, source, samples.target);
        commands.entity(entity).remove::<BackgroundColor>().with_child((
            Pickable::IGNORE,
            FocusPolicy::Pass,
            Node {
                position_type: PositionType::Absolute,
                left: px(bounds.min.x),
                top: px(bounds.min.y),
                width: px(bounds.width()),
                height: px(bounds.height()),
                ..default()
            },
            ImageNode { image: handle.clone(), rect: Some(crop), ..samples.image.clone() },
        ));
    }
}

#[derive(Component)]
struct PendingTexture {
    image: ImageNode,
    frame: Option<TextureFrame>,
    strip: Option<TextureStrip>,
}

#[derive(Component)]
struct StripPlayback {
    spec: TextureStrip,
    cell: u16,
    size: Vec2,
    timer: Timer,
}

impl StripPlayback {
    fn new(spec: TextureStrip, size: Vec2) -> Self {
        let mode = if spec.trigger.is_some() { TimerMode::Once } else { TimerMode::Repeating };
        let timer = Timer::from_seconds(1.0 / f32::from(spec.fps), mode);
        Self { spec, cell: spec.first, size, timer }
    }

    fn rect(&self) -> Rect {
        let min = Vec2::X * self.size.x * f32::from(self.cell);
        Rect::from_corners(min, min + self.size)
    }

    fn advance(&mut self, delta: Duration, trigger: bool) {
        if trigger {
            self.timer.reset();
        }
        // Upstream advances at most one cell even on a long frame.
        if self.timer.tick(delta).just_finished() {
            if self.cell == self.spec.last {
                self.cell = self.spec.first;
            } else {
                self.cell += 1;
                if self.spec.trigger.is_some() {
                    self.timer.reset();
                }
            }
        }
    }
}

fn animate_strips(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut strips: Query<(&mut StripPlayback, &mut ImageNode)>,
) {
    for (mut strip, mut image) in &mut strips {
        let trigger = strip.spec.trigger.is_some_and(|key| {
            keys.as_ref().is_some_and(|keys| keys.just_pressed(match key {
                StripTrigger::Left => KeyCode::ArrowLeft,
                StripTrigger::Right => KeyCode::ArrowRight,
            }))
        });
        strip.advance(time.delta(), trigger);
        let rect = strip.rect();
        if image.rect != Some(rect) {
            image.rect = Some(rect);
        }
    }
}

/// Keep the colored fallback until the image is available. Resize and recenter
/// together so asymmetric transparent margins move exactly like a Bevy sprite.
fn resolve_textures(
    mut commands: Commands,
    server: Option<Res<AssetServer>>,
    images: Option<Res<Assets<Image>>>,
    mut pending: Query<(
        Entity,
        &PendingTexture,
        &mut Node,
        &mut UiTransform,
        Option<&mut Motion>,
    )>,
) {
    let (Some(server), Some(images)) = (server, images) else {
        return;
    };
    for (entity, texture, mut node, mut transform, motion) in &mut pending {
        let handle = &texture.image.image;
        if let Some(image) = images.get(handle) {
            let mut node_image = texture.image.clone();
            let mut size = image.size().as_vec2();
            if let Some(spec) = texture.strip {
                if image.width() % u32::from(spec.cells) != 0 {
                    commands.entity(entity).remove::<PendingTexture>();
                    continue;
                }
                size.x /= f32::from(spec.cells);
                let strip = StripPlayback::new(spec, size);
                node_image.rect = Some(strip.rect());
                commands.entity(entity).insert(strip);
                // Scaling the UI transform also magnifies its antialiased
                // boundary. Size static pixel-art quads in screen pixels.
                if motion.is_none() {
                    size *= transform.scale;
                    transform.scale = Vec2::ONE;
                }
            }
            commands.entity(entity).remove::<BackgroundColor>().insert(node_image);
            if let Some(frame) = texture.frame {
                node.border = UiRect::all(px(frame.border));
                node.padding = UiRect::all(px(frame.padding));
                commands.entity(entity).insert(BorderColor::all(Color::WHITE)).remove::<PendingTexture>();
                continue;
            }
            if let Some(mut motion) = motion {
                motion.spec.size = size.to_array();
            }
            if let (Val::Px(w), Val::Px(h), Val::Px(x), Val::Px(y)) = (
                node.width, node.height, transform.translation.x, transform.translation.y,
            ) {
                transform.translation = Val2::px(x + (w - size.x) / 2., y + (h - size.y) / 2.);
            }
            node.width = px(size.x);
            node.height = px(size.y);
        } else if !server.load_state(handle.id()).is_failed() {
            continue;
        }
        commands.entity(entity).remove::<PendingTexture>();
    }
}

/// Pack validated rows side by side in one nearest-sampled sRGBA strip.
/// Only the ImageNode's source rectangle changes during playback.
fn insert_flipbook(entity: &mut EntityWorldMut, book: Flipbook, tint: Color) {
    let rows = &book.frames[0].rows;
    let (width, height) = (rows[0].len(), rows.len());
    let palette: Vec<_> = book
        .palette
        .iter()
        .map(|rgba| rgba.map(|v| (v * 255.0).round() as u8))
        .collect();
    let mut pixels = Vec::with_capacity(width * height * book.frames.len() * 4);
    for y in 0..height {
        for frame in &book.frames {
            for index in frame.rows[y].bytes() {
                let rgba = match index {
                    b'.' => [0; 4],
                    digit => palette[(digit - b'0') as usize],
                };
                pixels.extend_from_slice(&rgba);
            }
        }
    }
    let mut strip = Image::new(
        Extent3d {
            width: (width * book.frames.len()) as u32,
            height: height as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    strip.sampler = ImageSampler::nearest();
    let image = entity.world_scope(|world| world.resource_mut::<Assets<Image>>().add(strip));
    let size = Vec2::new(width as f32, height as f32);
    entity.insert(ImageNode {
        image,
        color: tint,
        flip_x: book.flip_x,
        flip_y: book.flip_y,
        image_mode: match book.image_mode {
            ImageMode::Stretch => NodeImageMode::Stretch,
            ImageMode::Tile { scale } => NodeImageMode::Tiled {
                tile_x: true,
                tile_y: true,
                stretch_value: scale,
            },
            ImageMode::Slice { border, scale } => NodeImageMode::Sliced(TextureSlicer {
                border: BorderRect::all(f32::from(border)),
                max_corner_scale: scale,
                ..default()
            }),
        },
        rect: Some(frame_rect(size, book.atlas_index.unwrap_or(0))),
        ..default()
    });
    if book.atlas_index.is_none() && !book.paused && book.frames.len() > 1 {
        entity.insert(Playback::new(&book, size));
    }
}

fn frame_rect(size: Vec2, frame: usize) -> Rect {
    let origin = Vec2::new(frame as f32 * size.x, 0.0);
    Rect::from_corners(origin, origin + size)
}

#[derive(Component)]
struct Playback {
    timer: Timer,
    size: Vec2,
    ends: Vec<Duration>,
}

impl Playback {
    fn new(book: &Flipbook, size: Vec2) -> Self {
        let mut total = Duration::ZERO;
        let mut ends = Vec::with_capacity(book.frames.len());
        for frame in &book.frames {
            total += Duration::from_millis(frame.ms.into());
            ends.push(total);
        }
        let mode = if book.repeat {
            TimerMode::Repeating
        } else {
            TimerMode::Once
        };
        Self {
            timer: Timer::new(total, mode),
            size,
            ends,
        }
    }

    fn tick(&mut self, delta: Duration) -> Rect {
        let elapsed = self.timer.tick(delta).elapsed();
        // Ignore the final boundary so a completed one-shot holds its last frame.
        let frame = self.ends[..self.ends.len() - 1].partition_point(|&end| end <= elapsed);
        frame_rect(self.size, frame)
    }
}

#[derive(Component)]
struct Motion {
    spec: Spec,
    position: Vec2,
    velocity: Vec2,
    angle: f32,
    phase: f32,
}

impl Motion {
    fn step(&mut self, dt: f32, viewport: Vec2, cursor: Option<Vec2>) -> UiTransform {
        let spec = &self.spec;
        let mut scale = spec.scale;
        if let Some(pulse) = spec.pulse {
            self.phase = (self.phase + pulse.hz * dt).fract();
            scale *= 1.0 + pulse.amplitude * (TAU * self.phase).sin();
        }
        self.position += self.velocity * dt;
        // Bevy's move_sprite keeps the overshoot and turns for the next frame.
        if let Some([min, max]) = spec.x_range {
            if self.position.x > max {
                self.velocity.x = -self.velocity.x.abs();
            } else if self.position.x < min {
                self.velocity.x = self.velocity.x.abs();
            }
        }
        self.angle = (self.angle + spec.spin * dt) % 360.0;
        if let Some(cursor) = cursor {
            let direction = cursor - self.position;
            match spec.cursor {
                Cursor::Follow => self.position = cursor + Vec2::from(spec.position),
                Cursor::Rotate if direction != Vec2::ZERO => {
                    self.angle = spec.rotation + direction.to_angle().to_degrees();
                }
                _ => {}
            }
        }
        let rotation = Rot2::degrees(self.angle);
        let half = Vec2::from(spec.size) * 0.5;
        if spec.bounce {
            let extent = if spec.shape == Shape::Circle {
                half
            } else {
                let (sin, cos) = rotation.sin_cos();
                half * cos.abs() + Vec2::new(half.y, half.x) * sin.abs()
            };
            let limit = viewport * 0.5 - extent * scale;
            reflect(&mut self.position.x, &mut self.velocity.x, limit.x);
            reflect(&mut self.position.y, &mut self.velocity.y, limit.y);
        }
        // Absolute left/top place the upper-left corner at the viewport center.
        let offset = self.position - half;
        UiTransform {
            translation: Val2::px(offset.x, offset.y),
            rotation,
            scale: Vec2::splat(scale),
        }
    }
}

fn reflect(position: &mut f32, velocity: &mut f32, limit: f32) {
    if limit <= 0.0 {
        *position = 0.0;
    } else if position.abs() > limit {
        // Fold all overshoot, even when a frame crosses the viewport more than once.
        let phase = (*position + limit).rem_euclid(4.0 * limit);
        *position = limit - (phase - 2.0 * limit).abs();
        if phase > 2.0 * limit {
            *velocity = -*velocity;
        }
    }
}

fn animate(
    time: Res<Time>,
    scale: Res<UiScale>,
    (primary, windows): (Query<Entity, With<PrimaryWindow>>, Query<&Window>),
    cameras: Query<(&Camera, &RenderTarget)>,
    roots: Query<(&UiTargetCamera, &Children), With<SpriteRoot>>,
    mut sprites: Query<(&mut Motion, &mut UiTransform)>,
    mut books: Query<(&mut Playback, &mut ImageNode)>,
) {
    for (target, children) in &roots {
        let Ok((camera, target)) = cameras.get(target.0) else {
            continue;
        };
        let Some(viewport) = camera.logical_viewport_rect().filter(|_| camera.is_active) else {
            continue;
        };
        let cursor = match target {
            RenderTarget::Window(WindowRef::Primary) => primary.single().ok(),
            RenderTarget::Window(WindowRef::Entity(entity)) => Some(*entity),
            _ => None,
        }
        .and_then(|entity| windows.get(entity).ok())
        .and_then(Window::cursor_position)
        .filter(|point| viewport.contains(*point))
        .map(|point| (point - viewport.center()) / scale.0);
        for &child in children {
            if let Ok((mut motion, mut transform)) = sprites.get_mut(child) {
                *transform = motion.step(time.delta_secs(), viewport.size() / scale.0, cursor);
            }
            if let Ok((mut playback, mut image)) = books.get_mut(child) {
                let rect = Some(playback.tick(time.delta()));
                if image.rect != rect {
                    image.rect = rect;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::{Component as SceneComponent, Entity as SceneEntity, EntityId};
    use bevy::input::{
        gamepad::{RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent, RawGamepadEvent},
        InputPlugin,
    };
    use serde_json::json;

    fn pad_test() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(InputPlugin)
            .add_systems(Update, update_pad_indicators);
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        (app, pad)
    }

    fn indicator(app: &mut App, input: PadIndicator, rest: Val2, color: Color) -> Entity {
        app.world_mut()
            .spawn((
                PadDisplay { input, rest, color },
                UiTransform::from_translation(rest),
                BackgroundColor(color),
            ))
            .id()
    }

    #[test]
    fn sticks_move_independently_from_their_authored_origins_and_recenter() {
        use GamepadAxis::*;
        let (mut app, pad) = pad_test();
        let left_rest = Val2::px(-158., 127.);
        let right_rest = Val2::px(142., 127.);
        let left = indicator(&mut app, PadIndicator::LeftStick, left_rest, Color::WHITE);
        let right = indicator(&mut app, PadIndicator::RightStick, right_rest, Color::WHITE);
        let move_sticks = |app: &mut App, values: [f32; 4]| {
            let axes = [LeftStickX, LeftStickY, RightStickX, RightStickY];
            for (axis, value) in axes.into_iter().zip(values) {
                app.world_mut().write_message(RawGamepadEvent::Axis(
                    RawGamepadAxisChangedEvent::new(pad, axis, value),
                ));
            }
            app.update();
        };
        let position = |app: &App, id| app.world().get::<UiTransform>(id).unwrap().translation;
        move_sticks(&mut app, [-0.5, 0.25, 0.75, -0.5]);
        app.update(); // Holding the sticks must not accumulate displacement.
        assert_eq!(position(&app, left), Val2::px(-208., 102.));
        assert_eq!(position(&app, right), Val2::px(217., 177.));
        move_sticks(&mut app, [0.; 4]);
        assert_eq!(position(&app, left), left_rest);
        assert_eq!(position(&app, right), right_rest);
    }

    #[test]
    fn trigger_pressure_blends_below_and_above_the_digital_threshold() {
        let (mut app, pad) = pad_test();
        let base = Color::srgb(0.2, 0.3, 0.4);
        let highlight = Color::srgb(0.5, 0., 0.5);
        let trigger = indicator(&mut app, PadIndicator::RightTrigger2, Val2::ZERO, base);
        let shoulder = indicator(&mut app, PadIndicator::RightTrigger, Val2::ZERO, base);
        let tint = |app: &App, id| app.world().get::<BackgroundColor>(id).unwrap().0;
        // Digital buttons stay pressed between Bevy's press and release thresholds.
        for (pressure, expected) in [(0.25, base), (0.875, highlight), (0.7, highlight), (0., base)] {
            for button in [GamepadButton::RightTrigger2, GamepadButton::RightTrigger] {
                app.world_mut().write_message(RawGamepadEvent::Button(
                    RawGamepadButtonChangedEvent::new(pad, button, pressure),
                ));
            }
            app.update();
            assert_eq!(tint(&app, trigger), base.mix(&highlight, pressure));
            assert_eq!(tint(&app, shoulder), expected);
        }
    }

    #[test]
    fn scale_modes_fit_the_destination_or_crop_the_source_without_stretching() {
        use TextureScale::*;
        let source = Rect::new(16., 10., 112., 42.);
        let target = Vec2::splat(96.);
        let full = Rect::new(0., 0., 96., 96.);
        assert_eq!(sample_bounds(Stretch, source, target), (source, full));
        for (fit, fill, offset) in [
            (FitStart, FillStart, 0.),
            (FitCenter, FillCenter, 32.),
            (FitEnd, FillEnd, 64.),
        ] {
            assert_eq!(
                sample_bounds(fit, source, target),
                (source, Rect::new(0., offset, 96., offset + 32.))
            );
            assert_eq!(
                sample_bounds(fill, source, target),
                (Rect::new(16. + offset, 10., 48. + offset, 42.), full)
            );
        }
    }

    #[test]
    fn atlas_packs_source_pixels_in_input_order_with_padding_and_sampler() {
        let mut images = Assets::default();
        let handles = [images.add(sample_pattern("a")), images.add(sample_pattern("b"))];
        for (padding, sampler, expected) in [
            (0, AtlasSampler::Nearest, ImageSampler::nearest()),
            (6, AtlasSampler::Linear, ImageSampler::linear()),
        ] {
            let (layout, sheet) = pack_samples(&images, &handles, padding, sampler).unwrap();
            assert_eq!(sheet.sampler, expected);
            assert_eq!(layout.textures.len(), handles.len());
            let delta = layout.textures[0].min.as_ivec2() - layout.textures[1].min.as_ivec2();
            assert!(delta.abs().max_element() >= 32 + padding as i32);
            for (rect, input) in layout.textures.iter().zip(&handles) {
                assert_eq!(rect.size(), UVec2::splat(32));
                assert_eq!(
                    sheet.get_color_at(rect.min.x + 3, rect.min.y + 3).unwrap(),
                    images.get(input).unwrap().get_color_at(3, 3).unwrap()
                );
            }
        }
    }

    #[test]
    fn sheet_preview_and_indexed_sprite_share_a_packed_image_without_local_assets() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>().add_systems(Update, resolve_samples);
        let camera = app.world_mut().spawn_empty().id();
        let mut scene = Scene::default();
        scene.entities.push(SceneEntity {
            id: EntityId("samples".into()),
            prefab: None,
            components: [
                json!({"paths":["a.png","b.png"]}),
                json!({"paths":["a.png","b.png"],"index":1}),
            ]
                .into_iter()
                .map(|atlas| SceneComponent {
                    kind: KIND.into(),
                    data: json!({"size":[64,64],"texture_atlas":atlas}),
                })
                .collect(),
        });
        let root = spawn(&mut app.world_mut().commands(), camera, &scene).unwrap();
        app.world_mut().flush();
        app.update();
        let world = app.world();
        let sprites = world.get::<Children>(root).unwrap();
        let image = |parent| {
            let child = world.get::<Children>(parent).unwrap()[0];
            world.get::<ImageNode>(child).unwrap()
        };
        let sheet = image(sprites[0]);
        let cell = image(sprites[1]);
        assert_eq!(sheet.image, cell.image);
        assert_eq!(sheet.rect.unwrap().size(), Vec2::splat(64.));
        assert_eq!(cell.rect.unwrap().size(), Vec2::splat(32.));
    }

    #[test]
    fn image_modes_use_frame_bounds_and_fixed_cells_skip_playback() {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        let mut data = json!({"flipbook":{
            "palette":[[1,0,0,1],[0,1,0,1]],
            "frames":[{"rows":["000","000","000"],"ms":50},
                      {"rows":["111","111","111"],"ms":50}],
            "image_mode":{"kind":"tile","scale":2.5}
        }});
        let mut tiled = world.spawn_empty();
        let book = parse(&data).unwrap().flipbook.unwrap();
        insert_flipbook(&mut tiled, book, Color::WHITE);
        let node = tiled.get::<ImageNode>().unwrap();
        assert_eq!(
            node.image_mode,
            NodeImageMode::Tiled {
                tile_x: true,
                tile_y: true,
                stretch_value: 2.5,
            }
        );
        assert_eq!(node.rect, Some(Rect::new(0., 0., 3., 3.)));
        let second = Rect::new(3., 0., 6., 3.);
        let mut playback = tiled.get_mut::<Playback>().unwrap();
        assert_eq!(playback.tick(Duration::from_millis(50)), second);

        data["flipbook"]["atlas_index"] = json!(1);
        data["flipbook"]["image_mode"] = json!({"kind":"slice","border":1,"scale":4});
        let mut sliced = world.spawn_empty();
        let book = parse(&data).unwrap().flipbook.unwrap();
        insert_flipbook(&mut sliced, book, Color::WHITE);
        let node = sliced.get::<ImageNode>().unwrap();
        assert_eq!(node.rect, Some(second));
        assert!(!sliced.contains::<Playback>());
        assert_eq!(
            node.image_mode,
            NodeImageMode::Sliced(TextureSlicer {
                border: BorderRect::all(1.),
                max_corner_scale: 4.,
                ..default()
            })
        );
    }

    #[test]
    fn strip_timing_wrap_and_independent_replay() {
        let mut strip = StripPlayback::new(TextureStrip {
            cells: 7, first: 1, last: 6, fps: 10, trigger: None,
        }, Vec2::splat(24.));
        for cell in [2, 3, 4, 5, 6, 1, 2] {
            strip.advance(Duration::from_secs_f32(0.1), false);
            assert_eq!(strip.cell, cell);
            assert_eq!(strip.rect().min.x, f32::from(cell) * 24.);
        }
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, animate_strips);
        let [left, right] = [(StripTrigger::Left, 10), (StripTrigger::Right, 20)].map(|(key, fps)| {
            let spec = TextureStrip { trigger: Some(key), fps, ..strip.spec };
            app.world_mut().spawn((StripPlayback::new(spec, strip.size), ImageNode::default())).id()
        });
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(0.05));
        for frame in 1..=16 {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.clear();
            if frame == 15 {
                keys.press(KeyCode::ArrowRight);
            }
            app.update();
            let cells = [left, right].map(|id| app.world().get::<StripPlayback>(id).unwrap().cell);
            let expected = [(frame / 2) % 6 + 1, if frame >= 15 { frame - 13 } else if frame >= 6 { 1 } else { frame + 1 }];
            assert_eq!(cells, [if frame >= 12 { 1 } else { expected[0] }, expected[1]]);
        }
    }

    #[test]
    fn bevy_sprite_layer_targets_existing_camera_and_cleans_up() {
        use bevy::camera::{RenderTargetInfo, Viewport};

        let mut app = App::new();
        app.add_plugins(plugin)
            .init_resource::<Time>()
            .init_resource::<Assets<Image>>()
            .insert_resource(UiScale(2.0));
        let world = app.world_mut();
        let mut window = Window::default();
        window.set_cursor_position(Some(Vec2::new(240.0, 110.0)));
        world.spawn((PrimaryWindow, window));
        let mut camera = Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::new(100, 50),
                physical_size: UVec2::splat(200),
                ..default()
            }),
            ..default()
        };
        camera.computed.target_info = Some(RenderTargetInfo {
            physical_size: UVec2::splat(400),
            ..default()
        });
        let camera = world.spawn((Camera3d::default(), camera)).id();
        let mut scene = Scene::default();
        assert!(spawn(&mut world.commands(), camera, &scene).is_none());
        scene.entities.push(SceneEntity {
            id: EntityId("circle".into()),
            prefab: None,
            components: vec![
                SceneComponent {
                    kind: KIND.into(),
                    data: json!({"shape":"circle","size":[50,50],"gradient":[1,0,0,1]}),
                },
                SceneComponent {
                    kind: KIND.into(),
                    data: json!({"cursor":"follow","size":[20,20],"texture":"branding/icon.png"}),
                },
                SceneComponent {
                    kind: KIND.into(),
                    data: json!({"color":[1,1,1,0.5],"flipbook":{
                        "palette":[[1,0.5,0,1],[0,0,1,0.5]],
                        "frames":[{"rows":[".0","11"],"ms":60},{"rows":["10","0."],"ms":90}],
                        "flip_x":true, "flip_y":true
                    }}),
                },
            ],
        });
        let root = spawn(&mut world.commands(), camera, &scene).unwrap();
        world.flush();
        assert_eq!(world.get::<UiTargetCamera>(root).unwrap().0, camera);
        assert_eq!(world.get::<Node>(root).unwrap().overflow, Overflow::clip());
        let child = world.get::<Children>(root).unwrap()[0];
        let node = world.get::<Node>(child).unwrap();
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!(node.border_radius, BorderRadius::MAX);
        assert!(world.get::<BackgroundGradient>(child).is_some());
        assert!(world.get::<Motion>(child).is_none());
        let follower = world.get::<Children>(root).unwrap()[1];
        assert!(world.get::<BackgroundColor>(follower).is_some());
        assert!(world.get::<PendingTexture>(follower).is_none());
        let animated = world.get::<Children>(root).unwrap()[2];
        let image = world.get::<ImageNode>(animated).unwrap();
        assert!(image.flip_x && image.flip_y);
        assert_eq!(image.color, Color::srgba(1.0, 1.0, 1.0, 0.5));
        assert_eq!(image.rect, Some(Rect::new(0., 0., 2., 2.)));
        let strip = world.resource::<Assets<Image>>().get(&image.image).unwrap();
        assert_eq!(strip.size(), UVec2::new(4, 2));
        assert_eq!(strip.sampler, ImageSampler::nearest());
        let orange = [255, 128, 0, 255];
        let blue = [0, 0, 255, 128];
        let clear = [0; 4];
        let expected = [clear, orange, blue, orange, blue, blue, orange, clear].concat();
        assert_eq!(strip.data.as_ref(), Some(&expected));
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(60));
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world.get::<ImageNode>(animated).unwrap().rect,
            Some(Rect::new(2., 0., 4., 2.))
        );
        assert_eq!(
            world.get::<UiTransform>(follower).unwrap().translation,
            Val2::px(10, -30)
        );
        world.despawn(root);
        assert!(world.get_entity(child).is_err());
        assert!(world.get_entity(follower).is_err());
        assert!(world.get_entity(animated).is_err());
        assert!(world.get_entity(camera).is_ok());
    }

    #[test]
    fn bevy_sprite_flipbook_variable_timing_repeat_stop_and_pause() {
        let mut book = parse(&json!({"flipbook":{
            "palette":[[1,1,1,1]],
            "frames":[{"rows":["0"],"ms":10},{"rows":["."],"ms":20},{"rows":["0"],"ms":30}]
        }}))
        .unwrap()
        .flipbook
        .unwrap();
        let mut looping = Playback::new(&book, Vec2::ONE);
        for (delta, frame) in [(9, 0.), (1, 1.), (19, 1.), (1, 2.), (30, 0.), (190, 1.)] {
            assert_eq!(looping.tick(Duration::from_millis(delta)).min.x, frame);
        }
        book.repeat = false;
        let mut once = Playback::new(&book, Vec2::ONE);
        assert_eq!(once.tick(Duration::from_millis(60)).min.x, 2.);
        assert_eq!(once.tick(Duration::from_secs(1)).min.x, 2.);

        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        let mut entity = world.spawn_empty();
        book.paused = true;
        insert_flipbook(&mut entity, book, Color::WHITE);
        assert!(entity.get::<Playback>().is_none());
        assert_eq!(
            entity.get::<ImageNode>().unwrap().rect,
            Some(Rect::new(0., 0., 1., 1.))
        );
    }

    #[test]
    fn bevy_sprite_x_range_matches_move_sprite_per_frame() {
        let spec = parse(&json!({"velocity":[150,0],"x_range":[-200,200]})).unwrap();
        let mut motion = Motion {
            position: spec.position.into(),
            velocity: spec.velocity.into(),
            angle: spec.rotation,
            phase: 0.0,
            spec,
        };
        // Land exactly at each limit, step beyond it, then exercise uneven frames.
        let boundaries = [4.0 / 3.0, 0.25, 0.125, 0.125, 8.0 / 3.0, 0.25, 0.125, 0.125];
        let varied = [0.016, 0.033, 0.008, 0.25, 0.0, 0.019].repeat(60);
        let mut x = 0.0;
        let mut right = true;
        for dt in boundaries.into_iter().chain(varied) {
            let transform = motion.step(dt, Vec2::splat(100.0), None);
            // Reference update from examples/2d/move_sprite.rs.
            if right {
                x += 150.0 * dt;
            } else {
                x -= 150.0 * dt;
            }
            if x > 200.0 {
                right = false;
            } else if x < -200.0 {
                right = true;
            }
            assert_eq!(motion.position, Vec2::new(x, 0.0));
            assert_eq!(motion.velocity.x, if right { 150.0 } else { -150.0 });
            assert_eq!(transform.translation, Val2::px(x - 32.0, -32.0));
        }
    }

    #[test]
    fn bevy_sprite_bounce_accounts_for_spin_scale_and_long_frames() {
        let mut motion = Motion {
            spec: Spec {
                size: [20.0, 10.0],
                spin: 90.0,
                scale: 2.0,
                bounce: true,
                ..default()
            },
            velocity: Vec2::new(50.0, -140.0),
            position: Vec2::ZERO,
            angle: 0.0,
            phase: 0.0,
        };
        motion.step(1.0, Vec2::splat(100.0), None);
        assert!(motion.position.abs_diff_eq(Vec2::new(30.0, -20.0), 0.001));
        assert_eq!(motion.velocity, Vec2::new(-50.0, -140.0));
        motion.step(1.0, Vec2::splat(5.0), None);
        assert_eq!(motion.position, Vec2::ZERO);
    }

    #[test]
    fn bevy_sprite_cursor_offsets_aim_and_pulse() {
        let mut motion = Motion {
            spec: parse(&json!({
                "cursor":"follow", "position":[12,0], "pulse":{"hz":1,"amplitude":0.5}
            }))
            .unwrap(),
            position: Vec2::ZERO,
            velocity: Vec2::ZERO,
            angle: 0.0,
            phase: 0.0,
        };
        let viewport = Vec2::splat(100.0);
        let transform = motion.step(0.25, viewport, Some(Vec2::new(-12.0, 10.0)));
        assert_eq!(transform.translation, Val2::px(-32, -22));
        assert_eq!(transform.scale, Vec2::splat(1.5));
        motion.spec.cursor = Cursor::Rotate;
        let aim = motion.step(0.0, viewport, Some(Vec2::new(0.0, 15.0)));
        assert!((aim.rotation.as_degrees() - 90.0).abs() < 0.001);
        assert_eq!(motion.step(0.0, viewport, None).rotation, aim.rotation);
    }
}
