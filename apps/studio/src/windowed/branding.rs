use bevy::ecs::system::NonSendMarker;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

pub(super) const APP_ID: &str = "arcana-studio";
const PNG: &[u8] = include_bytes!("../../../../assets/icon.png");

fn icon(size: u32) -> image::RgbaImage {
    image::load_from_memory_with_format(PNG, image::ImageFormat::Png)
        .expect("embedded Arcana icon must be a valid PNG")
        .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
        .into_rgba8()
}

pub(super) fn title_icon() -> Image {
    // Keep a 2× texture for the 20px titlebar mark.
    let size = 40;
    Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        icon(size).into_raw(),
        TextureFormat::Rgba8UnormSrgb,
        default(),
    )
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(super) fn set_app_icon(
    _main_thread: NonSendMarker,
    primary: Single<Entity, With<bevy::window::PrimaryWindow>>,
) {
    // X11 and Windows read the native window icon; Wayland shells resolve the app ID
    // against the desktop entry and icon theme.
    let window_icon = winit::window::Icon::from_rgba(icon(128).into_raw(), 128, 128)
        .expect("Arcana icon dimensions must match its RGBA data");
    bevy::winit::WINIT_WINDOWS.with_borrow(|windows| {
        if let Some(window) = windows.get_window(*primary) {
            window.set_window_icon(Some(window_icon));
        }
    });

    #[cfg(target_os = "linux")]
    if let Some(data_dir) = dirs::data_dir() {
        let result = std::env::current_exe()
            .map_err(anyhow::Error::from)
            .and_then(|exe| install_desktop_icon(&data_dir, &exe));
        if let Err(error) = result {
            warn!("Could not register Arcana Studio's desktop icon: {error}");
        }
    }
}

#[cfg(target_os = "linux")]
fn install_desktop_icon(data_dir: &std::path::Path, exe: &std::path::Path) -> anyhow::Result<()> {
    use std::io::{ErrorKind, Write};

    const MARKER: &str = "X-Arcana-Studio-Managed=true";
    let entry = data_dir.join(format!("applications/{APP_ID}.desktop"));
    // Leave user- or package-managed launchers alone.
    match std::fs::read_to_string(&entry) {
        Ok(text) if !text.lines().any(|line| line == MARKER) => return Ok(()),
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let icon_path = data_dir.join(format!("icons/hicolor/256x256/apps/{APP_ID}.png"));
    if !icon_path.is_file() {
        let dir = icon_path.parent().unwrap();
        std::fs::create_dir_all(dir)?;
        let mut staged = tempfile::NamedTempFile::new_in(dir)?;
        icon(256).write_to(&mut staged, image::ImageFormat::Png)?;
        staged.persist(&icon_path)?;
    }

    let exec = exe
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("executable path is not UTF-8"))?
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%")
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    let contents = format!(
        "[Desktop Entry]\nType=Application\nName=Arcana Studio\nExec=\"{exec}\"\n\
         Icon={APP_ID}\nTerminal=false\nCategories=Graphics;3DGraphics;\n\
         StartupWMClass={APP_ID}\n{MARKER}\n"
    );
    if std::fs::read_to_string(&entry).is_ok_and(|old| old == contents) {
        return Ok(());
    }
    let dir = entry.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    staged.write_all(contents.as_bytes())?;
    staged.persist(&entry)?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn set_app_icon(_main_thread: NonSendMarker) {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let main_thread = MainThreadMarker::new().expect("icon setup runs on the main thread");
    let app = NSApplication::sharedApplication(main_thread);
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(PNG)) {
        // SAFETY: AppKit receives a non-null NSImage on the main thread.
        unsafe { app.setApplicationIconImage(Some(&image)) };
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(super) fn set_app_icon(_main_thread: NonSendMarker) {}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn installs_desktop_icon_and_preserves_custom_launchers() {
        let dir = tempfile::tempdir().unwrap();
        let exe = Path::new("/opt/Arcana Studio/arcana-studio");
        install_desktop_icon(dir.path(), exe).unwrap();
        let entry = dir.path().join("applications/arcana-studio.desktop");
        let text = std::fs::read_to_string(&entry).unwrap();
        assert!(text.contains("Exec=\"/opt/Arcana Studio/arcana-studio\"\n"));
        assert!(text.contains("Icon=arcana-studio\n"));
        assert!(text.contains("StartupWMClass=arcana-studio\n"));
        let png = dir
            .path()
            .join("icons/hicolor/256x256/apps/arcana-studio.png");
        assert_eq!(image::open(png).unwrap().into_rgba8(), icon(256));

        install_desktop_icon(dir.path(), Path::new("/opt/arcana-studio")).unwrap();
        assert!(std::fs::read_to_string(&entry)
            .unwrap()
            .contains("Exec=\"/opt/arcana-studio\"\n"));
        std::fs::write(&entry, "custom launcher").unwrap();
        install_desktop_icon(dir.path(), exe).unwrap();
        assert_eq!(std::fs::read_to_string(entry).unwrap(), "custom launcher");
    }
}
