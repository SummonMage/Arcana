//! The Studio Bevy plugin — wires the editor logic core into a Bevy [`App`].
//!
//! The [`StudioSession`] (one project revision, one edit history,
//! review-before-apply) and the interactive subsystems — input routing
//! (keyboard/mouse and gamepad) and MAGE spawn targeting — are inserted as
//! resources, so the headless runner and the windowed editor read the same
//! state. The asset/native/performance modules are Bevy-free and exercised by
//! their own unit tests; they are pulled in by the panels as needed rather
//! than pre-inserted here.

use bevy::prelude::*;

use crate::input::{GamepadRouter, InputRouter};
use crate::session::StudioSession;
use crate::spawn_targeting::SpawnTargeting;

// The editor logic core is deliberately bevy-free (plain `Send + Sync`
// structs, unit-tested without a window). `InputRouter`/`GamepadRouter` live
// in the shared `arcana-input` crate and get their `Resource` markers there
// (behind its `bevy` feature); `StudioSession` and `SpawnTargeting` are
// defined here, so we implement the marker trait for them in this bevy-facing
// plugin layer rather than coupling those logic modules to Bevy.
impl Resource for StudioSession {}
impl Resource for SpawnTargeting {}

/// Wires the Studio editor logic into a Bevy [`App`].
///
/// Add this plugin to a Bevy app (headless or windowed) to make the session
/// and the interactive subsystems available as resources:
///
/// ```ignore
/// App::new()
///     .add_plugins(StudioPlugin)
///     .add_systems(Update, my_editor_system);
/// ```
#[derive(Default)]
pub struct StudioPlugin;

impl Plugin for StudioPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(StudioSession::new())
            .insert_resource(InputRouter::new())
            .insert_resource(GamepadRouter::new())
            .insert_resource(SpawnTargeting::new());
    }
}
