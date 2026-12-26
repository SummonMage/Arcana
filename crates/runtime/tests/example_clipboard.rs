//! Bevy's `sky` feature set uses its in-process text clipboard. This exercises
//! the editor, not X11 interoperability. Isolate even if another feature later
//! enables the system backend: only the child ever constructs a Bevy app.

#![cfg(target_os = "linux")]

use bevy::{
    camera::{CameraPlugin, RenderTargetInfo},
    image::TextureAtlasPlugin,
    input::InputPlugin,
    input_focus::{InputDispatchPlugin, InputFocusPlugin},
    mesh::MeshPlugin,
    picking::DefaultPickingPlugins,
    prelude::*,
    text::{EditableText, TextEdit, TextPlugin},
    ui::UiPlugin,
    ui_widgets::{TextInput, TextInputPlugin},
    window::WindowPlugin,
};
use std::{
    env,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};

struct PrivateDisplay(Child);

impl Drop for PrivateDisplay {
    fn drop(&mut self) {
        // Give Xvfb a chance to unlink its Unix socket before reaping it.
        if !matches!(self.0.try_wait(), Ok(None)) {
            return;
        }
        if !Command::new("kill")
            .args(["-TERM", &self.0.id().to_string()])
            .status()
            .is_ok_and(|status| status.success())
        {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires Xvfb for clipboard isolation"]
fn clipboard() {
    const SERVER: &str = "ARCANA_CLIPBOARD_XVFB_PID";
    if let Ok(pid) = env::var(SERVER) {
        let pid: u32 = pid.parse().unwrap();
        let display = env::var("DISPLAY").unwrap();
        let number: u16 = display.strip_prefix(':').unwrap().parse().unwrap();
        assert_eq!(display, format!(":{number}"));
        // Xvfb -displayfd does not necessarily create an X lock file.
        let args = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap();
        assert!(args.starts_with(b"Xvfb\0-displayfd\x001\0"));
        let socket = format!("/tmp/.X11-unix/X{number}");
        let sockets = std::fs::read_to_string("/proc/net/unix").unwrap();
        let inode = sockets
            .lines()
            .find(|line| line.split_whitespace().nth(7) == Some(socket.as_str()))
            .unwrap()
            .split_whitespace()
            .nth(6)
            .unwrap();
        let target = std::path::PathBuf::from(format!("socket:[{inode}]"));
        assert!(std::fs::read_dir(format!("/proc/{pid}/fd"))
            .unwrap()
            .any(|fd| std::fs::read_link(fd.unwrap().path()).is_ok_and(|link| link == target)));
        for key in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "XDG_RUNTIME_DIR"] {
            assert!(env::var_os(key).is_none());
        }
        return edit_fields();
    }

    // Inherit neither the caller's DISPLAY nor any Wayland socket settings.
    let mut server = PrivateDisplay(
        Command::new("Xvfb")
            .env_clear()
            .args(["-displayfd", "1", "-nolisten", "tcp", "-noreset"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start private Xvfb"),
    );
    let mut line = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let number: u16 = line
        .trim()
        .parse()
        .expect("Xvfb did not allocate a display");
    assert!(server.0.try_wait().unwrap().is_none());
    let status = Command::new(env::current_exe().unwrap())
        .env_clear()
        .env(SERVER, server.0.id().to_string())
        .env("DISPLAY", format!(":{number}"))
        .args(["--exact", "clipboard", "--ignored", "--test-threads=1"])
        .status()
        .unwrap();
    assert!(status.success(), "isolated clipboard child: {status}");
}

fn edit(app: &mut App, field: Entity, edits: impl IntoIterator<Item = TextEdit>) {
    for edit in edits {
        app.world_mut()
            .get_mut::<EditableText>(field)
            .unwrap()
            .queue_edit(edit);
    }
    app.update();
}

fn edit_fields() {
    use TextEdit::*;
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        WindowPlugin::default(),
        InputPlugin,
        AssetPlugin::default(),
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        CameraPlugin,
        DefaultPickingPlugins,
        InputFocusPlugin,
        InputDispatchPlugin,
        TextPlugin,
        UiPlugin::default(),
        TextInputPlugin,
    ));
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.,
    });
    app.world_mut().spawn((Camera2d, camera, IsDefaultUiCamera));
    let field = |value| {
        (
            TextInput,
            EditableText::new(value),
            Node {
                width: px(240.),
                height: px(60.),
                ..default()
            },
        )
    };
    let a = app.world_mut().spawn(field(">café λ")).id();
    let b = app.world_mut().spawn(field("old")).id();
    app.update();

    edit(
        &mut app,
        a,
        [TextStart(false), Right(false), TextEnd(true), Copy],
    );
    let source = app.world().get::<EditableText>(a).unwrap();
    assert_eq!(source.editor().selected_text().unwrap(), "café λ");
    assert_eq!(source.value(), ">café λ");
    edit(&mut app, b, [SelectAll, Paste]);
    assert_eq!(
        app.world().get::<EditableText>(b).unwrap().value(),
        "café λ"
    );

    // Cut a different selection so stale clipboard contents cannot pass.
    edit(&mut app, b, [TextEnd(false), Left(true), Cut]);
    assert_eq!(app.world().get::<EditableText>(b).unwrap().value(), "café ");
    edit(&mut app, a, [Paste]);
    assert_eq!(app.world().get::<EditableText>(a).unwrap().value(), ">λ");
}
