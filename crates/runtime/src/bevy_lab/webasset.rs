use std::{
    io::Cursor,
    thread::{self, JoinHandle},
    time::Duration,
};

use ::image::{ImageFormat, ImageReader, Limits};
use bevy::{
    prelude::*,
    ui_widgets::{Activate, Button},
};

use crate::bevy_controls::ControlsBlocked;

// NASA's public-domain portrait of Eileen Collins, pinned to the source listed
// in scikit-image's data registry (skimage.data.astronaut).
const PHOTO: &str = "https://gitlab.com/scikit-image/data/-/raw/5c090b56df3988d988ff97928e2ef2d2cbe38e1b/astronaut.png";
const MAX_BYTES: u64 = 1024 * 1024;
type PhotoResult = Result<Image, &'static str>;

#[derive(Component)]
struct Photo {
    preview: Entity,
    task: Option<JoinHandle<PhotoResult>>,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, finish.run_if(any_with_component::<Photo>));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "web_asset" {
        return false;
    }
    let panel = commands
        .spawn((
            ChildOf(root),
            Node {
                width: percent(100),
                height: percent(100),
                padding: UiRect::top(percent(8)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: px(12),
                ..default()
            },
        ))
        .id();
    let preview = commands
        .spawn((
            ChildOf(panel),
            ImageNode::default(),
            Node {
                height: percent(60),
                max_width: percent(90),
                aspect_ratio: Some(1.),
                ..default()
            },
        ))
        .id();
    let status = commands
        .spawn((
            ChildOf(panel),
            Photo {
                preview,
                task: None,
            },
            Text::new("NASA · Eileen Collins · Public domain · No request sent"),
            TextFont::from_font_size(17.),
        ))
        .id();
    commands
        .spawn((
            ChildOf(panel),
            Button,
            Node {
                padding: UiRect::axes(px(20), px(12)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(Color::srgb(0.02, 0.34, 0.35)),
            children![(
                Text::new("Load NASA photo from gitlab.com"),
                TextFont::from_font_size(18.),
                Pickable::IGNORE
            )],
        ))
        .observe(
            move |_: On<Activate>,
                  blocked: Option<Res<ControlsBlocked>>,
                  mut photos: Query<(&mut Photo, &mut Text)>| {
                if blocked.is_some_and(|b| b.0) {
                    return;
                }
                let Ok((mut photo, mut text)) = photos.get_mut(status) else {
                    return;
                };
                if photo.task.is_some() {
                    return;
                }
                match thread::Builder::new().spawn(fetch) {
                    Ok(task) => {
                        photo.task = Some(task);
                        text.0 = "Loading from gitlab.com…".into();
                    }
                    Err(_) => text.0 = "Could not start the download worker.".into(),
                }
            },
        );
    true
}

fn fetch() -> PhotoResult {
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .new_agent();
    let response = agent
        .get(PHOTO)
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|_| "HTTPS request failed or timed out.")?;
    decode(response)
}

fn decode(mut response: ureq::http::Response<ureq::Body>) -> PhotoResult {
    if response.status() != ureq::http::StatusCode::OK {
        return Err("Expected HTTP 200. Redirects are not allowed.");
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_vec()
        .map_err(|_| "Download failed or exceeded 1 MiB.")?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| "Invalid or oversized PNG.")?;
    Ok(Image::from_dynamic(image, true, default()))
}

fn finish(
    mut photos: Query<(&mut Photo, &mut Text)>,
    mut previews: Query<&mut ImageNode>,
    mut images: ResMut<Assets<Image>>,
) {
    for (mut photo, mut text) in &mut photos {
        if !photo.task.as_ref().is_some_and(JoinHandle::is_finished) {
            continue;
        }
        let task = photo.task.take().unwrap();
        match task.join().unwrap_or(Err("Download worker stopped.")) {
            Ok(image) => {
                if let Ok(mut preview) = previews.get_mut(photo.preview) {
                    preview.image = images.add(image);
                    text.0 = "NASA · Eileen Collins · Public domain · via scikit-image".into();
                }
            }
            Err(message) => text.0 = message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::image::DynamicImage;
    use ureq::{http::Response, Body};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(width, height)
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    fn response(bytes: Vec<u8>) -> Response<Body> {
        Response::new(Body::builder().data(bytes))
    }

    #[test]
    fn idle_until_activated_and_scoped_to_root() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>();
        plugin(&mut app);
        let root = app.world_mut().spawn(Node::default()).id();
        assert!(spawn("web_asset", root, &mut app.world_mut().commands()));
        app.world_mut().flush();
        app.update();
        let world = app.world_mut();
        let mut photos = world.query::<&Photo>();
        assert!(photos.single(world).unwrap().task.is_none());
        world.despawn(root);
        assert_eq!(photos.iter(world).count(), 0);
    }

    #[test]
    fn bounded_png_only() {
        let image = decode(response(png(512, 512))).unwrap();
        assert_eq!(image.size(), UVec2::splat(512));
        assert!(decode(response(png(513, 1))).is_err());
        assert!(decode(response(png(1, 513))).is_err());
        assert!(decode(response(b"not a PNG".to_vec())).is_err());
        let mut oversized = png(1, 1);
        oversized.resize(MAX_BYTES as usize + 1, 0);
        assert!(decode(response(oversized)).is_err());
    }

    #[test]
    fn rejects_redirect_even_with_valid_png() {
        let mut redirect = response(png(1, 1));
        *redirect.status_mut() = ureq::http::StatusCode::FOUND;
        assert!(decode(redirect).is_err());
    }
}
