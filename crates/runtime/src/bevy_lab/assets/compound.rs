//! A box scene and its labeled sprite assets live in one immutable RON file.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    asset::{
        io::{embedded::EmbeddedAssetRegistry, Reader},
        AssetLoader, LoadContext, LoadState, VisitAssetDependencies,
    },
    prelude::*,
    ui::{RelativeCursorPosition, Val2},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

const ID: &str = "asset_saving_with_subassets";
const SUFFIX: &str = ".arcana-boxes.ron";
const MAX_BOXES: usize = 128;

#[derive(VisitAssetDependencies, Clone, Debug, Serialize, Deserialize)]
struct BoxSprite {
    center: [f32; 2],
    hue: f32,
    #[dependency]
    #[serde(skip)]
    image: Option<Handle<Image>>,
}

impl BoxSprite {
    fn color(&self) -> Color {
        Color::hsl(self.hue, 0.8, 0.65)
    }
}

#[derive(Asset, TypePath)]
struct BoxScene {
    #[dependency]
    sprites: Vec<BoxSprite>,
}

#[derive(Default, TypePath)]
struct SceneLoader;

impl AssetLoader for SceneLoader {
    type Asset = BoxScene;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> io::Result<BoxScene> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let mut sprites: Vec<BoxSprite> = ron::de::from_bytes(&bytes).map_err(io::Error::other)?;
        if sprites.len() > MAX_BOXES
            || sprites.iter().any(|sprite| {
                !sprite.hue.is_finite() || !sprite.center.iter().all(|v| (0.0..=1.0).contains(v))
            })
        {
            return Err(io::Error::other("Invalid box scene"));
        }
        for (i, sprite) in sprites.iter_mut().enumerate() {
            // Solid boxes need only one texel. Address each independently as `#box-N`.
            let mut image = Image::default();
            image
                .set_color_at(0, 0, sprite.color())
                .map_err(io::Error::other)?;
            sprite.image = Some(context.add_labeled_asset(label(i), image));
        }
        Ok(BoxScene { sprites })
    }

    fn extensions(&self) -> &[&str] {
        &["arcana-boxes.ron"]
    }
}

fn label(index: usize) -> String {
    format!("box-{index}")
}

fn latest(directory: &Path) -> io::Result<Option<u64>> {
    let mut last = None;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(number) = name
            .to_str()
            .and_then(|s| s.strip_suffix(SUFFIX))
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        if name == format!("{number}{SUFFIX}").as_str() && entry.file_type()?.is_file() {
            last = last.max(Some(number));
        }
    }
    Ok(last)
}

fn save(directory: &Path, sprites: &[BoxSprite]) -> io::Result<u64> {
    let bytes = ron::ser::to_string(sprites).map_err(io::Error::other)?;
    fs::create_dir_all(directory)?;
    let mut number = latest(directory)?.unwrap_or_default();
    loop {
        number = number
            .checked_add(1)
            .ok_or_else(|| io::Error::other("No free save number"))?;
        let path = directory.join(format!("{number}{SUFFIX}"));
        match File::create_new(&path) {
            Ok(mut file) => {
                if let Err(error) = file
                    .write_all(bytes.as_bytes())
                    .and_then(|_| file.sync_all())
                {
                    let _ = fs::remove_file(path);
                    return Err(error);
                }
                return Ok(number);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

// Only expose the selected snapshot to Bevy, not the surrounding data directory.
fn reload(
    directory: &Path,
    registry: &EmbeddedAssetRegistry,
    server: &AssetServer,
) -> io::Result<(u64, Handle<BoxScene>)> {
    let number = latest(directory)?.ok_or_else(|| io::Error::other("No saved scenes"))?;
    let name = format!("{number}{SUFFIX}");
    let path = directory.join(&name);
    let bytes = fs::read(&path)?;
    let source = format!("{ID}/{name}");
    registry.insert_asset(path, Path::new(&source), bytes);
    Ok((number, server.load(format!("embedded://{source}"))))
}

#[derive(Component)]
struct Canvas {
    directory: Option<PathBuf>,
    sprites: Vec<BoxSprite>,
    dragging: Option<(usize, Vec2)>,
    pending: Option<(u64, Handle<BoxScene>)>,
    status: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    if !app.world().contains_resource::<AssetServer>() {
        return;
    }
    app.init_asset::<BoxScene>()
        .init_asset_loader::<SceneLoader>()
        .add_systems(
            Update,
            (edit, draw).chain().run_if(any_with_component::<Canvas>),
        );
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != ID {
        return false;
    }
    let status = commands
        .spawn((
            Text::new("Left: add / drag     Right: change hue     F5: save     F6 / R: reload"),
            TextFont {
                font_size: FontSize::Px(15.0),
                ..default()
            },
            Node {
                position_type: PositionType::Absolute,
                left: percent(8),
                top: percent(82),
                max_width: percent(84),
                ..default()
            },
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Canvas {
            directory: super::saving::data_directory().map(|path| path.with_file_name(ID)),
            sprites: vec![
                BoxSprite {
                    center: [0.35, 0.4],
                    hue: 174.0,
                    image: None,
                },
                BoxSprite {
                    center: [0.65, 0.6],
                    hue: 37.0,
                    image: None,
                },
            ],
            dragging: None,
            pending: None,
            status,
        },
        Node {
            position_type: PositionType::Absolute,
            left: percent(8),
            top: percent(16),
            width: percent(84),
            height: percent(64),
            overflow: Overflow::clip(),
            ..default()
        },
        RelativeCursorPosition::default(),
        BackgroundColor(Color::srgb(0.09, 0.13, 0.19)),
        ChildOf(root),
    ));
    true
}

const HALF_SIZE: Vec2 = Vec2::new(0.085, 0.11);

impl Canvas {
    fn paint(&mut self, point: Vec2, mouse: &ButtonInput<MouseButton>, delta: f32) {
        let hit = self.sprites.iter().rposition(|sprite| {
            (point - Vec2::from(sprite.center))
                .abs()
                .cmple(HALF_SIZE)
                .all()
        });
        if mouse.just_pressed(MouseButton::Left) {
            if let Some(i) = hit {
                self.dragging = Some((i, point - Vec2::from(self.sprites[i].center)));
            } else if self.sprites.len() < MAX_BOXES {
                let i = self.sprites.len();
                self.sprites.push(BoxSprite {
                    center: point.to_array(),
                    hue: (i as f32 * 137.5) % 360.0,
                    image: None,
                });
                self.dragging = Some((i, Vec2::ZERO));
            }
        }
        if let Some((i, offset)) = self.dragging {
            self.sprites[i].center = (point - offset)
                .clamp(HALF_SIZE, Vec2::ONE - HALF_SIZE)
                .to_array();
        } else if let Some(i) = hit.filter(|_| mouse.pressed(MouseButton::Right)) {
            let sprite = &mut self.sprites[i];
            sprite.image = None;
            sprite.hue = (sprite.hue + 180.0 * delta) % 360.0;
        }
    }
}

fn edit(
    mut canvases: Query<(&mut Canvas, &RelativeCursorPosition)>,
    mut labels: Query<&mut Text>,
    blocked: Option<Res<ControlsBlocked>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    time: Res<Time>,
    registry: Res<EmbeddedAssetRegistry>,
    server: Res<AssetServer>,
    scenes: Res<Assets<BoxScene>>,
) {
    for (mut canvas, cursor) in &mut canvases {
        let Ok(mut status) = labels.get_mut(canvas.status) else {
            continue;
        };
        if let Some((number, handle)) = &canvas.pending {
            if let Some(scene) = scenes.get(handle) {
                // Edit copies so reloading can never modify the cached labeled assets.
                status.0 = format!(
                    "Reloaded {number}{SUFFIX} • {} labeled sprites",
                    scene.sprites.len()
                );
                canvas.sprites.clone_from(&scene.sprites);
            } else if let LoadState::Failed(error) = server.load_state(handle.id()) {
                status.0 = format!("Reload failed: {error}");
            } else {
                continue;
            }
            canvas.pending = None;
            continue;
        }
        let blocked = blocked.as_ref().is_some_and(|b| b.0);
        if canvas.dragging.is_some()
            && (blocked || !mouse.as_ref().is_some_and(|m| m.pressed(MouseButton::Left)))
        {
            canvas.dragging = None;
        }
        if blocked {
            continue;
        }
        if let (Some(mouse), Some(pos)) = (mouse.as_deref(), cursor.normalized) {
            if cursor.cursor_over()
                && (mouse.pressed(MouseButton::Left) || mouse.pressed(MouseButton::Right))
            {
                canvas.paint(pos + Vec2::splat(0.5), mouse, time.delta_secs());
            }
        }
        let Some(keys) = keys.as_deref() else {
            continue;
        };
        let saving = keys.just_pressed(KeyCode::F5);
        if !saving && !keys.any_just_pressed([KeyCode::F6, KeyCode::KeyR]) {
            continue;
        }
        let Some(path) = &canvas.directory else {
            status.0 = "No local data directory".into();
            continue;
        };
        if saving {
            status.0 = match save(path, &canvas.sprites) {
                Ok(number) => format!(
                    "Saved {number}{SUFFIX} • {} labeled sprites",
                    canvas.sprites.len()
                ),
                Err(error) => format!("Save failed: {error}"),
            };
        } else {
            match reload(path, &registry, &server) {
                Ok(pending) => {
                    canvas.dragging = None;
                    canvas.pending = Some(pending);
                    status.0 = "Loading…".into();
                }
                Err(error) => status.0 = format!("Reload failed: {error}"),
            }
        }
    }
}

fn draw(
    canvases: Query<(Entity, &Canvas, Option<&Children>), Changed<Canvas>>,
    mut commands: Commands,
) {
    for (entity, canvas, children) in &canvases {
        let mut existing = children.into_iter().flatten();
        for (i, sprite) in canvas.sprites.iter().enumerate() {
            let node = Node {
                position_type: PositionType::Absolute,
                left: percent(sprite.center[0] * 100.0),
                top: percent(sprite.center[1] * 100.0),
                width: percent(HALF_SIZE.x * 200.0),
                height: percent(HALF_SIZE.y * 200.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            };
            let image = match &sprite.image {
                Some(handle) => ImageNode::new(handle.clone()),
                None => ImageNode::solid_color(sprite.color()),
            };
            if let Some(&child) = existing.next() {
                commands.entity(child).insert((node, image));
            } else {
                commands
                    .spawn((
                        node,
                        image,
                        UiTransform::from_translation(Val2::percent(-50, -50)),
                        ChildOf(entity),
                    ))
                    .with_child((
                        Text::new(format!("#{}", label(i))),
                        TextColor(Color::BLACK),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..default()
                        },
                    ));
            }
        }
        for &extra in existing {
            commands.entity(extra).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::AssetPlugin;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    struct PrivateDir(PathBuf);

    impl PrivateDir {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("arcana-boxes-{}-{nonce}", std::process::id()));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder.create(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for PrivateDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn demo(path: &Path) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .insert_resource(ControlsBlocked(false));
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(spawn(ID, root, &mut world.commands()));
        world.flush();
        let id = world
            .query_filtered::<Entity, With<Canvas>>()
            .single(world)
            .unwrap();
        world.get_mut::<Canvas>(id).unwrap().directory = Some(path.to_owned());
        app.update();
        (app, id)
    }

    fn press(app: &mut App, key: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
    }

    #[test]
    fn f5_is_gated_and_never_replaces_a_snapshot() {
        let dir = PrivateDir::new();
        let (mut app, id) = demo(&dir.0);
        app.world_mut().resource_mut::<ControlsBlocked>().0 = true;
        press(&mut app, KeyCode::F5);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
        app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
        press(&mut app, KeyCode::F5);
        let first = dir.0.join(format!("1{SUFFIX}"));
        let original = fs::read(&first).unwrap();
        let mut cursor = app
            .world_mut()
            .get_mut::<RelativeCursorPosition>(id)
            .unwrap();
        cursor.normalized = Some(Vec2::new(-0.25, 0.25));
        cursor.cursor_over = true;
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        app.world_mut()
            .get_mut::<RelativeCursorPosition>(id)
            .unwrap()
            .normalized = Some(Vec2::ZERO);
        press(&mut app, KeyCode::F5);
        let second = fs::read(dir.0.join(format!("2{SUFFIX}"))).unwrap();
        assert_eq!(fs::read(first).unwrap(), original);
        let saved: Vec<BoxSprite> = ron::de::from_bytes(&second).unwrap();
        assert_eq!(saved.len(), 3);
        assert_eq!(saved[2].center, [0.5, 0.5]);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn f6_in_a_fresh_app_loads_latest_and_resolves_distinct_image_labels() {
        let dir = PrivateDir::new();
        save(&dir.0, &[]).unwrap();
        let boxes = [
            BoxSprite {
                center: [0.3, 0.5],
                hue: 0.0,
                image: None,
            },
            BoxSprite {
                center: [0.7, 0.5],
                hue: 120.0,
                image: None,
            },
        ];
        save(&dir.0, &boxes).unwrap();
        let (mut app, id) = demo(&dir.0);
        assert!(app.world().get::<Canvas>(id).unwrap().sprites[0]
            .image
            .is_none());
        press(&mut app, KeyCode::F6);
        let start = Instant::now();
        while app.world().get::<Canvas>(id).unwrap().pending.is_some() {
            assert!(start.elapsed() < Duration::from_secs(5), "load timed out");
            std::thread::sleep(Duration::from_millis(1));
            app.update();
        }
        let loaded = &app.world().get::<Canvas>(id).unwrap().sprites;
        assert_eq!(loaded.len(), 2);
        let server = app.world().resource::<AssetServer>();
        let images = app.world().resource::<Assets<Image>>();
        for (index, sprite) in loaded.iter().enumerate() {
            let path = format!("embedded://{ID}/2{SUFFIX}#box-{index}");
            let handle = server.load::<Image>(path);
            assert_eq!(sprite.image.as_ref(), Some(&handle));
            assert_eq!(sprite.center, boxes[index].center);
            let color = images
                .get(&handle)
                .unwrap()
                .get_color_at(0, 0)
                .unwrap()
                .to_srgba();
            if index == 0 {
                assert!(color.red > color.green);
            } else {
                assert!(color.green > color.red);
            }
        }
        assert_ne!(loaded[0].image, loaded[1].image);
    }
}
