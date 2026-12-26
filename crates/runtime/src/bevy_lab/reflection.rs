use std::any::TypeId;

use bevy::{
    asset::AssetPlugin,
    ecs::entity::EntityHashMap,
    prelude::*,
    reflect::{
        func::ArgList,
        serde::{ReflectDeserializer, ReflectSerializer},
        structs::DynamicStruct,
        ReflectRef, TypeRegistry, Typed,
    },
    world_serialization::serde::WorldDeserializer,
};
use serde::de::DeserializeSeed;

#[derive(Component, Reflect, Default)]
#[reflect(Component, Default)]
struct Pilot {
    name: String,
    #[reflect(@(0_u32..=100))]
    fuel: u32,
}

fn pilot() -> Pilot {
    Pilot {
        name: "Nova".into(),
        fuel: 72,
    }
}

#[derive(Reflect)]
struct Cargo<T> {
    item: T,
}

// Bevy 0.20.1 has custom attributes but not the newer bevy::annotations crate.
#[derive(Reflect)]
struct Tooltip(String);

#[derive(Reflect)]
struct Movement {
    #[reflect(@Tooltip("Cruising speed in m/s".into()), @0.5_f32)]
    speed: f32,
}

pub(super) fn run(id: &str) -> Option<String> {
    Some(match id {
        "reflection" => {
            let mut value = pilot();
            let reflected: &mut dyn Reflect = &mut value;
            let before = *reflected.path::<u32>("fuel").ok()?;
            *reflected.path_mut::<u32>("fuel").ok()? += 8;
            let name = reflected.path::<String>("name").ok()?;
            let after = reflected.path::<u32>("fuel").ok()?;
            format!("{name} · fuel via reflected path: {before} → {after}")
        }
        "serialization" => {
            let mut registry = TypeRegistry::new();
            registry.register::<Pilot>();
            let json = serde_json::to_string(&ReflectSerializer::new(&pilot(), &registry)).ok()?;
            let mut input = serde_json::Deserializer::from_str(&json);
            let decoded = ReflectDeserializer::new(&registry)
                .deserialize(&mut input)
                .ok()?;
            let value = Pilot::from_reflect(decoded.as_ref())?;
            format!(
                "JSON · {} bytes → {} · fuel {}",
                json.len(),
                value.name,
                value.fuel
            )
        }
        "custom_attributes" => {
            let field = Pilot::type_info().as_struct().ok()?.field("fuel")?;
            let limits = field.get_attribute::<std::ops::RangeInclusive<u32>>()?;
            format!(
                "{} · range {limits:?} · 120 accepted: {}",
                field.name(),
                limits.contains(&120)
            )
        }
        "annotations" => {
            let field = Movement::type_info().as_struct().ok()?.field("speed")?;
            let hint = field.get_attribute::<Tooltip>()?;
            let step = field.get_attribute::<f32>()?;
            format!("{} · {} · step {step}", field.name(), hint.0)
        }
        "dynamic_types" => {
            let mut patch = DynamicStruct::default();
            patch.insert("fuel", 95_u32);
            let mut value = pilot();
            let before = value.fuel;
            value.try_apply(&patch).ok()?;
            format!(
                "DynamicStruct · {} retained · fuel {before} → {}",
                value.name, value.fuel
            )
        }
        "function_reflection" => {
            let add = (|a: i32, b: i32| a + b).into_function();
            let args = ArgList::new().with_owned(21_i32).with_owned(7_i32);
            let sum = add.call(args).ok()?.unwrap_owned().try_take::<i32>().ok()?;
            let rejected = add.call(ArgList::new()).is_err();
            format!("Dynamic call · 21 + 7 = {sum} · empty args rejected: {rejected}")
        }
        "generic_reflection" => {
            let info = Cargo::<u32>::type_info().as_struct().ok()?;
            let parameter = info.generics().first()?;
            let field = info.field("item")?;
            format!(
                "Cargo<{}> · {}: {}",
                parameter.name(),
                field.name(),
                field.type_path()
            )
        }
        "reflection_types" => {
            let value = pilot();
            let ReflectRef::Struct(fields) = value.reflect_ref() else {
                return None;
            };
            let mut descriptions = Vec::new();
            for i in 0..fields.field_len() {
                let field = fields.field_at(i)?;
                descriptions.push(format!(
                    "{}: {}",
                    fields.name_at(i)?,
                    field.reflect_type_path()
                ));
            }
            format!("{:?} · {}", value.reflect_kind(), descriptions.join(" · "))
        }
        "type_data" => {
            let mut registry = TypeRegistry::new();
            registry.register::<Pilot>();
            let data = registry.get_type_data::<ReflectDefault>(TypeId::of::<Pilot>())?;
            let value = data.default().take::<Pilot>().ok()?;
            format!(
                "ReflectDefault → Pilot · name {:?} · fuel {}",
                value.name, value.fuel
            )
        }
        "mutation_by_reflection" => {
            let mut app = App::new();
            app.register_type::<Pilot>();
            let world = app.world_mut();
            let entity = world.spawn(pilot()).id();
            let before = world.get::<Pilot>(entity)?.fuel;
            let mut component = world.get_reflect_mut(entity, TypeId::of::<Pilot>()).ok()?;
            *component.path_mut::<u32>("fuel").ok()? -= 12;
            let after = world.get::<Pilot>(entity)?.fuel;
            format!("ECS component · Pilot.fuel {before} → {after}")
        }
        "auto_register_static" => {
            let app = App::new();
            let registry = app.world().resource::<AppTypeRegistry>().read();
            let registration = registry.get(TypeId::of::<Pilot>())?;
            format!(
                "Startup registry · {}",
                registration.type_info().type_path()
            )
        }
        "world_serialization" => world_serialization()?,
        "bsn" => bsn_buttons()?,
        _ => return None,
    })
}

fn world_serialization() -> Option<String> {
    let mut registry = TypeRegistry::new();
    registry.register::<Pilot>();
    let mut source = World::new();
    let entity = source.spawn(pilot()).id();
    let scene = DynamicWorld::from_world_with(&source, &registry);
    let text = scene.serialize(&registry).ok()?;

    // Bevy requires an asset loader even for an asset-free world.
    let mut app = App::new();
    app.add_plugins(AssetPlugin::default());
    let mut input = ron::Deserializer::from_str(&text).ok()?;
    let scene = WorldDeserializer {
        type_registry: &registry,
        load_from_path: &mut app.world().resource::<AssetServer>(),
    }
    .deserialize(&mut input)
    .ok()?;
    let mut restored = World::new();
    let mut map = EntityHashMap::default();
    scene
        .write_to_world_with(&mut restored, &mut map, &registry)
        .ok()?;
    let value = restored.get::<Pilot>(*map.get(&entity)?)?;
    Some(format!(
        "World RON · {} bytes → {} · fuel {}",
        text.len(),
        value.name,
        value.fuel
    ))
}

fn bsn_buttons() -> Option<String> {
    use bevy::{
        camera::NormalizedRenderTarget,
        picking::{
            backend::HitData,
            events::{Pointer, PointerPress},
            pointer::{Location, PointerButton, PointerId},
        },
        scene::ScenePlugin,
        ui_widgets::Button,
    };

    #[derive(Resource, Default)]
    struct Presses(Vec<String>);

    fn button(label: &str) -> impl Scene {
        bsn! {
            Button
            Children [ Text(label) ]
        }
    }

    let mut app = App::new();
    app.add_plugins((AssetPlugin::default(), ScenePlugin::default()))
        .init_resource::<Presses>();
    let world = app.world_mut();
    let root = world
        .spawn_scene(bsn! {
            Node
            Children [
                @button("Ok")
                on(|_: On<PointerPress>, mut log: ResMut<Presses>| {
                    log.0.push("Ok".into());
                })
                --
                @button("Cancel")
                on(|_: On<PointerPress>, mut log: ResMut<Presses>| {
                    log.0.push("Cancel".into());
                })
            ]
        })
        .ok()?
        .id();
    world.flush();
    let buttons = world.get::<Children>(root)?.to_vec();
    for entity in buttons {
        world.trigger(PointerPress {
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
            hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
            count: 1,
        });
    }
    Some(format!(
        "BSN · simulated presses: {}",
        world.resource::<Presses>().0.join(" → ")
    ))
}

#[cfg(test)]
mod tests {
    use super::run;

    #[test]
    fn reflection_results() {
        for (id, expected) in [
            ("reflection", "72 → 80"),
            ("serialization", "Nova · fuel 72"),
            ("custom_attributes", "0..=100"),
            ("annotations", "Cruising speed in m/s · step 0.5"),
            ("dynamic_types", "Nova retained · fuel 72 → 95"),
            ("function_reflection", "28 · empty args rejected: true"),
            ("generic_reflection", "Cargo<T> · item: u32"),
            ("reflection_types", "fuel: u32"),
            ("type_data", "fuel 0"),
            ("mutation_by_reflection", "72 → 60"),
            ("auto_register_static", "::Pilot"),
            ("world_serialization", "Nova · fuel 72"),
            ("bsn", "Ok → Cancel"),
        ] {
            let result = run(id).unwrap_or_else(|| panic!("missing {id}"));
            assert!(result.contains(expected), "{id}: {result}");
        }
        assert_eq!(run("unknown"), None);
    }
}
