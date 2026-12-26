use std::any::TypeId;

use bevy::{
    prelude::*,
    reflect::{
        func::ArgList,
        serde::{ReflectDeserializer, ReflectSerializer},
        structs::DynamicStruct,
        ReflectRef, TypeRegistry, Typed,
    },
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
        "auto_register_static" => {
            let app = App::new();
            let registry = app.world().resource::<AppTypeRegistry>().read();
            let registration = registry.get(TypeId::of::<Pilot>())?;
            format!(
                "Startup registry · {}",
                registration.type_info().type_path()
            )
        }
        _ => return None,
    })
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
            ("auto_register_static", "::Pilot"),
        ] {
            let result = run(id).unwrap_or_else(|| panic!("missing {id}"));
            assert!(result.contains(expected), "{id}: {result}");
        }
        assert_eq!(run("unknown"), None);
    }
}
