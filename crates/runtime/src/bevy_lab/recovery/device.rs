//! Destroying the host RenderDevice would take down every editor viewport.
//! Use a disposable second Bevy renderer with its own device and callbacks.
use super::{ControlsBlocked, Recovery};
use crate::bevy_lab::raytrace;
use bevy::{
    camera::RenderTarget,
    prelude::*,
    render::{
        error_handler::{ErrorType, RenderErrorHandler, RenderErrorPolicy},
        render_resource::{PollType, TextureFormat},
        renderer::RenderDevice,
        view::screenshot::{Screenshot, ScreenshotCaptured},
        RenderApp, RenderStartup,
    },
};
use std::time::{Duration, Instant};

#[derive(Resource, Default)]
struct Progress {
    lost: bool,
    failed: bool,
    frame: Option<Image>,
}

struct Trial {
    owner: Entity,
    app: App,
    restarted: std::sync::mpsc::Receiver<RenderDevice>,
    target: Handle<Image>,
    restarted_device: bool,
    deadline: Instant,
}

impl Trial {
    fn start(owner: Entity) -> Self {
        let mut app = raytrace::offscreen(default());
        app.init_resource::<Progress>()
            .insert_resource(RenderErrorHandler(|error, main, _| {
                let mut state = main.resource_mut::<Progress>();
                if error.ty != ErrorType::DeviceLost || state.lost {
                    state.failed = true;
                    return RenderErrorPolicy::StopRendering;
                }
                state.lost = true;
                RenderErrorPolicy::Recover(default())
            }));
        let target = app.world_mut().resource_mut::<Assets<Image>>().add(
            Image::new_target_texture(160, 90, TextureFormat::Rgba8UnormSrgb, None),
        );
        app.world_mut().spawn((Camera2d, RenderTarget::Image(target.clone().into())));
        app.world_mut().spawn(Sprite::from_color(Color::srgb(0., 1., 0.), Vec2::splat(48.)));
        let (tx, rx) = std::sync::mpsc::channel();
        app.sub_app_mut(RenderApp).add_systems(RenderStartup, move |device: Res<RenderDevice>| {
            let _ = tx.send(device.clone());
        });
        raytrace::finish(&mut app);
        app.update();
        let device = rx.try_recv().expect("scratch renderer did not start");
        device.wgpu_device().destroy();
        let _ = device.poll(PollType::wait_indefinitely());
        Self {
            owner, app, restarted: rx, target, restarted_device: false,
            deadline: Instant::now() + Duration::from_secs(30),
        }
    }

    fn tick(&mut self) -> Option<bool> {
        self.app.update();
        let state = self.app.world().resource::<Progress>();
        if state.failed || Instant::now() > self.deadline {
            warn!("recovery failed; device lost: {}, restarted: {}", state.lost, self.restarted_device);
            return Some(false);
        }
        if self.restarted_device {
            let image = state.frame.as_ref()?;
            let Ok(center) = image.get_color_at(80, 45) else {
                return Some(false);
            };
            let center = center.to_srgba();
            if center.green > 0.9 && center.red < 0.1 && center.blue < 0.1 {
                return Some(state.lost);
            }
            // RenderStartup precedes asynchronous sprite pipeline compilation. A
            // clear-only first frame is not proof of failure or of recovery.
            self.app.world_mut().resource_mut::<Progress>().frame = None;
        } else {
            self.restarted.try_recv().ok()?;
            self.restarted_device = true;
        }
        // Only one readback in flight; the same deadline bounds all attempts.
        self.app.world_mut().spawn(Screenshot::image(self.target.clone()))
            .observe(|shot: On<ScreenshotCaptured>, mut state: ResMut<Progress>| {
                state.frame = Some(shot.image.clone());
            });
        None
    }
}

pub(super) fn plugin(app: &mut App) {
    app.insert_non_send(None::<Trial>)
        .add_systems(Update, drive.after(super::update));
}

fn drive(
    mut trial: NonSendMut<Option<Trial>>,
    scopes: Query<(Entity, &Recovery)>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut commands: Commands,
) {
    let trial = &mut *trial;
    let Ok((root, scope)) = scopes.single() else {
        *trial = None;
        return;
    };
    if trial.as_ref().is_some_and(|t| t.owner != root) {
        *trial = None;
    }
    if trial.is_none() && !blocked.is_some_and(|b| b.0)
        && keys.is_some_and(|k| k.just_pressed(KeyCode::KeyD))
    {
        *trial = Some(Trial::start(root));
        commands.entity(scope.status).insert(Text::new("Recovering the isolated GPU device…"));
    }
    if let Some(success) = trial.as_mut().and_then(Trial::tick) {
        *trial = None;
        commands.entity(scope.status).insert(Text::new(if success {
            "Device recovered • original scene rendered again"
        } else {
            "Isolated device recovery failed"
        }));
    }
}

#[test]
#[ignore = "Deliberately destroys a private wgpu device; requires Vulkan"]
fn actual_device_loss_recovers_pixels() {
    let mut trial = Trial::start(Entity::PLACEHOLDER);
    loop {
        if let Some(ok) = trial.tick() {
            let state = trial.app.world().resource::<Progress>();
            assert!(ok, "device lost: {}, failed: {}, restarted: {}, image: {:?}",
                state.lost, state.failed, trial.restarted_device,
                state.frame.as_ref().map(|i| i.get_color_at(80,45)));
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
