//! Custom ECS components used by Arcana scenes.

use bevy::math::Vec3;
use bevy::prelude::Component;

/// Linear velocity in world units per second.
///
/// The matching scene component kind is `"Velocity"` with data shaped like
/// `{"linear": [x, y, z]}` (see [`crate::scene::parse_velocity`]).
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct Velocity {
    /// Velocity vector, in world units per second.
    pub linear: Vec3,
}

impl Velocity {
    /// A velocity moving at `linear` along all axes.
    pub fn new(linear: Vec3) -> Self {
        Self { linear }
    }

    /// Zero velocity.
    pub fn zero() -> Self {
        Self::default()
    }
}
