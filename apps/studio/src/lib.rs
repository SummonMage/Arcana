//! Arcana Studio: the desktop editor, viewport, inspector and MAGE chat.
//!
//! This crate is split in two:
//!
//! * the **logic core** (the modules below) is Bevy-free and headless-testable —
//!   edit history, proposal review, MAGE spawn targeting, asset/behavior
//!   staging, the native-change workflow and the performance fixtures all
//!   operate on the shared [`arcana_project`] model, and the `input` module
//!   re-exports the shared `arcana-input` routing crate;
//! * the **app shell** ([`main`](crate) binary) wires that logic into a Bevy
//!   window, viewport and chat panel.
//!
//! Studio and Cosmos depend on the runtime, not the reverse: the player loads
//! projects without Studio. Keeping the editor logic Bevy-free means the
//! editing behaviours can be proven in CI without a window.
//!
//! # Module map
//!
//! * [`edit_history`] — one edit history for manual and generated changes.
//! * [`proposals`] — affected objects, compilation needs and export
//!   compatibility shown *before* a proposal is applied.
//! * [`spawn_targeting`] — MAGE spawns follow the intended moving target by
//!   default, honor explicit camera instructions, and handle rejected spawns,
//!   manual release and target removal.
//! * [`input`] — re-export of the shared `arcana-input` crate: simultaneous
//!   WASD + mouse look, focus changes, chat typing, and gamepad routing (both
//!   sticks, idle drift, analog speed, follow mode, UI focus, device
//!   switching, disconnect/reconnect). The exported game (the player) uses the
//!   same routing, so editor and game stay consistent.
//! * [`asset_staging`] — MAGE inspects registered behaviors, places prefabs,
//!   generates terrain, imports and binds assets; generated assets are staged
//!   for preview, validation and rights review.
//! * [`native_workflow`] — approved native changes show a source diff, build
//!   and test in the trusted workflow, surface diagnostics, then reload or
//!   restart; build artifacts stay out of saves.
//! * [`performance`] — generated games get performance fixtures and a profile;
//!   before/after results, missing measurements and failed gates are shown
//!   alongside proposed changes.
//! * [`session`] — the integration layer tying the panels to one project
//!   revision, one edit history and a review-before-apply flow.
//! * [`packaging`] — package the player, manifest and licensed assets, verify
//!   on a clean machine, and retain the last known-good project on inference
//!   failure.

pub mod asset_staging;
pub mod edit_history;
pub mod inference_jobs;
pub mod input;
pub mod native_workflow;
pub mod packaging;
pub mod performance;
pub mod plugin;
pub mod project_git;
pub mod proposals;
pub mod session;
pub mod spawn_targeting;
pub mod studio_git;

pub use arcana_project::{EntityId, LoadedProject, Scene};
