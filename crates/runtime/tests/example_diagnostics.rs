//! Logging, diagnostics and asset loading criteria in checks/bevy-examples/cases.txt.
use arcana_runtime::HeadlessPlugin;
use bevy::{
    asset::{
        io::{
            memory::{Dir, MemoryAssetReader},
            AssetSourceBuilder, AssetSourceId, Reader,
        },
        AssetLoader, LoadContext, LoadState,
    },
    diagnostic::{
        Diagnostic, DiagnosticPath, Diagnostics, DiagnosticsStore, FrameTimeDiagnosticsPlugin,
        LogDiagnosticsPlugin, RegisterDiagnostic,
    },
    ecs::schedule::SingleThreadedExecutor,
    log::{
        tracing::{field::Field, Event, Subscriber},
        tracing_subscriber::{filter::LevelFilter, layer::Context, prelude::*, registry, Layer},
    },
    prelude::*,
    time::TimeUpdateStrategy,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<String>>>);

impl<S: Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &Event, _: Context<S>) {
        event.record(&mut |field: &Field, value: &dyn std::fmt::Debug| {
            if field.name() == "message" {
                let meta = event.metadata();
                let line = format!(
                    "{} {} {}: {value:?}",
                    meta.level(),
                    meta.target(),
                    meta.name()
                );
                println!("{line}");
                self.0.lock().unwrap().push(line);
            }
        });
    }
}

#[test]
fn logs() {
    let events = Capture::default();
    let _guard = registry()
        .with(events.clone())
        .with(LevelFilter::INFO)
        .set_default();
    debug!("hidden");
    info!(name: "load", target: "scene", "loaded {} entities", 3);
    warn!(name: "load", target: "scene", "missing texture");
    error!(name: "load", target: "scene", "load failed");
    assert_eq!(
        *events.0.lock().unwrap(),
        [
            "INFO scene load: loaded 3 entities",
            "WARN scene load: missing texture",
            "ERROR scene load: load failed",
        ]
    );
}

#[test]
fn log_layers() {
    let all = Capture::default();
    let warnings = Capture::default();
    let _guard = registry()
        .with(all.clone())
        .with(warnings.clone().with_filter(LevelFilter::WARN))
        .set_default();
    info!(name: "boot", target: "app", "startup");
    warn!(name: "frame", target: "render", "slow frame");
    let all = all.0.lock().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0], "INFO app boot: startup");
    assert_eq!(all[1], "WARN render frame: slow frame");
    assert_eq!(*warnings.0.lock().unwrap(), all[1..]);
}

fn log_every<const N: usize>(app: &mut App, wait_duration: Duration, paths: [DiagnosticPath; N]) {
    app.add_plugins(LogDiagnosticsPlugin {
        wait_duration,
        ..LogDiagnosticsPlugin::filtered(paths.into())
    })
    // Keep the plugin's log calls on the test thread with its scoped subscriber.
    .edit_schedule(PostUpdate, |schedule| {
        schedule.set_executor(SingleThreadedExecutor::default());
    });
}

#[test]
fn log_diagnostics() {
    let mut app = App::new();
    app.add_plugins((
        HeadlessPlugin {
            timestep: Duration::from_millis(20),
            ..default()
        },
        FrameTimeDiagnosticsPlugin::new(2),
    ));
    log_every(
        &mut app,
        Duration::from_millis(40),
        [
            FrameTimeDiagnosticsPlugin::FPS,
            FrameTimeDiagnosticsPlugin::FRAME_TIME,
        ],
    );
    let events = Capture::default();
    let _guard = registry()
        .with(events.clone())
        .with(LevelFilter::INFO)
        .set_default();
    app.update();
    assert!(events.0.lock().unwrap().is_empty());
    app.update();
    assert_eq!(events.0.lock().unwrap().len(), 2);
    let faster = Duration::from_millis(10);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(faster));
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(events.0.lock().unwrap().len(), 2);
    app.update();
    let lines = events.0.lock().unwrap();
    assert_eq!(lines.len(), 4);
    for (pair, (fps, ms)) in lines.chunks_exact(2).zip([(50.0, 20.0), (100.0, 10.0)]) {
        for (name, avg) in [
            ("fps", format!("(avg {fps:.6})")),
            ("frame_time", format!("(avg {ms:.6}ms)")),
        ] {
            assert!(
                pair.iter()
                    .any(|line| line.contains(name) && line.ends_with(&avg)),
                "{pair:?}"
            );
        }
    }
}

const COUNT: DiagnosticPath = DiagnosticPath::const_new("scene/items");

fn counter_app() -> App {
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_diagnostic(Diagnostic::new(COUNT).with_max_history_length(2))
        .add_systems(
            Update,
            |mut diagnostics: Diagnostics, mut count: Local<u32>| {
                diagnostics.add_measurement(&COUNT, || {
                    *count += 1;
                    f64::from(*count)
                });
            },
        );
    app
}

fn counter(app: &App) -> &Diagnostic {
    app.world()
        .resource::<DiagnosticsStore>()
        .get(&COUNT)
        .unwrap()
}

#[test]
fn custom_diagnostic() {
    let mut app = counter_app();
    log_every(&mut app, Duration::from_millis(1), [COUNT]);
    let events = Capture::default();
    let _guard = registry()
        .with(events.clone())
        .with(LevelFilter::INFO)
        .set_default();
    assert_eq!(counter(&app).value(), None);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(counter(&app).value(), Some(3.0));
    assert_eq!(counter(&app).history_len(), 2);
    assert_eq!(counter(&app).average(), Some(2.5));
    let lines = events.0.lock().unwrap();
    assert_eq!(lines.len(), 3);
    for (line, avg) in lines.iter().zip([1.0, 1.5, 2.5]) {
        assert!(
            line.contains("scene/items") && line.ends_with(&format!("(avg {avg:.6})")),
            "{line}"
        );
    }
}

#[test]
fn enabling_disabling_diagnostic() {
    let mut app = counter_app();
    app.update();
    assert_eq!(counter(&app).value(), Some(1.0));
    app.world_mut()
        .resource_mut::<DiagnosticsStore>()
        .get_mut(&COUNT)
        .unwrap()
        .is_enabled = false;
    app.update();
    assert_eq!(counter(&app).history_len(), 1);
    assert_eq!(counter(&app).value(), Some(1.0));
    app.world_mut()
        .resource_mut::<DiagnosticsStore>()
        .get_mut(&COUNT)
        .unwrap()
        .is_enabled = true;
    app.update();
    // The disabled frame must not even have evaluated the measurement closure.
    assert_eq!(counter(&app).value(), Some(2.0));
}

#[derive(Asset, TypePath)]
struct Score {
    level: u8,
    points: u32,
}

#[derive(TypePath)]
struct ScoreLoader;

impl AssetLoader for ScoreLoader {
    type Asset = Score;
    type Settings = ();
    type Error = std::io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<Score, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let [level, a, b, c, d]: [u8; 5] = bytes.try_into().map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "expected five bytes")
        })?;
        Ok(Score {
            level,
            points: u32::from_le_bytes([a, b, c, d]),
        })
    }

    fn extensions(&self) -> &[&str] {
        &["score"]
    }
}

#[test]
fn custom_asset_loader() {
    let root = Dir::default();
    let mut bytes = vec![7];
    bytes.extend(1234_u32.to_le_bytes());
    root.insert_asset("level.score".as_ref(), bytes);
    root.insert_asset("broken.score".as_ref(), vec![1]);
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_asset_source(
            AssetSourceId::Default,
            AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: root.clone() })),
        )
        .add_plugins(AssetPlugin::default())
        .init_asset::<Score>()
        .register_asset_loader(ScoreLoader);
    let server = app.world().resource::<AssetServer>().clone();
    let good = server.load::<Score>("level.score");
    let bad = server.load::<Score>("broken.score");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.update();
        let loaded = server.load_state(good.id());
        let failed = server.load_state(bad.id());
        if matches!(loaded, LoadState::Loaded) && matches!(failed, LoadState::Failed(_)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "level: {loaded:?}, broken: {failed:?}"
        );
        std::thread::yield_now();
    }
    let scores = app.world().resource::<Assets<Score>>();
    let score = scores.get(&good).unwrap();
    println!("level: {}, points: {}", score.level, score.points);
    assert_eq!((score.level, score.points), (7, 1234));
    assert!(scores.get(&bad).is_none());
}
