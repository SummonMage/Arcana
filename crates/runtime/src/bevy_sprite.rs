//! Scene-authored UI sprites on the existing game camera, shared by Studio and Player.

use arcana_project::{
    bevy_sprite::{parse, Cursor, Shape, Sprite as Spec, KIND},
    Scene,
};
use bevy::{
    camera::{CameraUpdateSystems, RenderTarget},
    prelude::*,
    ui::{FocusPolicy, UiScale, UiSystems, Val2},
    window::{PrimaryWindow, WindowRef},
};
use std::f32::consts::TAU;

/// Despawn this root on scene replacement to also remove its sprites.
#[derive(Component)]
pub struct SpriteRoot;

pub fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        animate.after(CameraUpdateSystems).before(UiSystems::Layout),
    );
}

/// A single clipped layer below the HUD; scenes without sprites need no layer.
pub fn spawn(commands: &mut Commands, camera: Entity, scene: &Scene) -> Option<Entity> {
    let mut sprites = scene
        .entities
        .iter()
        .flat_map(|entity| &entity.components)
        .filter(|component| component.kind == KIND)
        .filter_map(|component| parse(&component.data))
        .peekable();
    sprites.peek()?;
    let mut root = commands.spawn((
        SpriteRoot,
        UiTargetCamera(camera),
        GlobalZIndex(-1),
        Pickable::IGNORE,
        FocusPolicy::Pass,
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            overflow: Overflow::clip(),
            ..default()
        },
    ));
    root.with_children(|parent| {
        for spec in sprites {
            let mut motion = Motion {
                position: spec.position.into(),
                velocity: spec.velocity.into(),
                angle: spec.rotation,
                phase: 0.0,
                spec,
            };
            let mut sprite = parent.spawn((
                Pickable::IGNORE,
                FocusPolicy::Pass,
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(50),
                    top: percent(50),
                    width: px(spec.size[0]),
                    height: px(spec.size[1]),
                    border_radius: if spec.shape == Shape::Circle {
                        BorderRadius::MAX
                    } else {
                        BorderRadius::ZERO
                    },
                    ..default()
                },
                motion.step(0.0, Vec2::INFINITY, None),
            ));
            let color = |[r, g, b, a]: [f32; 4]| Color::srgba(r, g, b, a);
            if let Some(end) = spec.gradient {
                sprite.insert(BackgroundGradient::from(LinearGradient::to_right(vec![
                    color(spec.color).into(),
                    color(end).into(),
                ])));
            } else {
                sprite.insert(BackgroundColor(color(spec.color)));
            }
            if spec.cursor != Cursor::None
                || spec.velocity != [0.0; 2]
                || spec.spin != 0.0
                || spec.pulse.is_some()
            {
                sprite.insert(motion);
            }
        }
    });
    Some(root.id())
}

#[derive(Component)]
struct Motion {
    spec: Spec,
    position: Vec2,
    velocity: Vec2,
    angle: f32,
    phase: f32,
}

impl Motion {
    fn step(&mut self, dt: f32, viewport: Vec2, cursor: Option<Vec2>) -> UiTransform {
        let spec = &self.spec;
        let mut scale = spec.scale;
        if let Some(pulse) = spec.pulse {
            self.phase = (self.phase + pulse.hz * dt).fract();
            scale *= 1.0 + pulse.amplitude * (TAU * self.phase).sin();
        }
        self.position += self.velocity * dt;
        self.angle = (self.angle + spec.spin * dt) % 360.0;
        if let Some(cursor) = cursor {
            let direction = cursor - self.position;
            match spec.cursor {
                Cursor::Follow => self.position = cursor + Vec2::from(spec.position),
                Cursor::Rotate if direction != Vec2::ZERO => {
                    self.angle = spec.rotation + direction.to_angle().to_degrees();
                }
                _ => {}
            }
        }
        let rotation = Rot2::degrees(self.angle);
        let half = Vec2::from(spec.size) * 0.5;
        if spec.bounce {
            let extent = if spec.shape == Shape::Circle {
                half
            } else {
                let (sin, cos) = rotation.sin_cos();
                half * cos.abs() + Vec2::new(half.y, half.x) * sin.abs()
            };
            let limit = viewport * 0.5 - extent * scale;
            reflect(&mut self.position.x, &mut self.velocity.x, limit.x);
            reflect(&mut self.position.y, &mut self.velocity.y, limit.y);
        }
        // Absolute left/top place the upper-left corner at the viewport center.
        let offset = self.position - half;
        UiTransform {
            translation: Val2::px(offset.x, offset.y),
            rotation,
            scale: Vec2::splat(scale),
        }
    }
}

fn reflect(position: &mut f32, velocity: &mut f32, limit: f32) {
    if limit <= 0.0 {
        *position = 0.0;
    } else if position.abs() > limit {
        // Fold all overshoot, even when a frame crosses the viewport more than once.
        let phase = (*position + limit).rem_euclid(4.0 * limit);
        *position = limit - (phase - 2.0 * limit).abs();
        if phase > 2.0 * limit {
            *velocity = -*velocity;
        }
    }
}

fn animate(
    time: Res<Time>,
    scale: Res<UiScale>,
    primary: Query<Entity, With<PrimaryWindow>>,
    windows: Query<&Window>,
    cameras: Query<(&Camera, &RenderTarget)>,
    roots: Query<(&UiTargetCamera, &Children), With<SpriteRoot>>,
    mut sprites: Query<(&mut Motion, &mut UiTransform)>,
) {
    for (target, children) in &roots {
        let Ok((camera, target)) = cameras.get(target.0) else {
            continue;
        };
        let Some(viewport) = camera.logical_viewport_rect().filter(|_| camera.is_active) else {
            continue;
        };
        let cursor = match target {
            RenderTarget::Window(WindowRef::Primary) => primary.single().ok(),
            RenderTarget::Window(WindowRef::Entity(entity)) => Some(*entity),
            _ => None,
        }
        .and_then(|entity| windows.get(entity).ok())
        .and_then(Window::cursor_position)
        .filter(|point| viewport.contains(*point))
        .map(|point| (point - viewport.center()) / scale.0);
        for &child in children {
            if let Ok((mut motion, mut transform)) = sprites.get_mut(child) {
                *transform = motion.step(time.delta_secs(), viewport.size() / scale.0, cursor);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::{Component as SceneComponent, Entity as SceneEntity, EntityId};
    use serde_json::json;

    #[test]
    fn bevy_sprite_layer_targets_existing_camera_and_cleans_up() {
        use bevy::camera::{RenderTargetInfo, Viewport};

        let mut app = App::new();
        app.add_plugins(plugin)
            .init_resource::<Time>()
            .insert_resource(UiScale(2.0));
        let world = app.world_mut();
        let mut window = Window::default();
        window.set_cursor_position(Some(Vec2::new(240.0, 110.0)));
        world.spawn((PrimaryWindow, window));
        let mut camera = Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::new(100, 50),
                physical_size: UVec2::splat(200),
                ..default()
            }),
            ..default()
        };
        camera.computed.target_info = Some(RenderTargetInfo {
            physical_size: UVec2::splat(400),
            ..default()
        });
        let camera = world.spawn((Camera3d::default(), camera)).id();
        let mut scene = Scene::default();
        assert!(spawn(&mut world.commands(), camera, &scene).is_none());
        scene.entities.push(SceneEntity {
            id: EntityId("circle".into()),
            prefab: None,
            components: vec![
                SceneComponent {
                    kind: KIND.into(),
                    data: json!({"shape":"circle","size":[50,50],"gradient":[1,0,0,1]}),
                },
                SceneComponent {
                    kind: KIND.into(),
                    data: json!({"cursor":"follow","size":[20,20]}),
                },
            ],
        });
        let root = spawn(&mut world.commands(), camera, &scene).unwrap();
        world.flush();
        assert_eq!(world.get::<UiTargetCamera>(root).unwrap().0, camera);
        assert_eq!(world.get::<Node>(root).unwrap().overflow, Overflow::clip());
        let child = world.get::<Children>(root).unwrap()[0];
        let node = world.get::<Node>(child).unwrap();
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!(node.border_radius, BorderRadius::MAX);
        assert!(world.get::<BackgroundGradient>(child).is_some());
        assert!(world.get::<Motion>(child).is_none());
        let follower = world.get::<Children>(root).unwrap()[1];
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world.get::<UiTransform>(follower).unwrap().translation,
            Val2::px(10, -30)
        );
        world.despawn(root);
        assert!(world.get_entity(child).is_err());
        assert!(world.get_entity(follower).is_err());
        assert!(world.get_entity(camera).is_ok());
    }

    #[test]
    fn bevy_sprite_bounce_accounts_for_spin_scale_and_long_frames() {
        let mut motion = Motion {
            spec: Spec {
                size: [20.0, 10.0],
                spin: 90.0,
                scale: 2.0,
                bounce: true,
                ..default()
            },
            velocity: Vec2::new(50.0, -140.0),
            position: Vec2::ZERO,
            angle: 0.0,
            phase: 0.0,
        };
        motion.step(1.0, Vec2::splat(100.0), None);
        assert!(motion.position.abs_diff_eq(Vec2::new(30.0, -20.0), 0.001));
        assert_eq!(motion.velocity, Vec2::new(-50.0, -140.0));
        motion.step(1.0, Vec2::splat(5.0), None);
        assert_eq!(motion.position, Vec2::ZERO);
    }

    #[test]
    fn bevy_sprite_cursor_offsets_aim_and_pulse() {
        let mut motion = Motion {
            spec: parse(&json!({
                "cursor":"follow", "position":[12,0], "pulse":{"hz":1,"amplitude":0.5}
            }))
            .unwrap(),
            position: Vec2::ZERO,
            velocity: Vec2::ZERO,
            angle: 0.0,
            phase: 0.0,
        };
        let viewport = Vec2::splat(100.0);
        let transform = motion.step(0.25, viewport, Some(Vec2::new(-12.0, 10.0)));
        assert_eq!(transform.translation, Val2::px(-32, -22));
        assert_eq!(transform.scale, Vec2::splat(1.5));
        motion.spec.cursor = Cursor::Rotate;
        let aim = motion.step(0.0, viewport, Some(Vec2::new(0.0, 15.0)));
        assert!((aim.rotation.as_degrees() - 90.0).abs() < 0.001);
        assert_eq!(motion.step(0.0, viewport, None).rotation, aim.rotation);
    }
}
