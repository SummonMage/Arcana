//! Audio cases from checks/bevy-examples. Capture Bevy's actual stereo mix, not a
//! mock sink. Each case runs in a fresh process because ALSA configuration is global.
#![cfg(target_os = "linux")]

use arcana_runtime::HeadlessPlugin;
use bevy::{
    audio::{AddAudioSource, AudioPlugin, ChannelCount, SampleRate, Source, SpatialScale, Volume},
    prelude::*,
};
use std::{
    env, fs,
    io::{self, PipeReader, Read},
    os::fd::AsRawFd,
    panic::{self, AssertUnwindSafe},
    process::Command,
    thread,
    time::Duration,
};

const RATE: usize = 44_100;

fn capture(name: &str, case: impl FnOnce(&mut App, &mut PipeReader)) {
    let cwd = env::current_dir().unwrap();
    if env::var("ARCANA_AUDIO_CASE").as_deref() != Ok(name) {
        let dir = env::temp_dir().join(format!("arcana-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let result = Command::new(env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .current_dir(&dir)
            .env("ARCANA_AUDIO_CASE", name)
            .env("ALSA_CONFIG_PATH", dir.join("capture.conf"))
            .status();
        fs::remove_dir_all(dir).unwrap();
        assert!(result.unwrap().success());
        return;
    }

    // No system configuration, hardware, or fallback devices. The bounded pipe
    // also keeps the unclocked null device from racing ahead of the test.
    assert_eq!(
        env::var_os("ALSA_CONFIG_PATH").unwrap(),
        cwd.join("capture.conf")
    );
    let (mut reader, writer) = io::pipe().unwrap();
    fs::write(
        "capture.conf",
        format!(
            r#"pcm.default {{
                type file
                slave.pcm {{ type null }}
                file "/proc/self/fd/{}"
                format raw
            }}"#,
            writer.as_raw_fd()
        ),
    )
    .unwrap();
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>().add_plugins((
        HeadlessPlugin::default(),
        TransformPlugin,
        bevy::state::app::StatesPlugin,
        AssetPlugin {
            file_path: cwd.to_str().unwrap().into(),
            ..default()
        },
        AudioPlugin::default(),
    ));
    drop(writer);
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        app.finish();
        app.cleanup();
        case(&mut app, &mut reader);
    }));
    // Drain even on assertion failure: CPAL joins the writer on shutdown.
    thread::spawn(move || io::copy(&mut reader, &mut io::sink()));
    if let Err(error) = result {
        panic::resume_unwind(error);
    }
}

fn frames(input: &mut PipeReader, count: usize) -> Vec<[f32; 2]> {
    let mut bytes = vec![0; count * 8];
    input.read_exact(&mut bytes).unwrap();
    bytes
        .chunks_exact(8)
        .map(|frame| {
            [
                f32::from_le_bytes(frame[..4].try_into().unwrap()),
                f32::from_le_bytes(frame[4..].try_into().unwrap()),
            ]
        })
        .collect()
}

fn settled(input: &mut PipeReader) -> Vec<[f32; 2]> {
    // Discard samples buffered before the last ECS update.
    frames(input, RATE);
    frames(input, RATE / 4)
}

fn level(samples: &[[f32; 2]], channel: usize) -> f32 {
    (samples.iter().map(|s| s[channel].powi(2)).sum::<f32>() / samples.len() as f32).sqrt()
}

fn frequency(samples: &[[f32; 2]]) -> f32 {
    let crossings = samples
        .windows(2)
        .filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0)
        .count();
    crossings as f32 * RATE as f32 / samples.len() as f32
}

fn press(app: &mut App, key: KeyCode) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(key);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset(key);
}

#[test]
fn audio() {
    capture("audio", |app, input| {
        // Vorbis is the file codec enabled in this workspace. Generate a
        // non-musical calibration signal locally, with no external media.
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=997:duration=2",
                    "-c:a",
                    "libvorbis",
                    "probe.ogg",
                ])
                .status()
                .unwrap()
                .success()
        );
        let source = app.world().resource::<AssetServer>().load("probe.ogg");
        let player = app.world_mut().spawn(AudioPlayer::new(source)).id();
        for _ in 0..200 {
            app.update();
            if app.world().get::<AudioSink>(player).is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(app.world().get::<AudioSink>(player).is_some());
        let samples = settled(input);
        assert!(level(&samples, 0) > 0.05);
        assert!((frequency(&samples) - 997.0).abs() < 5.0);
        frames(input, RATE);
        assert!(level(&settled(input), 0) < 0.001);
        assert!(app.world().get::<AudioSink>(player).unwrap().empty());
    });
}

fn probe(app: &mut App, hz: f32) -> Handle<Pitch> {
    app.world_mut()
        .resource_mut::<Assets<Pitch>>()
        .add(Pitch::new(hz, Duration::from_secs(2)))
}

#[test]
fn audio_control() {
    capture("audio_control", |app, input| {
        let source = probe(app, 997.0);
        let id = app
            .world_mut()
            .spawn((AudioPlayer(source), PlaybackSettings::LOOP))
            .id();
        let display = app.world_mut().spawn(Text::default()).id();
        app.add_systems(
            Update,
            |keys: Res<ButtonInput<KeyCode>>,
             mut sink: Single<&mut AudioSink>,
             mut text: Single<&mut Text>| {
                if keys.just_pressed(KeyCode::Space) {
                    sink.toggle_playback();
                }
                if keys.just_pressed(KeyCode::KeyM) {
                    sink.toggle_mute();
                }
                if keys.just_pressed(KeyCode::Minus) {
                    sink.set_volume(Volume::Linear(0.2));
                }
                text.0 = format!("{:?}", sink.position());
            },
        );
        app.update();
        let normal = settled(input);
        let sink = app.world().get::<AudioSink>(id).unwrap();
        assert!(level(&normal, 0) > 0.4);
        assert!(sink.position() > Duration::ZERO);
        press(app, KeyCode::Space);
        assert!(level(&settled(input), 0) < 0.001);
        app.update();
        let sink = app.world().get::<AudioSink>(id).unwrap();
        let paused = sink.position();
        assert!(sink.is_paused());
        assert_eq!(
            app.world().get::<Text>(display).unwrap().0,
            format!("{paused:?}")
        );
        assert!(level(&settled(input), 0) < 0.001);
        assert_eq!(sink.position(), paused);
        sink.set_speed(1.5);
        press(app, KeyCode::Space);
        press(app, KeyCode::Minus);
        let faster = settled(input);
        assert!((frequency(&faster) - 1495.5).abs() < 8.0);
        assert!((level(&faster, 0) / level(&normal, 0) - 0.2).abs() < 0.01);
        press(app, KeyCode::KeyM);
        assert_ne!(
            app.world().get::<Text>(display).unwrap().0,
            format!("{paused:?}")
        );
        assert!(level(&settled(input), 0) < 0.001);
        press(app, KeyCode::KeyM);
        assert!((level(&settled(input), 0) - level(&faster, 0)).abs() < 0.01);
    });
}

#[derive(Asset, TypePath)]
struct Calibration;

struct SineDecoder(usize);

impl Decodable for Calibration {
    type Decoder = SineDecoder;

    fn decoder(&self) -> SineDecoder {
        SineDecoder(0)
    }
}

impl Iterator for SineDecoder {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        self.0 = (self.0 + 1) % 100;
        Some((std::f32::consts::TAU * self.0 as f32 / 100.0).sin() * 0.25)
    }
}

impl Source for SineDecoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(1).unwrap()
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE as u32).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

fn calibration(app: &mut App) -> Handle<Calibration> {
    app.add_audio_source::<Calibration>();
    app.world_mut()
        .resource_mut::<Assets<Calibration>>()
        .add(Calibration)
}

#[test]
fn decodable() {
    capture("decodable", |app, input| {
        let source = calibration(app);
        app.world_mut().spawn(AudioPlayer(source));
        app.update();
        for _ in 0..2 {
            let samples = settled(input);
            assert!((frequency(&samples) - 441.0).abs() < 5.0);
            assert!((level(&samples, 0) - 0.25 / 2.0_f32.sqrt()).abs() < 0.001);
            assert!(samples.iter().all(|frame| frame[0] == frame[1]));
        }
    });
}

#[test]
fn pitch() {
    capture("pitch", |app, input| {
        #[derive(Resource)]
        struct Hertz(f32);

        app.insert_resource(Hertz(997.0)).add_systems(
            Update,
            |mut commands: Commands,
             key: Res<ButtonInput<KeyCode>>,
             mut hz: ResMut<Hertz>,
             mut tones: ResMut<Assets<Pitch>>| {
                let step = 2.0_f32.powf(1.0 / 12.0);
                if key.just_pressed(KeyCode::ArrowUp) {
                    hz.0 *= step;
                }
                if key.just_pressed(KeyCode::ArrowDown) {
                    hz.0 /= step;
                }
                if key.just_pressed(KeyCode::Space) {
                    println!("Pitch: {} Hz", hz.0);
                    let tone = tones.add(Pitch::new(hz.0, Duration::from_millis(200)));
                    commands.spawn((AudioPlayer(tone), PlaybackSettings::DESPAWN));
                }
            },
        );
        for key in [KeyCode::ArrowUp, KeyCode::ArrowDown] {
            press(app, key);
            press(app, KeyCode::Space);
            let expected = app.world().resource::<Hertz>().0;
            if key == KeyCode::ArrowUp {
                assert!(expected > 1000.0);
            } else {
                assert!((expected - 997.0).abs() < 0.01);
            }
            let mix = frames(input, RATE * 2);
            let start = mix.iter().position(|s| s[0].abs() > 0.01).unwrap();
            let end = mix.iter().rposition(|s| s[0].abs() > 0.01).unwrap();
            assert!((end - start).abs_diff(RATE / 5) < 10);
            assert!((frequency(&mix[start..=end]) - expected).abs() < 6.0);
            app.update();
        }
    });
}

#[test]
fn play_sound_effect() {
    capture("play_sound_effect", |app, input| {
        #[derive(Message)]
        struct Trigger;

        let effect = probe(app, 731.0);
        app.add_message::<Trigger>().add_systems(
            Update,
            (
                |keys: Res<ButtonInput<KeyCode>>, mut events: MessageWriter<Trigger>| {
                    if keys.just_pressed(KeyCode::Space) {
                        events.write(Trigger);
                    }
                },
                move |mut commands: Commands, mut events: MessageReader<Trigger>| {
                    for _ in events.read() {
                        commands.spawn((
                            AudioPlayer(effect.clone()),
                            PlaybackSettings::DESPAWN.with_duration(Duration::from_millis(100)),
                        ));
                    }
                },
            )
                .chain(),
        );
        let mut previous = None;
        for _ in 0..2 {
            press(app, KeyCode::Space);
            let world = app.world_mut();
            let id = world
                .query_filtered::<Entity, With<AudioSink>>()
                .single(world)
                .unwrap();
            assert_ne!(previous, Some(id));
            previous = Some(id);
            let mix = frames(input, RATE * 2);
            let active = mix.iter().filter(|s| s[0].abs() > 0.01).count();
            assert!((RATE / 11..=RATE / 10).contains(&active));
            app.update();
            assert!(app.world().get_entity(id).is_err());
            assert!(level(&settled(input), 0) < 0.001);
        }
    });
}

// Measure the two independent diagnostic carriers in the same mix. Using
// quadrature makes the result independent of when the source began playing.
fn amplitude(samples: &[[f32; 2]], hz: f32) -> f32 {
    let mut projection = Vec2::ZERO;
    for (i, frame) in samples.iter().enumerate() {
        let phase = std::f32::consts::TAU * hz * i as f32 / RATE as f32;
        projection += Vec2::from_angle(phase) * frame[0];
    }
    2.0 * projection.length() / samples.len() as f32
}

#[test]
fn soundtrack() {
    capture("soundtrack", |app, input| {
        #[derive(Component, States, Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
        enum Scene {
            #[default]
            Menu,
            Game,
        }

        app.init_state::<Scene>().add_systems(
            Update,
            |scene: Res<State<Scene>>, mut tracks: Query<(&Scene, &mut AudioSink)>| {
                for (track, mut sink) in &mut tracks {
                    let delta = if track == scene.get() { 0.1 } else { -0.1 };
                    let gain = (sink.volume().to_linear() + delta).clamp(0.0, 0.4);
                    sink.set_volume(Volume::Linear(gain));
                }
            },
        );
        for (scene, hz, gain) in [(Scene::Menu, 716.0, 0.4), (Scene::Game, 1232.0, 0.0)] {
            let source = probe(app, hz);
            app.world_mut().spawn((
                scene,
                AudioPlayer(source),
                PlaybackSettings::LOOP.with_volume(Volume::Linear(gain)),
            ));
        }
        app.update();
        app.world_mut()
            .resource_mut::<NextState<Scene>>()
            .set(Scene::Game);
        for step in 0..=4 {
            let mix = settled(input);
            let gain = step as f32 * 0.1;
            assert!((amplitude(&mix, 716.0) - (0.4 - gain)).abs() < 0.01);
            assert!((amplitude(&mix, 1232.0) - gain).abs() < 0.01);
            app.update();
        }
    });
}

fn spatial_player(app: &mut App, scale: SpatialScale) -> Entity {
    // Use a continuous device-rate signal. Rodio can swap channels at a
    // resampling span boundary when spatializing a finite mono source.
    let source = calibration(app);
    app.world_mut()
        .spawn((
            AudioPlayer(source),
            PlaybackSettings::ONCE
                .with_volume(Volume::Linear(4.0)) // unit peak
                .with_spatial(true)
                .with_spatial_scale(scale),
            Transform::default(),
        ))
        .id()
}

fn listen(app: &mut App, input: &mut PipeReader, listener: Entity, position: Vec3) -> [f32; 2] {
    app.world_mut()
        .get_mut::<Transform>(listener)
        .unwrap()
        .translation = position;
    app.update();
    let mix = settled(input);
    [level(&mix, 0), level(&mix, 1)]
}

// In both lateral tests, put the ears 1 and 3 audio units from the emitter.
// Rodio caps inverse-square gain at 1, so at 0.5 and 1.5 units its channel
// modifiers nearly cancel the distance contrast instead of giving a clear pan.
#[test]
fn spatial_audio_2d() {
    capture("spatial_audio_2d", |app, input| {
        let player = spatial_player(app, SpatialScale::new_2d(0.01));
        app.world_mut()
            .entity_mut(player)
            .insert(Sprite::from_color(Color::WHITE, Vec2::splat(32.0)));
        app.world_mut().spawn(Camera2d);
        let listener = app
            .world_mut()
            .spawn((SpatialListener::new(200.0), Transform::default()))
            .id();
        let [l, r] = listen(app, input, listener, Vec3::new(-200.0, 0.0, 500.0));
        assert!(r > 0.1 && r > 2.0 * l, "left={l}, right={r}");
        let [l, r] = listen(app, input, listener, Vec3::new(200.0, 0.0, 500.0));
        assert!(l > 0.1 && l > 2.0 * r, "left={l}, right={r}");
    });
}

#[test]
fn spatial_audio_3d() {
    capture("spatial_audio_3d", |app, input| {
        let player = spatial_player(app, SpatialScale::new(1.0));
        let listener = app
            .world_mut()
            .spawn((SpatialListener::new(2.0), Transform::default()))
            .id();
        let [l, r] = listen(app, input, listener, Vec3::new(-2.0, 0.0, 0.0));
        assert!(r > 0.1 && r > 2.0 * l, "left={l}, right={r}");
        let [near, right] = listen(app, input, listener, Vec3::Z);
        assert!(near > 0.1 && (near - right).abs() < 0.001);
        let [far, right] = listen(app, input, listener, Vec3::new(0.0, 3.0, 4.0));
        assert!(far > 0.0 && far < near * 0.1 && (far - right).abs() < 0.001);
        app.world_mut()
            .get_mut::<Transform>(player)
            .unwrap()
            .translation = Vec3::new(-2.0, 3.0, 4.0);
        app.update();
        let moved = settled(input);
        assert!(level(&moved, 0) > 2.0 * level(&moved, 1));
    });
}
