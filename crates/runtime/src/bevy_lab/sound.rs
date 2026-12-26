//! Finite, key-triggered sources. No asset files or background playback.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    audio::{AddAudioSource, AudioPlugin, ChannelCount, SampleRate, Source, SpatialScale, Volume},
    prelude::*,
};
use std::{f32::consts::TAU, io::Cursor, time::Duration};

#[derive(Asset, TypePath, Clone, Copy, PartialEq)]
enum Effect {
    Sine,
    Burst,
    Wind,
    Rain,
}

impl Effect {
    fn frames(self) -> u32 {
        match self {
            Self::Burst => 4_800,
            Self::Sine => RATE * 2,
            Self::Wind | Self::Rain => RATE * 16,
        }
    }
}

struct Samples {
    effect: Effect,
    frame: u32,
    seed: u32,
    filtered: f32,
}

impl Decodable for Effect {
    type Decoder = Samples;

    fn decoder(&self) -> Samples {
        Samples {
            effect: *self,
            frame: 0,
            seed: 73,
            filtered: 0.,
        }
    }
}

const RATE: u32 = 24_000;

impl Iterator for Samples {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let remaining = self.effect.frames().checked_sub(self.frame + 1)?;
        let fade = self.frame.min(remaining).min(240) as f32 / 240.;
        let sample = if self.effect == Effect::Sine {
            (TAU * 440. * self.frame as f32 / RATE as f32).sin()
        } else {
            self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = self.seed as f32 / u32::MAX as f32 * 2. - 1.;
            self.filtered += (noise - self.filtered) * 0.045;
            match self.effect {
                Effect::Wind => (self.filtered * 2.).clamp(-1., 1.),
                Effect::Burst => noise * remaining as f32 / self.effect.frames() as f32,
                _ => noise,
            }
        };
        self.frame += 1;
        Some(sample * fade)
    }
}

impl Source for Samples {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(1).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64(
            self.effect.frames() as f64 / RATE as f64,
        ))
    }
}

// Exercise Bevy's normal file decoder, without a network request or a bundled recording.
// Encode only on the first press, then reuse the handle for overlapping plays.
fn wav(mode: Mode) -> AudioSource {
    let mut bytes = Vec::new();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(Cursor::new(&mut bytes), spec).unwrap();
    let samples = match mode {
        Mode::Burst => Effect::Burst,
        Mode::Control => Effect::Wind,
        _ => Effect::Sine,
    };
    for value in samples.decoder() {
        writer.write_sample((value * i16::MAX as f32) as i16).unwrap();
    }
    writer.finalize().unwrap();
    AudioSource { bytes: bytes.into() }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Audio,
    Control,
    Decoder,
    Soundtrack,
    Spatial2d,
    Spatial3d,
    Pitch,
    Burst,
}

#[derive(Component)]
struct Demo {
    mode: Mode,
    sample: Option<Handle<AudioSource>>,
    frequency: f32,
    volume: f32,
    muted: bool,
    presses: u32,
    completed: u32,
    unavailable: bool,
    listener: Option<Entity>,
    motion: f32,
    frozen: bool,
}

#[derive(Component)]
struct Voice {
    gain: f32,
    outgoing: bool,
    queued: f32,
}

impl Demo {
    fn emitter(&self) -> Vec3 {
        match self.mode {
            Mode::Spatial2d => Vec3::new(500. * self.motion.sin(), 50., 0.),
            Mode::Spatial3d => Vec3::new(self.motion.sin(), 0., self.motion.cos()) * 3.,
            _ => Vec3::ZERO,
        }
    }
}

pub(super) fn plugin(app: &mut App) {
    if app.is_plugin_added::<AudioPlugin>() {
        app.add_audio_source::<Effect>();
    }
    app.add_systems(Update, update.run_if(any_with_component::<Demo>));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let mode = match id {
        "audio" => Mode::Audio,
        "audio_control" => Mode::Control,
        "decodable" => Mode::Decoder,
        "soundtrack" => Mode::Soundtrack,
        "spatial_audio_2d" => Mode::Spatial2d,
        "spatial_audio_3d" => Mode::Spatial3d,
        "pitch" => Mode::Pitch,
        "play_sound_effect" => Mode::Burst,
        _ => return false,
    };
    let listener = matches!(mode, Mode::Spatial2d | Mode::Spatial3d).then(|| {
        commands
            .spawn((
                ChildOf(root),
                SpatialListener::new(if mode == Mode::Spatial2d { 400. } else { 4. }),
                Transform::default(),
            ))
            .id()
    });
    if listener.is_some() {
        commands.queue(move |world: &mut World| {
            let Some(mut assets) = world.get_resource_mut::<Assets<GizmoAsset>>() else {
                return;
            };
            let handle = assets.add(GizmoAsset::new());
            if let Ok(mut entity) = world.get_entity_mut(root) {
                entity.insert(Gizmo {
                    handle,
                    ..default()
                });
            }
        });
    }
    commands.spawn((
        ChildOf(root),
        Demo {
            mode,
            sample: None,
            frequency: 440.,
            volume: 0.2,
            muted: false,
            presses: 0,
            completed: 0,
            unavailable: false,
            listener,
            motion: 0.,
            frozen: false,
        },
        Text::new("Ready"),
        TextFont::from_font_size(20.),
        Node {
            position_type: PositionType::Absolute,
            left: percent(6),
            bottom: percent(8),
            padding: UiRect::all(px(12)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.02, 0.04, 0.08, 0.94)),
        Pickable::IGNORE,
    ));
    true
}

fn update(
    mut commands: Commands,
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    pitches: Option<ResMut<Assets<Pitch>>>,
    effects: Option<ResMut<Assets<Effect>>>,
    samples: Option<ResMut<Assets<AudioSource>>>,
    mut demos: Query<(&ChildOf, &mut Demo, &mut Text)>,
    mut voices: Query<(
        Entity,
        &ChildOf,
        &mut Voice,
        Option<&mut AudioSink>,
        Option<&SpatialAudioSink>,
        &mut Transform,
    ), Without<SpatialListener>>,
    mut listeners: Query<&mut Transform, With<SpatialListener>>,
    views: Query<(&UiTargetCamera, &Gizmo)>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut drawings: Option<ResMut<Assets<GizmoAsset>>>,
) {
    let keys = keys.filter(|_| !blocked.is_some_and(|b| b.0));
    let pressed = |key| keys.as_ref().is_some_and(|k| k.just_pressed(key));
    let held = |key| keys.as_ref().is_some_and(|k| k.pressed(key)) as i32;
    let delta = pressed(KeyCode::ArrowUp) as i32 - pressed(KeyCode::ArrowDown) as i32;
    let dt = time.delta_secs();
    let (Some(mut pitches), Some(mut effects), Some(mut samples)) = (pitches, effects, samples) else {
        for (_, _, mut text) in &mut demos {
            text.0 = "Audio plugin unavailable".into();
        }
        return;
    };
    for (parent, mut demo, mut text) in &mut demos {
        let root = parent.parent();
        let mut trigger = pressed(KeyCode::Space);
        let mode = demo.mode;
        let mut detail = String::new();
        if let Some(listener) = demo.listener {
            let Ok(mut transform) = listeners.get_mut(listener) else {
                continue;
            };
            let p = &mut transform.translation;
            demo.frozen ^= pressed(KeyCode::KeyF);
            if !demo.frozen {
                demo.motion += dt;
            }
            let speed = if mode == Mode::Spatial2d { 300. } else { 1. };
            p.x += (held(KeyCode::ArrowRight) - held(KeyCode::ArrowLeft)) as f32 * dt * speed;
            if mode == Mode::Spatial3d {
                p.z += (held(KeyCode::ArrowDown) - held(KeyCode::ArrowUp)) as f32 * dt;
                p.y += (held(KeyCode::KeyE) - held(KeyCode::KeyQ)) as f32 * dt;
            }
            let limit = Vec3::splat(2. * speed);
            *p = p.clamp(-limit, limit);
            detail = format!("Listener ({:.1}, {:.1}, {:.1})", p.x, p.y, p.z);
            if let Ok((target, gizmo)) = views.get(root) {
                let lines = drawings.as_mut().and_then(|a| a.get_mut(&gizmo.handle));
                if let (Ok(camera), Some(mut lines)) = (cameras.get(target.0), lines) {
                    let scale = if mode == Mode::Spatial2d { 0.003 } else { 0.6 };
                    draw(&mut lines, camera, *p * scale, demo.emitter() * scale, mode == Mode::Spatial3d);
                }
            }
        } else if mode == Mode::Pitch {
            demo.frequency = (demo.frequency + delta as f32 * 20.).clamp(100., 1000.);
            detail = format!("{} Hz", demo.frequency);
            if trigger || delta != 0 {
                info!("Pitch: {detail}");
            }
        } else if mode == Mode::Control {
            let ramp = (held(KeyCode::Equal) - held(KeyCode::Minus)) as f32;
            demo.volume = (demo.volume + delta as f32 * 0.05 + ramp * dt).clamp(0., 1.);
            demo.muted ^= pressed(KeyCode::KeyM);
            detail = format!("{:.0}% {}", demo.volume * 100., if demo.muted { "muted" } else { "" });
        }
        let mut status = if demo.unavailable { "Output unavailable" } else if demo.completed > 0 { "Finished" } else { "Ready" };
        let gain = demo.volume;
        for (entity, owner, mut voice, sink, spatial, mut transform) in &mut voices {
            if owner.parent() != root {
                continue;
            }
            transform.translation = demo.emitter();
            if sink.as_ref().is_some_and(|s| s.empty()) || spatial.is_some_and(|s| s.empty()) {
                demo.completed += 1;
                commands.entity(entity).despawn();
                status = "Finished";
                continue;
            }
            if sink.is_none() && spatial.is_none() {
                // A plugin can be installed even when no device is available.
                voice.queued += dt;
                status = "Waiting for output";
                if voice.queued > 1. {
                    demo.unavailable = true;
                    commands.entity(entity).despawn();
                }
                if mode == Mode::Control {
                    trigger = false;
                }
                continue;
            }
            status = "Playing";
            let Some(mut sink) = sink else { continue };
            if mode == Mode::Control {
                if trigger {
                    sink.toggle_playback();
                    trigger = false;
                }
                if sink.is_muted() != demo.muted {
                    sink.toggle_mute();
                }
                sink.set_volume(Volume::Linear(gain));
                if sink.is_paused() {
                    status = "Paused";
                } else {
                    sink.set_speed(((time.elapsed_secs() / 5.).sin() + 1.).max(0.1));
                }
                detail.push_str(&format!(" {:.1}s  {:.2}x", sink.position().as_secs_f32(), sink.speed()));
            } else if mode == Mode::Soundtrack {
                voice.outgoing |= trigger;
                let step = if voice.outgoing { -dt } else { dt };
                voice.gain = (voice.gain + step * 2.).clamp(0., 1.);
                sink.set_volume(Volume::Linear(gain * voice.gain));
                if voice.outgoing && voice.gain == 0. {
                    commands.entity(entity).despawn();
                }
            }
        }
        if trigger {
            demo.presses += 1;
            demo.unavailable = false;
            let fade = mode == Mode::Soundtrack;
            let mut settings = PlaybackSettings::ONCE
                .with_spatial(demo.listener.is_some())
                .with_volume(Volume::Linear(if fade { 0. } else { gain }));
            if mode == Mode::Spatial2d {
                settings = settings.with_spatial_scale(SpatialScale::new_2d(0.01));
            }
            let mut player = commands.spawn((
                ChildOf(root),
                Transform::from_translation(demo.emitter()),
                Voice {
                    gain: 0.,
                    outgoing: false,
                    queued: 0.,
                },
                if demo.muted {
                    settings.muted()
                } else {
                    settings
                },
            ));
            if matches!(mode, Mode::Audio | Mode::Control | Mode::Burst) {
                let handle = demo.sample.get_or_insert_with(|| samples.add(wav(mode)));
                player.insert(AudioPlayer(handle.clone()));
            } else if mode == Mode::Pitch {
                let pitch = Pitch::new(demo.frequency, Duration::from_millis(350));
                player.insert(AudioPlayer(pitches.add(pitch)));
            } else {
                let effect = match mode {
                    Mode::Soundtrack if demo.presses % 2 == 1 => Effect::Wind,
                    Mode::Soundtrack => Effect::Rain,
                    _ => Effect::Sine,
                };
                player.insert(AudioPlayer(effects.add(effect)));
            }
            status = "Queued";
        }
        if mode == Mode::Soundtrack && demo.presses > 0 {
            detail = if demo.presses % 2 == 1 {
                "Wind"
            } else {
                "Rain"
            }
            .into();
        }
        text.0 = format!("{status}  |  Triggers: {}  {detail}", demo.presses);
    }
}

fn draw(lines: &mut GizmoAsset, camera: &GlobalTransform, listener: Vec3, emitter: Vec3, depth: bool) {
    lines.clear();
    let tilt = if depth {
        Quat::from_rotation_x(0.5)
    } else {
        Quat::IDENTITY
    };
    let point = |p| camera.transform_point(Vec3::NEG_Z * 7. + tilt * p);
    let blue = Color::srgb(0.2, 0.8, 1.);
    let gold = Color::srgb(1., 0.75, 0.15);
    if depth {
        for i in -3..=3 {
            let x = i as f32 * 0.5;
            let grid = Color::srgb(0.25, 0.35, 0.45);
            lines.line(
                point(Vec3::new(x, 0., -1.5)),
                point(Vec3::new(x, 0., 1.5)),
                grid,
            );
            lines.line(
                point(Vec3::new(-1.5, 0., x)),
                point(Vec3::new(1.5, 0., x)),
                grid,
            );
        }
    }
    lines.sphere(point(emitter), 0.15, gold);
    lines.sphere(point(listener), 0.12, blue);
    lines.line(
        point(listener - Vec3::X * 0.4),
        point(listener + Vec3::X * 0.4),
        blue,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_sources_have_finite_non_silent_envelopes() {
        for effect in [Effect::Sine, Effect::Burst, Effect::Wind, Effect::Rain] {
            let mut samples = effect.decoder();
            assert_eq!(samples.next(), Some(0.));
            assert!(samples.by_ref().take(240).any(|v| v.abs() > 0.01));
            assert_eq!(samples.last(), Some(0.));
            assert_eq!(effect.decoder().count(), effect.frames() as usize);
        }
    }

    #[test]
    fn space_is_gated_and_players_are_owned_by_the_scene() {
        // Use in-memory asset stores only. Never install AudioPlugin or open a device.
        for id in [
            "audio",
            "audio_control",
            "decodable",
            "soundtrack",
            "spatial_audio_2d",
            "spatial_audio_3d",
            "pitch",
            "play_sound_effect",
        ] {
            let mut app = App::new();
            app.init_resource::<Time>()
                .init_resource::<Assets<Pitch>>()
                .init_resource::<Assets<AudioSource>>()
                .init_resource::<Assets<Effect>>()
                .init_resource::<ButtonInput<KeyCode>>();
            plugin(&mut app);
            let root = app.world_mut().spawn_empty().id();
            assert!(spawn(id, root, &mut app.world_mut().commands()));
            app.world_mut().flush();
            let mut players = app
                .world_mut()
                .query_filtered::<(&ChildOf, &PlaybackSettings), With<Voice>>();
            app.update();
            assert_eq!(players.iter(app.world()).count(), 0);
            app.insert_resource(ControlsBlocked(true));
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Space);
            app.update();
            assert_eq!(players.iter(app.world()).count(), 0);
            app.insert_resource(ControlsBlocked(false));
            app.update();
            let (parent, settings) = players.single(app.world()).unwrap();
            assert_eq!(parent.parent(), root);
            assert_eq!(settings.spatial, id.starts_with("spatial_audio_"));
            if id == "audio_control" {
                let entity = app.world_mut().query_filtered::<Entity, With<Voice>>().single(app.world()).unwrap();
                let handle = &app.world().get::<AudioPlayer>(entity).unwrap().0;
                let decoded = app.world().resource::<Assets<AudioSource>>().get(handle).unwrap().decoder();
                let (player, _output) = rodio::Player::new();
                player.append(decoded);
                app.world_mut().entity_mut(entity).insert(AudioSink::new(player));
                let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                input.press(KeyCode::KeyM);
                input.press(KeyCode::ArrowUp);
                app.update();
                let sink = app.world().get::<AudioSink>(entity).unwrap();
                assert!(sink.is_muted() && sink.is_paused());
                assert_eq!(sink.volume(), Volume::Linear(0.25));
                app.update();
                let sink = app.world().get::<AudioSink>(entity).unwrap();
                assert!(!sink.is_muted() && !sink.is_paused());
                let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                input.reset_all();
                input.press(KeyCode::Minus);
                app.world_mut().resource_mut::<Time>().advance_by(Duration::from_millis(100));
                app.update();
                let sink = app.world().get::<AudioSink>(entity).unwrap();
                assert!(sink.speed() > 1.);
                assert!(sink.volume().to_linear() < 0.25);
            }
            app.world_mut().despawn(root);
            assert_eq!(players.iter(app.world()).count(), 0);
        }
    }
}
