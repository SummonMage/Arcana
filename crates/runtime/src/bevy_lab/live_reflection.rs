//! Live reflection and scene examples. All entities, including the preview camera,
//! belong to the lab root; opening an example never writes a file.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    ecs::entity::EntityHashMap,
    prelude::*,
    reflect::{GetPath, TypePath},
    render::render_resource::TextureFormat,
    ui_widgets::Button,
    world_serialization::{serde::WorldDeserializer, DynamicEntity, DynamicWorld},
};
use serde::de::DeserializeSeed;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::PathBuf,
};

const LAYER: RenderLayers = RenderLayers::layer(29);
const AMBER: Color = Color::srgb(1., 0.66, 0.19);
const TEAL: Color = Color::srgb(0.18, 0.85, 0.78);

pub(super) fn plugin(app: &mut App) {
    app.register_type::<Transform>()
        .register_type::<Sprite>()
        .add_systems(Update, (edit_sprite, edit_world));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let setup = match id {
        "mutation_by_reflection" => sprite as fn(&mut World, Entity, Entity),
        "world_serialization" => meshes,
        "bsn" => {
            commands.spawn_scene(dialog()).insert(ChildOf(root));
            return true;
        }
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err() {
            return;
        }
        let image = Image::new_target_texture(800, 450, TextureFormat::Rgba8UnormSrgb, None);
        let image = world.resource_mut::<Assets<Image>>().add(image);
        world.spawn((
            ChildOf(root),
            Camera2d,
            Camera {
                order: -1,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.04, 0.08, 0.14)),
                ..default()
            },
            RenderTarget::Image(image.clone().into()),
            LAYER,
        ));
        world.spawn((
            ChildOf(root),
            ImageNode::new(image),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            Pickable::IGNORE,
        ));
        let status = world
            .spawn((
                ChildOf(root),
                Node {
                    position_type: PositionType::Absolute,
                    bottom: percent(6),
                    left: percent(6),
                    ..default()
                },
                Text::default(),
                TextFont::from_font_size(18.),
                Pickable::IGNORE,
            ))
            .id();
        setup(world, root, status);
    });
    true
}

#[derive(Component)]
struct Inspector {
    status: Entity,
    opacity: bool,
}

fn sprite(world: &mut World, root: Entity, status: Entity) {
    world.spawn((
        ChildOf(root),
        LAYER,
        Sprite::from_color(TEAL, Vec2::new(168., 80.)),
        Inspector {
            status,
            opacity: false,
        },
    ));
    world.get_mut::<Text>(status).unwrap().0 = "Transform.translation.y = 0.0".into();
}

fn edit_sprite(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Res<ControlsBlocked>,
    time: Res<Time>,
    mut inspectors: Query<(Entity, &mut Inspector)>,
    mut commands: Commands,
) {
    if blocked.0 || inspectors.is_empty() {
        return;
    }
    let direction = keys.pressed(KeyCode::ArrowUp) as i32 - keys.pressed(KeyCode::ArrowDown) as i32;
    if direction == 0 && !keys.any_just_pressed([KeyCode::KeyT, KeyCode::KeyS]) {
        return;
    }
    for (entity, mut inspector) in &mut inspectors {
        if keys.just_pressed(KeyCode::KeyT) {
            inspector.opacity = false;
        } else if keys.just_pressed(KeyCode::KeyS) {
            inspector.opacity = true;
        }
        let status = inspector.status;
        let (ty, path, speed, min, max) = if inspector.opacity {
            (Sprite::type_path(), "color.0.alpha", 1., 0., 1.)
        } else {
            (Transform::type_path(), "translation.y", 150., -115., 115.)
        };
        let delta = direction as f32 * time.delta_secs() * speed;
        commands.queue(move |world: &mut World| {
            let registry = world.resource::<AppTypeRegistry>().clone();
            let registry = registry.read();
            let registration = registry.get_with_type_path(ty).expect("registered type");
            let Ok(mut component) = world.get_reflect_mut(entity, registration.type_id()) else {
                return;
            };
            let value = component.path_mut::<f32>(path).expect("registered field");
            *value = (*value + delta).clamp(min, max);
            let name = registration.type_info().type_path_table().short_path();
            let label = format!("{name}.{path} = {value:.2}");
            if let Some(mut text) = world.get_mut::<Text>(status) {
                text.0 = label;
            }
        });
    }
}

// Keep the original file handle: neither the save nor the reload follows a
// user-supplied path. The file lives only as long as this example's root.
struct SaveFile {
    path: PathBuf,
    file: File,
}

impl SaveFile {
    fn new() -> io::Result<Self> {
        let id = bevy::asset::uuid::Uuid::new_v4();
        let path = std::env::temp_dir().join(format!("arcana-world-{id}.ron"));
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self { path, file })
    }
}

impl Drop for SaveFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Component)]
struct SavedWorld {
    status: Entity,
    entities: EntityHashMap<Entity>,
    x: f32,
    save: Option<SaveFile>,
}

impl SavedWorld {
    fn encode(world: &World, x: f32) -> Result<String, String> {
        let data = DynamicWorld {
            resources: vec![],
            entities: [x, 220.]
                .into_iter()
                .enumerate()
                .map(|(index, x)| DynamicEntity {
                    entity: Entity::from_raw_u32(index as u32).unwrap(),
                    components: vec![Box::new(Transform::from_xyz(x, 0., 0.))],
                })
                .collect(),
        };
        data.serialize(&world.resource::<AppTypeRegistry>().read())
            .map_err(|err| err.to_string())
    }

    fn edit(&mut self, world: &World, step: f32) -> Result<(), String> {
        let x = (self.x + step).clamp(-320., 80.);
        let ron = Self::encode(world, x)?;
        if self.save.is_none() {
            self.save = Some(SaveFile::new().map_err(|err| err.to_string())?);
        }
        let file = &mut self.save.as_mut().unwrap().file;
        file.rewind()
            .and_then(|_| file.set_len(0))
            .and_then(|_| file.write_all(ron.as_bytes()))
            .map_err(|err| err.to_string())?;
        self.x = x;
        Ok(())
    }

    fn reload(&mut self, world: &mut World) -> Result<(), String> {
        let mut ron = String::new();
        if let Some(save) = &mut self.save {
            save.file
                .rewind()
                .and_then(|_| save.file.read_to_string(&mut ron))
                .map_err(|err| err.to_string())?;
        } else {
            ron = Self::encode(world, self.x)?;
        }
        let mut reader = ron::de::Deserializer::from_str(&ron).map_err(|err| err.to_string())?;
        let data = WorldDeserializer {
            type_registry: &world.resource::<AppTypeRegistry>().read(),
            load_from_path: &mut world.resource::<AssetServer>().clone(),
        }
        .deserialize(&mut reader)
        .map_err(|err| err.to_string())?;
        // Never import unrelated entities, resources or component types.
        if !data.resources.is_empty()
            || data.entities.len() != 2
            || data.entities[0].entity == data.entities[1].entity
            || data.entities.iter().any(|row| {
                !self.entities.contains_key(&row.entity)
                    || row.components.len() != 1
                    || !row.components[0].represents::<Transform>()
            })
        {
            return Err("Expected the two saved mesh transforms".into());
        }
        data.write_to_world(world, &mut self.entities)
            .map_err(|err| err.to_string())
    }
}

fn meshes(world: &mut World, root: Entity, status: Entity) {
    let mut state = SavedWorld {
        status,
        entities: EntityHashMap::default(),
        x: -160.,
        save: None,
    };
    let mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(RegularPolygon::new(55., 6));
    for (index, color) in [AMBER, TEAL].into_iter().enumerate() {
        let material = world.resource_mut::<Assets<ColorMaterial>>().add(color);
        let entity = world
            .spawn((
                ChildOf(root),
                LAYER,
                Mesh2d(mesh.clone()),
                MeshMaterial2d(material),
            ))
            .id();
        state
            .entities
            .insert(Entity::from_raw_u32(index as u32).unwrap(), entity);
    }
    let message = match state.reload(world) {
        Ok(()) => format!("Loaded 2 meshes  /  Amber X = {}", state.x),
        Err(error) => error,
    };
    world.get_mut::<Text>(status).unwrap().0 = message;
    world.entity_mut(root).insert(state);
}

fn edit_world(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Res<ControlsBlocked>,
    roots: Query<Entity, With<SavedWorld>>,
    mut commands: Commands,
) {
    let step = keys.just_pressed(KeyCode::ArrowRight) as i32
        - keys.just_pressed(KeyCode::ArrowLeft) as i32;
    if blocked.0 || (step == 0 && !keys.just_pressed(KeyCode::Enter)) {
        return;
    }
    for root in &roots {
        commands.queue(move |world: &mut World| {
            let Some(mut state) = world
                .get_entity_mut(root)
                .ok()
                .and_then(|mut e| e.take::<SavedWorld>())
            else {
                return;
            };
            let result = if step != 0 {
                state
                    .edit(world, step as f32 * 40.)
                    .map(|_| format!("Saved X = {}  /  Enter to reload", state.x))
            } else {
                state
                    .reload(world)
                    .map(|_| format!("Reloaded 2 meshes  /  Amber X = {}", state.x))
            };
            world.get_mut::<Text>(state.status).unwrap().0 = result.unwrap_or_else(|err| err);
            world.entity_mut(root).insert(state);
        });
    }
}

fn dialog() -> impl Scene {
    bsn! {
        Node {
            width: percent(100),
            height: percent(100),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            flex_direction: FlexDirection::Column,
            row_gap: px(22),
        }
        BackgroundColor(Color::srgb(0.04, 0.08, 0.14))
        Children [
            #Message
            Text("Apply changes?")
            TextFont { font_size: FontSize::Px(24.) }
            --
            Node { column_gap: px(12) }
            Children [
                @action("OK", TEAL, #Message)
                --
                @action("Cancel", AMBER, #Message)
            ]
        ]
    }
}

#[derive(FromTemplate, Component)]
struct MessageTarget(Entity);

fn action(
    label: &'static str,
    color: Color,
    message: bevy::ecs::template::EntityTemplate,
) -> impl Scene {
    bsn! {
        Button
        MessageTarget(message)
        Node {
            width: px(128),
            height: px(50),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border_radius: BorderRadius::all(px(10)),
        }
        BackgroundColor(color)
        on(move |event: On<PointerClick>, blocked: Res<ControlsBlocked>, targets: Query<&MessageTarget>, mut texts: Query<&mut Text>| {
            if blocked.0 || event.button != bevy::picking::pointer::PointerButton::Primary {
                return;
            }
            if let Ok(target) = targets.get(event.entity) {
                let result = format!("{label} pressed!");
                println!("{result}");
                texts.get_mut(target.0).unwrap().0 = result;
            }
        })
        Children [
            Text(label)
            TextFont { font_size: FontSize::Px(20.) }
            TextColor(Color::srgb(0.04, 0.08, 0.14))
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{
        camera::NormalizedRenderTarget,
        picking::{
            backend::HitData,
            events::Pointer,
            pointer::{Location, PointerButton, PointerId},
        },
    };
    use std::time::Duration;

    fn lab(id: &str) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::scene::ScenePlugin,
        ))
        .init_asset::<Image>()
        .init_asset::<Mesh>()
        .init_asset::<ColorMaterial>()
        .init_resource::<ControlsBlocked>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(100),
        ));
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        app.update();
        (app, root)
    }

    fn press(app: &mut App, keys: &[KeyCode]) {
        let mut input = ButtonInput::default();
        for key in keys {
            input.press(*key);
        }
        app.insert_resource(input);
        app.update();
    }

    #[test]
    fn reflection_edits_the_selected_field_on_the_same_sprite() {
        let (mut app, root) = lab("mutation_by_reflection");
        let world = app.world_mut();
        let sprite = world
            .query_filtered::<Entity, With<Inspector>>()
            .single(world)
            .unwrap();
        world.resource_mut::<ControlsBlocked>().0 = true;
        press(&mut app, &[KeyCode::ArrowUp]);
        assert_eq!(
            app.world().get::<Transform>(sprite).unwrap().translation.y,
            0.
        );
        app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
        press(&mut app, &[KeyCode::KeyS, KeyCode::ArrowDown]);
        assert!(app.world().get::<Sprite>(sprite).unwrap().color.alpha() < 1.);
        press(&mut app, &[KeyCode::KeyT, KeyCode::ArrowUp]);
        assert!(app.world().get::<Transform>(sprite).unwrap().translation.y > 0.);
        app.world_mut().despawn(root);
        assert!(app.world().get_entity(sprite).is_err());
    }

    #[test]
    fn edits_wait_for_reload_and_preserve_mesh_ids_and_cleanup() {
        let (mut app, root) = lab("world_serialization");
        let state = app.world().get::<SavedWorld>(root).unwrap();
        let mesh = state.entities[&Entity::from_raw_u32(0).unwrap()];
        assert!(state.save.is_none());
        app.world_mut().resource_mut::<ControlsBlocked>().0 = true;
        press(&mut app, &[KeyCode::ArrowRight]);
        assert!(app.world().get::<SavedWorld>(root).unwrap().save.is_none());
        app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
        press(&mut app, &[KeyCode::ArrowRight]);
        let state = app.world().get::<SavedWorld>(root).unwrap();
        let path = state.save.as_ref().unwrap().path.clone();
        assert!(fs::read_to_string(&path).unwrap().contains("Transform"));
        assert_eq!(
            app.world().get::<Transform>(mesh).unwrap().translation.x,
            -160.
        );
        press(&mut app, &[KeyCode::Enter]);
        press(&mut app, &[KeyCode::Enter]);
        let world = app.world_mut();
        assert_eq!(world.get::<Transform>(mesh).unwrap().translation.x, -120.);
        assert_eq!(world.query::<&Mesh2d>().iter(world).count(), 2);
        world.despawn(root);
        assert!(!path.exists());
        assert_eq!(world.query::<&Mesh2d>().iter(world).count(), 0);
    }

    #[test]
    fn scene_buttons_have_live_scoped_observers() {
        let (mut app, root) = lab("bsn");
        let world = app.world_mut();
        let buttons: Vec<_> = world
            .query::<(Entity, &MessageTarget, &Children)>()
            .iter(world)
            .map(|(id, message, children)| {
                (
                    id,
                    message.0,
                    world.get::<Text>(children[0]).unwrap().0.clone(),
                )
            })
            .collect();
        assert_eq!(buttons.len(), 2);
        for (entity, message, label) in buttons {
            let click = || PointerClick {
                entity,
                pointer: Pointer::new(
                    PointerId::Mouse,
                    Location {
                        target: NormalizedRenderTarget::None {
                            width: 1,
                            height: 1,
                        },
                        position: Vec2::ZERO,
                    },
                ),
                button: PointerButton::Primary,
                hit: HitData::new(root, 0., None, None),
                duration: Duration::ZERO,
                count: 1,
            };
            world.resource_mut::<ControlsBlocked>().0 = true;
            world.trigger(click());
            let expected = format!("{label} pressed!");
            assert_ne!(world.get::<Text>(message).unwrap().0, expected);
            world.resource_mut::<ControlsBlocked>().0 = false;
            world.trigger(click());
            assert_eq!(world.get::<Text>(message).unwrap().0, expected);
        }
        world.despawn(root);
        assert_eq!(world.query::<&MessageTarget>().iter(world).count(), 0);
    }
}
