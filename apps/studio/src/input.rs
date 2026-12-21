//! `input` — re-export of the shared, Bevy-free input and gamepad routing
//! logic from the [`arcana_input`](https://docs.rs) `arcana-input` crate.
//!
//! The routing state machines ([`InputRouter`], [`GamepadRouter`] and their
//! event / snapshot types) live in the standalone `arcana-input` crate so the
//! Studio editor and the exported game (the player) share one implementation.
//! Studio re-exports them here so `crate::input::*` — and the headless editor
//! tests that drive it — keep working unchanged.
//!
//! # Routing rules (keyboard/mouse)
//!
//! * WASD movement and mouse look are **simultaneous**: held keys contribute
//!   to [`InputState::movement`] while [`InputEvent::MouseLook`] deltas
//!   accumulate into [`InputState::look`] — both are active in the same frame.
//! * When viewport focus leaves, held keys are released and mouse look stops
//!   accumulating; when focus returns, both resume from fresh events.
//! * While the chat field has focus, [`Key`] events go to the chat text, not
//!   to movement.
//!
//! # Routing rules (gamepad)
//!
//! * The left stick drives world movement and the right stick drives look /
//!   camera, each through a **deadzone**: a centered (drifting) stick reports
//!   near-zero axes and produces no movement or look.
//! * Above the deadzone, **analog speed** applies: the output magnitude is
//!   remapped from `[deadzone, 1]` to `[0, 1]`, so a partially-depressed stick
//!   moves slower than a full deflection.
//! * **Follow mode** is a toggle (camera follows the target).
//! * When the **UI has focus**, gamepad movement is routed to the UI, not the
//!   world.
//! * Devices can **disconnect and reconnect** and two devices can be
//!   **switched between**; axes never leak across a connection change.

pub use arcana_input::*;
