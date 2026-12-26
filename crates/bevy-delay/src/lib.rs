//! A minimal ECS library with no dependency on the standard library or a renderer.
#![no_std]

use bevy_ecs::{prelude::*, world::CommandQueue};
use core::time::Duration;

#[derive(Component)]
pub struct Delay(pub Duration);

#[derive(Component)]
pub struct Ready;

pub fn advance(world: &mut World, delta: Duration) {
    let mut pending = world.query::<(Entity, &mut Delay)>();
    let mut commands = CommandQueue::default();
    for (entity, mut delay) in pending.iter_mut(world) {
        delay.0 = delay.0.saturating_sub(delta);
        if delay.0.is_zero() {
            commands.push(move |world: &mut World| {
                world.entity_mut(entity).remove::<Delay>().insert(Ready);
            });
        }
    }
    commands.apply(world);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crosses_deadline_once() {
        let mut world = World::new();
        let id = world.spawn(Delay(Duration::from_millis(75))).id();
        advance(&mut world, Duration::from_millis(50));
        assert!(world.get::<Ready>(id).is_none());
        advance(&mut world, Duration::from_millis(50));
        assert!(world.get::<Ready>(id).is_some());
        assert!(world.get::<Delay>(id).is_none());
    }
}
