//! Use the window itself, not a second implementation of the player renderer.
use super::*;
use std::os::unix::fs::MetadataExt;
use std::process::Child;
use std::thread::sleep;
use std::time::{Duration, Instant};

struct Player(Child);

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn xdo(args: &[&str]) {
    assert!(Command::new("xdotool")
        .args(args)
        .status()
        .unwrap()
        .success());
}

fn frame(window: &str) -> Vec<u8> {
    let result = Command::new("import")
        .args([
            "-window", window, "-depth", "8", "-resize", "640x360!", "rgb:-",
        ])
        .output()
        .expect("ImageMagick import");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout.len(), 640 * 360 * 3);
    result.stdout
}

fn changed(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    assert_eq!(a.len() % 3, 0);
    a.chunks_exact(3)
        .zip(b.chunks_exact(3))
        .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8))
        .count()
}

#[test]
fn comparison_counts_changed_pixels_not_channels() {
    let reference = [0; 600];
    let mut frame = reference;
    frame[..300].fill(9);
    frame[300..].fill(8);
    assert_eq!(changed(&reference, &frame), 100);
    frame[..300].fill(0);
    assert_eq!(changed(&reference, &frame), 0);
    frame[599] = 255;
    assert_eq!(changed(&reference, &frame), 1);
}

fn region_changes(a: &[u8], b: &[u8], x: std::ops::Range<usize>) -> usize {
    let columns = x.start * 3..x.end * 3;
    a.chunks_exact(640 * 3)
        .zip(b.chunks_exact(640 * 3))
        .map(|(a, b)| changed(&a[columns.clone()], &b[columns.clone()]))
        .sum()
}

fn launch(path: &Path, slot: Option<&Path>) -> (Player, String, PathBuf) {
    let clock = path.with_extension("clock");
    fs::write(&clock, []).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_arcana-player"));
    command.arg(path).arg("--window").env("ARCANA_SCREENSHOT_CLOCK", &clock);
    command.env_remove("ARCANA_WALK_SAVE");
    if let Some(slot) = slot {
        command.env("ARCANA_WALK_SAVE", slot);
    }
    let mut player = Player(command.spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(90);
    let pid = player.0.id().to_string();
    let window = loop {
        assert!(player.0.try_wait().unwrap().is_none(), "player exited");
        assert!(Instant::now() < deadline, "no player window for {path:?}");
        let output = Command::new("xdotool")
            .args(["search", "--onlyvisible", "--pid", &pid])
            .output()
            .unwrap();
        if let Some(id) = std::str::from_utf8(&output.stdout).unwrap().lines().next() {
            break id.to_owned();
        }
        sleep(Duration::from_millis(200));
    };
    xdo(&["windowfocus", &window]);
    (player, window, clock)
}

fn capture(path: &Path) -> [Vec<u8>; 4] {
    let (mut player, window, clock) = launch(path, None);
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut settled = |before: Option<&[u8]>, hidden: bool| {
        let mut last = frame(&window);
        let mut consecutive = 0;
        let mut last_key = Instant::now();
        loop {
            sleep(Duration::from_millis(400));
            assert!(player.0.try_wait().unwrap().is_none(), "player exited");
            let current = frame(&window);
            // Require both the red sprite and the white HUD text, not two
            // identical clear frames during shader/pipeline initialization.
            let sprite = current
                .chunks_exact(3)
                .filter(|p| p[0] > 240 && p[1] < 15 && p[2] < 15)
                .count();
            let text = current
                .chunks_exact(3)
                .take(640 * 32)
                .enumerate()
                .filter(|(i, p)| i % 640 < 110 && p.iter().all(|v| *v > 220))
                .count();
            // llvmpipe can finish the UI pipelines before the mesh. Wait for
            // the blue object in the middle before sending the toggle.
            let mesh = current
                .chunks_exact(3)
                .enumerate()
                .filter(|(i, p)| {
                    (260..380).contains(&(i % 640))
                        && (140..245).contains(&(i / 640))
                        && p[0] < 55
                        && p[2] > 25
                        && p[2] > p[0].saturating_add(20)
                })
                .count();
            assert!(Instant::now() < deadline,
                "frame never settled: {path:?}, after key: {}, sprite={sprite} HUD={text} mesh={mesh} changes={}",
                before.is_some(), changed(&last, &current));
            if hidden && last_key.elapsed() > Duration::from_secs(8) && mesh > 1000 {
                press(&window, "space");
                last_key = Instant::now();
            }
            let visible = if hidden {
                mesh < 100
            } else {
                mesh > 1000
            };
            if sprite > 800
                && text > 25
                && changed(&last, &current) < 50
                && visible
                && before.is_none_or(|b| changed(b, &current) > 500)
            {
                consecutive += 1;
                if consecutive >= 4 {
                    return current;
                }
            } else {
                consecutive = 0;
            }
            last = current;
        }
    };
    let start = settled(None, false);
    let mut step = |before: &[u8], ms: usize| {
        fs::write(&clock, vec![0; ms / 250]).unwrap();
        let next = settled(Some(before), false);
        let sprite = region_changes(before, &next, 80..245);
        let spin = region_changes(before, &next, 270..370);
        let fire = region_changes(before, &next, 400..500);
        eprintln!("{path:?}: {ms}ms changed pixels: sprite={sprite} spin={spin} fire={fire}");
        assert!(sprite > 500 && spin > 100 && fire > 100);
        next
    };
    let quarter = step(&start, 250);
    let before = step(&quarter, 500);
    press(&window, "space");
    let after = settled(Some(&before), true);
    eprintln!(
        "{path:?}: Space changed {} pixels",
        changed(&before, &after)
    );
    [start, quarter, before, after]
}

fn press(window: &str, key: &str) {
    // winit uses physical evdev codes plus X11's offset of eight. On the
    // private rootful Xwayland, resolving the F5 keysym produced AltLeft.
    let key = match key {
        "F5" => "71",
        "F9" => "75",
        other => other,
    };
    xdo(&["windowfocus", "--sync", window]);
    sleep(Duration::from_millis(250));
    // Send one edge, not a one-second hold that can auto-repeat and overwrite
    // the next checkpoint while software rendering is still catching up.
    xdo(&["key", "--delay", "80", "--window", window, key]);
    sleep(Duration::from_millis(250));
}

fn save(window: &str, slot: &Path) -> serde_json::Value {
    // F9 may still need the old checkpoint. Hold it open until the player's
    // atomic rename proves F5 ran, even if the new bytes are identical.
    let previous = slot.try_exists().unwrap().then(|| fs::File::open(slot).unwrap());
    let old_inode = previous.as_ref().map(|file| file.metadata().unwrap().ino());
    let deadline = Instant::now() + Duration::from_secs(60);
    press(window, "F5");
    while !slot.try_exists().unwrap() || Some(fs::metadata(slot).unwrap().ino()) == old_inode {
        assert!(Instant::now() < deadline, "player did not save to {slot:?}");
        sleep(Duration::from_millis(50));
    }
    serde_json::from_slice(&fs::read(slot).unwrap()).unwrap()
}

fn walk(window: &str, clock: &Path, key: &str, ticks: usize, slot: &Path) -> serde_json::Value {
    let key = match key {
        "w" => "25",
        "d" => "40",
        _ => panic!("unsupported movement key {key}"),
    };
    xdo(&["windowfocus", "--sync", window]);
    xdo(&["keydown", "--window", window, key]);
    // F5 is a frame barrier: do not consume the clock step until the player
    // processes the preceding keydown. Lavapipe can take >1 s for a frame.
    let before = save(window, slot);
    fs::write(clock, vec![0; ticks]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let after = loop {
        let snapshot = save(window, slot);
        if snapshot["feet"] != before["feet"] {
            break snapshot;
        }
        assert!(Instant::now() < deadline, "no movement with key {key}");
    };
    xdo(&["keyup", "--window", window, key]);
    after
}

#[test]
#[ignore = "requires an isolated X11 display, Vulkan and xdotool"]
fn relaunch_exported_walk() {
    let scratch = Scratch(std::env::temp_dir().join(format!("arcana-walk-{}", std::process::id())));
    fs::create_dir(&scratch.0).unwrap();
    let project = scratch.0.join("source");
    let mut scene = native_project(&project, true);
    // Each gate is outside the previous position's one-unit passage radius.
    // Loading the save must restore the route cursor as well as the feet.
    for (id, position) in [("north-gate", [0., 0., -1.25]), ("east-gate", [1.25, 0., -0.5])] {
        scene.entities.push(serde_json::from_value(json!({
            "id":id, "components":[{"kind":"Transform","data":{"translation":position}}]
        })).unwrap());
    }
    let entry = load_project(&project).unwrap().manifest.entry_scene;
    fs::write(project.join(entry), scene.to_json().unwrap()).unwrap();
    fs::write(project.join(arcana_project::RACE_FILE), json!({
        "checkpoints":["north-gate","east-gate"], "time_limit_ms":10000
    }).to_string()).unwrap();
    let loaded = load_project(&project).unwrap();
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    assert_eq!(loaded.race.unwrap().checkpoints.len(), 2);
    let slot = scratch.0.join("walk.json");
    let (source, window, clock) = launch(&project, Some(&slot));
    let initial = save(&window, &slot);
    eprintln!("source: spawned at {}", initial["feet"]);
    assert_eq!(initial["race"]["status"], "ready");
    assert_eq!(initial["race"]["next"], 0);
    let checkpoint = walk(&window, &clock, "w", 1, &slot);
    eprintln!("source: saved at {}", checkpoint["feet"]);
    assert_ne!(initial["feet"], checkpoint["feet"]);
    assert_eq!(checkpoint["race"]["status"], "running");
    assert_eq!(checkpoint["race"]["next"], 1);
    let bytes = fs::read(&slot).unwrap();
    let continued = walk(&window, &clock, "d", 2, &slot);
    assert_ne!(continued["feet"], checkpoint["feet"]);
    assert_eq!(continued["race"]["status"], "finished");
    assert_eq!(continued["race"]["next"], 2);
    assert_ne!(continued["race"]["elapsed"], checkpoint["race"]["elapsed"]);
    drop(source);
    for (name, export) in [
        ("independent", export_independent as fn(&Path, &Path) -> _),
        ("cosmos", export_cosmos),
    ] {
        let path = scratch.0.join(name);
        export(&project, &path).unwrap();
        let (_player, window, clock) = launch(&path, Some(&slot));
        assert_eq!(save(&window, &slot), initial, "{name} spawn");
        fs::write(&slot, &bytes).unwrap();
        // This isolated file has just one reader until we request F5. Reset
        // atime so even relatime mounts report the actual F9 read. Do not
        // overwrite the checkpoint until the player has consumed it.
        let checkpoint_file = fs::File::open(&slot).unwrap();
        let times = fs::FileTimes::new().set_accessed(std::time::UNIX_EPOCH);
        checkpoint_file.set_times(times).unwrap();
        press(&window, "F9");
        let deadline = Instant::now() + Duration::from_secs(60);
        while checkpoint_file.metadata().unwrap().atime() == 0 {
            assert!(Instant::now() < deadline, "{name} F9 did not read {slot:?}");
            sleep(Duration::from_millis(50));
        }
        assert_eq!(checkpoint_file.metadata().unwrap().ino(), fs::metadata(&slot).unwrap().ino());
        assert_eq!(save(&window, &slot), checkpoint, "{name} F9");
        let resumed = walk(&window, &clock, "d", 1, &slot);
        assert_eq!(resumed, continued, "{name} continued movement");
        eprintln!("{name}: restored {}, continued to {}, race {} after {} gates",
            checkpoint["feet"], resumed["feet"], resumed["race"]["status"], resumed["race"]["next"]);
    }
}

#[test]
#[ignore = "requires an isolated X11 display, Vulkan, xdotool and ImageMagick import"]
fn windowed_native_export_parity() {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("arcana-visual-{}", std::process::id())));
    fs::create_dir(&scratch.0).unwrap();
    let project = scratch.0.join("project");
    native_project(&project, false);
    let reference = capture(&project);
    for (name, export) in [
        ("independent", export_independent as fn(&Path, &Path) -> _),
        ("cosmos", export_cosmos),
    ] {
        let dir = scratch.0.join(name);
        export(&project, &dir).unwrap();
        let actual = capture(&dir);
        for (i, (a, b)) in reference.iter().zip(&actual).enumerate() {
            assert_eq!(a.len(), b.len());
            // Region/motion detection tolerates slight color drift. Matching
            // exports on the same display must instead agree byte for byte.
            let difference = a
                .chunks_exact(3)
                .zip(b.chunks_exact(3))
                .filter(|(source, exported)| source != exported)
                .count();
            eprintln!("{name} frame {i}: {difference} mismatched pixels");
            assert!(
                difference == 0,
                "{name} frame {i}: {difference} mismatched pixels"
            );
        }
    }
}
