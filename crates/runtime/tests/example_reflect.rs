//! Headless reflection cases from checks/bevy-examples/cases.txt.

use std::any::TypeId;

use arcana_runtime::HeadlessPlugin;
use bevy::{
    prelude::*,
    reflect::{
        serde::{ReflectDeserializer, ReflectSerializer},
        GenericInfo, ReflectMut, TypeInfo, TypeRegistry, Typed,
    },
};
use serde::de::DeserializeSeed;

#[derive(Reflect)]
struct Required;

// The pinned Bevy version supports custom attributes, but not bevy::annotations.
#[derive(Reflect)]
struct Tooltip(String);

#[derive(Component, Reflect, Debug, PartialEq)]
#[reflect(Component, @Tooltip("Combat stats".into()))]
struct Stats {
    #[reflect(@Required, @0..=100_i32, @Tooltip("Remaining hit points".into()))]
    health: i32,
    level: u32,
}

#[test]
fn reflection() {
    let mut stats = Stats {
        health: 90,
        level: 2,
    };
    let reflected: &mut dyn Reflect = &mut stats;
    let ReflectMut::Struct(fields) = reflected.reflect_mut() else {
        panic!("expected reflected stats");
    };
    fields.field_mut("health").unwrap().apply(&65_i32);
    assert_eq!(stats.health, 65);
    assert_eq!(stats.level, 2);
}

#[test]
fn serialization() {
    let mut registry = TypeRegistry::default();
    registry.register::<Stats>();
    let stats = Stats {
        health: 74,
        level: 3,
    };
    let json = serde_json::to_string(&ReflectSerializer::new(&stats, &registry)).unwrap();
    let recovered = ReflectDeserializer::new(&registry)
        .deserialize(&mut serde_json::Deserializer::from_str(&json))
        .unwrap();
    let restored = Stats::from_reflect(recovered.as_ref()).unwrap();
    println!("{restored:?}");
    assert_eq!(restored, stats);
}

#[test]
fn custom_attributes() {
    let TypeInfo::Struct(info) = Stats::type_info() else {
        panic!("expected struct metadata");
    };
    let health = info.field("health").unwrap();
    let range = health.get_attribute::<std::ops::RangeInclusive<i32>>();
    assert_eq!(range, Some(&(0..=100)));
    assert!(health.has_attribute::<Required>());
    assert!(!info.field("level").unwrap().has_attribute::<Required>());
}

#[test]
fn annotations() {
    let mut registry = TypeRegistry::default();
    registry.register::<Stats>();
    let TypeInfo::Struct(info) = registry.get_type_info(TypeId::of::<Stats>()).unwrap() else {
        panic!("expected registered stats");
    };
    let mut lines = vec![format!(
        "{}: {}",
        info.type_path_table().short_path(),
        info.get_attribute::<Tooltip>().unwrap().0
    )];
    for field in info.iter() {
        if let Some(tooltip) = field.get_attribute::<Tooltip>() {
            lines.push(format!("{}: {}", field.name(), tooltip.0));
        }
    }
    println!("{}", lines.join("\n"));
    assert_eq!(
        lines,
        ["Stats: Combat stats", "health: Remaining hit points"]
    );
}

#[test]
fn dynamic_types() {
    let original = Stats {
        health: 48,
        level: 6,
    };
    let dynamic = original.to_dynamic().unwrap();
    assert!(dynamic.is_dynamic());
    assert!(dynamic.get_represented_type_info().unwrap().is::<Stats>());
    assert_eq!(Stats::from_reflect(dynamic.as_ref()).unwrap(), original);
}

#[test]
fn function_reflection() {
    fn score(points: u32, bonus: i32) -> i64 {
        i64::from(points) * 2 + i64::from(bonus)
    }

    // The runtime doesn't enable reflect_functions. Register an erased call
    // adapter as Bevy type data for the function's argument signature.
    #[derive(Clone)]
    struct ReflectScore(fn(&dyn Reflect, &dyn Reflect) -> Option<i64>);

    let mut registry = TypeRegistry::default();
    registry.register::<(u32, i32)>();
    let signature = TypeId::of::<(u32, i32)>();
    registry
        .get_mut(signature)
        .unwrap()
        .insert(ReflectScore(|a, b| {
            Some(score(*a.downcast_ref()?, *b.downcast_ref()?))
        }));
    let call = registry.get_type_data::<ReflectScore>(signature).unwrap().0;
    let args = (42_u32, -3_i32);
    assert_eq!(call(&args.0, &args.1), Some(score(args.0, args.1)));
    assert_eq!(call(&args.1, &args.0), None);
}

#[test]
fn generic_reflection() {
    #[derive(Reflect)]
    struct Slot<T> {
        value: T,
    }

    let mut registry = TypeRegistry::default();
    registry.register::<Slot<u32>>();
    registry.register::<Slot<String>>();
    for (path, expected) in [
        (Slot::<u32>::type_path(), TypeId::of::<u32>()),
        (Slot::<String>::type_path(), TypeId::of::<String>()),
    ] {
        let registration = registry.get_with_type_path(path).unwrap();
        let TypeInfo::Struct(info) = registration.type_info() else {
            panic!("expected registered slot");
        };
        let GenericInfo::Type(argument) = info.generics().get_named("T").unwrap() else {
            panic!("expected type parameter");
        };
        assert_eq!(argument.ty().id(), expected);
        assert_eq!(info.field("value").unwrap().type_id(), expected);
    }
}

#[test]
fn reflection_types() {
    #[derive(Reflect)]
    struct Party {
        members: Vec<Stats>,
    }
    let mut party = Party {
        members: vec![
            Stats {
                health: 80,
                level: 1,
            },
            Stats {
                health: 50,
                level: 3,
            },
        ],
    };
    let ReflectMut::List(members) = party.field_mut("members").unwrap().reflect_mut() else {
        panic!("expected a list of party members");
    };
    assert_eq!(members.len(), 2);
    let ReflectMut::Struct(member) = members.get_mut(1).unwrap().reflect_mut() else {
        panic!("expected member stats");
    };
    member.field_mut("health").unwrap().apply(&95_i32);
    assert_eq!(party.members[0].health, 80);
    assert_eq!(party.members[1].health, 95);
}

#[test]
fn type_data() {
    #[derive(Clone)]
    struct Damage {
        multiplier: i32,
        apply: fn(&mut dyn Reflect, i32),
    }

    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_type::<Stats>();
    let world = app.world_mut();
    let id = world
        .spawn(Stats {
            health: 100,
            level: 4,
        })
        .id();
    let registry = world.resource::<AppTypeRegistry>().clone();
    let mut registry = registry.write();
    let registration = registry.get_mut(TypeId::of::<Stats>()).unwrap();
    registration.insert(Damage {
        multiplier: 3,
        apply: |target, amount| *target.path_mut::<i32>("health").unwrap() -= amount,
    });
    let component = registration.data::<ReflectComponent>().unwrap();
    let mut target = component.reflect_mut(world.entity_mut(id)).unwrap();
    let damage = registry
        .get_type_data::<Damage>(target.reflect_type_info().type_id())
        .unwrap();
    (damage.apply)(&mut *target, 7 * damage.multiplier);
    assert_eq!(world.get::<Stats>(id).unwrap().health, 79);
}
