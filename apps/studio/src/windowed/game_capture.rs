//! Render the live scene from a private camera, without Studio UI or the desktop.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use arcana_studio::input::camera::SceneCameraEntity;
use arcana_studio::session::StudioSession;
use bevy::camera::{visibility::RenderLayers, ClearColorConfig, RenderTarget};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::Skybox;
use bevy::prelude::*;
use bevy::render::{
    gpu_readback::{Readback, ReadbackComplete},
    render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
    renderer::RenderDevice,
};
use serde::Deserialize;

pub(super) const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    pub(super) entity: Option<arcana_project::EntityId>,
    position: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
    direction: Option<[f32; 3]>,
    framing: Option<Framing>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Framing {
    Current,
    Sky,
    SkyHorizon,
}

impl View {
    pub(super) fn frame_effect(mut self, scene: &arcana_project::Scene) -> Result<Self, String> {
        let Some(entity) = self.entity.take() else {
            return Ok(self);
        };
        if self.target.is_some() || self.direction.is_some() {
            return Err("Use an entity or an explicit target/direction, not both.".into());
        }
        let materials = arcana_runtime::materials::ActiveSceneMaterials::from_scene(scene);
        if let Some((center, radius)) = materials
            .ids()
            .find(|id| id.entity == entity)
            .and_then(|id| materials.preview_bounds(id))
        {
            self.target = Some(center.to_array());
            self.position.get_or_insert_with(|| {
                (center + Vec3::new(0.8, 0.55, 1.0) * radius.max(1.0) * 2.4).to_array()
            });
            return Ok(self);
        }
        if let Some((id, shafts)) = arcana_project::SunShafts::from_scene(scene) {
            if id == entity {
                self.direction = Some(shafts.direction);
                return Ok(self);
            }
        }
        if arcana_project::Fog::from_scene(scene).is_some_and(|(id, _)| id == entity) {
            self.framing = Some(Framing::Current);
            return Ok(self);
        }
        Err(format!("No live effect found for entity {}.", entity.0))
    }

    pub(super) fn with_default_framing(mut self, framing: Option<Framing>) -> Self {
        self.framing = self.framing.or(framing);
        self
    }

    pub(super) fn framing_label(&self) -> &'static str {
        if self.direction.is_some() || self.target.is_some() {
            "custom angle"
        } else if matches!(self.framing, Some(Framing::Sky)) {
            "sky framing"
        } else if matches!(self.framing, Some(Framing::SkyHorizon)) {
            "sky horizon framing"
        } else {
            "current angle"
        }
    }

    pub(super) fn transform(&self, mut camera: Transform) -> Result<Transform, String> {
        if let Some(position) = self.position {
            camera.translation = Vec3::from_array(position);
            if !camera.translation.is_finite() {
                return Err("Screenshot position must be finite.".into());
            }
        }
        let direction = match (self.target, self.direction) {
            (Some(_), Some(_)) => {
                return Err("Use either screenshot target or direction, not both.".into())
            }
            (Some(target), None) => Vec3::from_array(target) - camera.translation,
            (None, Some(direction)) => Vec3::from_array(direction),
            // Oblique to show profiles as well as undersides. The fixed world
            // direction makes successive cloud captures comparable.
            (None, None) if matches!(self.framing, Some(Framing::Sky)) => Vec3::new(0.0, 1.0, 0.8),
            (None, None) if matches!(self.framing, Some(Framing::SkyHorizon)) => {
                Vec3::new(1.0, 0.08, 0.0)
            }
            (None, None) => return Ok(camera),
        };
        let direction = direction.try_normalize().ok_or(
            "Screenshot direction must be finite and nonzero (target must differ from position).",
        )?;
        let up = if direction.y.abs() > 0.999 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        camera.look_to(direction, up);
        Ok(camera)
    }
}

pub(super) struct Frame {
    pub(super) image: Image,
    pub(super) position: [f32; 3],
    pub(super) direction: [f32; 3],
}

#[derive(Message, Clone)]
pub(super) struct Request {
    pub(super) revision: u64,
    pub(super) deadline: Instant,
    pub(super) view: View,
    pub(super) reply: Sender<Result<Frame, String>>,
}

pub(super) struct Capture {
    request: Request,
    camera: Entity,
}

pub(super) fn update(
    mut commands: Commands,
    mut requests: MessageReader<Request>,
    mut pending: Local<Option<Capture>>,
    session: Res<StudioSession>,
    mut images: ResMut<Assets<Image>>,
    clear_color: Res<ClearColor>,
    cameras: Query<
        (
            &Camera,
            &Camera3d,
            &Projection,
            &Transform,
            &Msaa,
            Option<&Tonemapping>,
            Option<&RenderLayers>,
            Option<&Skybox>,
        ),
        With<SceneCameraEntity>,
    >,
) {
    if let Some(capture) = pending.as_ref() {
        if commands.get_entity(capture.camera).is_err() {
            *pending = None;
        } else if let Some(error) = if session.revision() != capture.request.revision {
            Some("The scene changed before the capture finished.")
        } else if Instant::now() >= capture.request.deadline {
            Some("The game viewport did not render scene content in time.")
        } else {
            None
        } {
            let _ = capture.request.reply.send(Err(error.into()));
            commands.entity(capture.camera).try_despawn();
            *pending = None;
        }
    }

    for request in requests.read() {
        if Instant::now() >= request.deadline {
            continue;
        }
        if pending.is_some() {
            let _ = request
                .reply
                .send(Err("A game capture is already running.".into()));
            continue;
        }
        if session.scene().is_none() || session.revision() != request.revision {
            let _ = request
                .reply
                .send(Err("The requested scene is no longer open.".into()));
            continue;
        }
        let size_and_camera = cameras.single().ok().and_then(|parts| {
            parts
                .0
                .physical_viewport_size()
                .filter(|size| parts.0.is_active && size.x > 0 && size.y > 0)
                .map(|size| (size, parts))
        });
        let Some((
            size,
            (view, camera_3d, projection, transform, msaa, tonemapping, layers, skybox),
        )) = size_and_camera
        else {
            let _ = request
                .reply
                .send(Err("The game viewport is not available.".into()));
            continue;
        };
        let transform = match request.view.transform(*transform) {
            Ok(transform) => transform,
            Err(error) => {
                let _ = request.reply.send(Err(error));
                continue;
            }
        };
        let extent = capture_extent(size);
        let mut image = Image::new_fill(
            extent,
            TextureDimension::D2,
            &[0; 4],
            TextureFormat::Rgba8UnormSrgb,
            default(),
        );
        image.texture_descriptor.usage |=
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC;
        let target = images.add(image);
        let clear = match view.clear_color {
            ClearColorConfig::Default => clear_color.0,
            ClearColorConfig::Custom(color) => color,
            ClearColorConfig::None => Color::NONE,
        };
        let capture_request = request.clone();
        let mut camera = commands.spawn((
            camera_3d.clone(),
            Camera {
                viewport: None,
                // Keep the viewport's background RGB, but mark untouched pixels. A cold
                // pipeline can return either the unwritten target or just the camera clear.
                clear_color: ClearColorConfig::Custom(clear.with_alpha(0.0)),
                ..view.clone()
            },
            RenderTarget::Image(target.clone().into()),
            projection.clone(),
            transform,
            *msaa,
            Readback::texture(target),
        ));
        camera.observe(
            move |frame: On<ReadbackComplete>,
                  mut commands: Commands,
                  session: Res<StudioSession>| {
                // The readback runs after rendering and repeats while the camera exists.
                // Wait for scene coverage, not an arbitrary number of render frames.
                if session.revision() != capture_request.revision
                    || Instant::now() >= capture_request.deadline
                {
                    return;
                }
                let Some(image) = rendered_image(extent, &frame.data) else {
                    return;
                };
                let _ = capture_request.reply.send(Ok(Frame {
                    image,
                    position: transform.translation.to_array(),
                    direction: transform.forward().to_array(),
                }));
                commands.entity(frame.entity).try_despawn();
            },
        );
        if let Some(tonemapping) = tonemapping {
            camera.insert(*tonemapping);
        }
        if let Some(layers) = layers {
            camera.insert(layers.clone());
        }
        if let Some(skybox) = skybox {
            camera.insert(skybox.clone());
        }
        *pending = Some(Capture {
            request: request.clone(),
            camera: camera.id(),
        });
    }
}

fn rendered_image(extent: Extent3d, data: &[u8]) -> Option<Image> {
    let row_bytes = extent.width as usize * 4;
    let stride = RenderDevice::align_copy_bytes_per_row(row_bytes);
    if data.len() != stride * extent.height as usize {
        return None;
    }
    let rows = data.chunks_exact(stride).map(|row| &row[..row_bytes]);
    if !rows
        .clone()
        .any(|row| row.iter().skip(3).step_by(4).any(|&a| a != 0))
    {
        return None;
    }
    // The alpha sentinel is only for readiness. The PNG and chat thumbnail
    // should display the viewport background as well as the rendered objects.
    let mut pixels: Vec<_> = rows.flatten().copied().collect();
    for alpha in pixels.iter_mut().skip(3).step_by(4) {
        *alpha = 255;
    }
    Some(Image::new(
        extent,
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    ))
}

fn capture_extent(size: UVec2) -> Extent3d {
    let longest = size.max_element().max(1280);
    Extent3d {
        width: (u64::from(size.x) * 1280 / u64::from(longest)).max(1) as u32,
        height: (u64::from(size.y) * 1280 / u64::from(longest)).max(1) as u32,
        depth_or_array_layers: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_can_keep_the_view_look_straight_up_or_aim_from_elsewhere() {
        let live = Transform::from_xyz(1.0, 2.0, 3.0);
        assert_eq!(View::default().transform(live).unwrap(), live);
        let up = View {
            direction: Some([0.0, 2.0, 0.0]),
            ..default()
        }
        .transform(live)
        .unwrap();
        assert_eq!(up.translation, live.translation);
        assert!(up.forward().abs_diff_eq(Vec3::Y, 1e-5));
        let aimed = View {
            position: Some([6.0, 3.0, 4.0]),
            target: Some([7.0, 3.0, 4.0]),
            ..default()
        }
        .transform(live)
        .unwrap();
        assert_eq!(aimed.translation, Vec3::new(6.0, 3.0, 4.0));
        assert!(aimed.forward().abs_diff_eq(Vec3::X, 1e-5));
    }

    #[test]
    fn capture_rejects_ambiguous_or_invalid_angles() {
        for args in [
            r#"{"target":[0,0,0],"direction":[1,0,0]}"#,
            r#"{"direction":[0,0,0]}"#,
            r#"{"position":[1,2,3],"target":[1,2,3]}"#,
        ] {
            let view: View = serde_json::from_str(args).unwrap();
            assert!(view.transform(Transform::default()).is_err(), "{args}");
        }
    }

    #[test]
    fn sky_framing_looks_up_without_moving_the_camera_and_allows_overrides() {
        let live = Transform::from_xyz(1.0, 2.0, 3.0).looking_to(Vec3::NEG_Y, Vec3::Z);
        let capture = |args| {
            serde_json::from_str::<View>(args)
                .unwrap()
                .with_default_framing(Some(Framing::Sky))
                .transform(live)
                .unwrap()
        };
        let sky = capture("{}");
        assert_eq!(sky.translation, live.translation);
        assert!(sky.forward().y > 0.75);
        assert_eq!(capture(r#"{"framing":"sky"}"#), sky);
        assert_eq!(capture(r#"{"framing":"current"}"#), live);
        let horizon = capture(r#"{"framing":"sky_horizon"}"#);
        assert!((0.0..0.15).contains(&horizon.forward().y));
        assert!(capture(r#"{"direction":[1,0,0]}"#)
            .forward()
            .abs_diff_eq(Vec3::X, 1e-5));
    }

    #[test]
    fn capture_size_preserves_the_live_viewport_aspect_and_caps_pixels() {
        for (input, expected) in [
            ((3840, 2160), (1280, 720)),
            ((1080, 1920), (720, 1280)),
            ((600, 300), (600, 300)),
            ((1, 4096), (1, 1280)),
        ] {
            let output = capture_extent(UVec2::new(input.0, input.1));
            assert_eq!((output.width, output.height), expected);
        }
    }

    #[test]
    fn capture_waits_for_scene_pixels_instead_of_accepting_blank_readbacks() {
        let extent = capture_extent(UVec2::new(65, 2));
        let stride = RenderDevice::align_copy_bytes_per_row(65 * 4);
        let mut data = vec![0; stride * 2];
        assert!(rendered_image(extent, &data).is_none()); // Target never written

        // The viewport clear can be non-black, and row padding is not pixel data.
        for row in data.chunks_exact_mut(stride) {
            for pixel in row[..65 * 4].chunks_exact_mut(4) {
                pixel.copy_from_slice(&[41, 35, 55, 0]);
            }
            row[65 * 4..].fill(255);
        }
        assert!(rendered_image(extent, &data).is_none()); // Camera clear with no scene
        assert!(rendered_image(extent, &data[..data.len() - 1]).is_none());

        // An opaque black scene pixel is still rendered content. Check the subsequent
        // readback is accepted and padded rows don't get into the PNG/thumbnail source.
        data[stride + 64 * 4..stride + 65 * 4].copy_from_slice(&[0, 0, 0, 255]);
        let image = rendered_image(extent, &data).unwrap();
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        let pixels = image.data.as_deref().unwrap();
        assert_eq!(pixels.len(), 65 * 2 * 4);
        assert_eq!(&pixels[65 * 4..66 * 4], &[41, 35, 55, 255]);
        assert_eq!(&pixels[129 * 4..130 * 4], &[0, 0, 0, 255]);
    }
}
