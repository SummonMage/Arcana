//! Camera-facing math demonstrations, drawn in the local XY plane of a retained gizmo.
use bevy::{asset::RenderAssetUsages, mesh::PrimitiveTopology, prelude::*};
use std::f32::consts::TAU;

const CYAN: Color = Color::srgb(0.2, 0.85, 1.);
const GOLD: Color = Color::srgb(1., 0.76, 0.2);
const PINK: Color = Color::srgb(1., 0.25, 0.45);

#[derive(Component)]
enum Demo {
    Bounds { circles: bool },
    Primitives { pair: usize },
    Heart { circles: bool },
}

#[derive(Component)]
struct Fill {
    pair: usize,
    solid: bool,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, animate.run_if(any_with_component::<Demo>));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "bounding_2d" => Demo::Bounds { circles: false },
        "render_primitives" => Demo::Primitives { pair: 0 },
        "custom_primitives" => Demo::Heart { circles: false },
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err() {
            return;
        }
        let Some(mut assets) = world.get_resource_mut::<Assets<GizmoAsset>>() else {
            return;
        };
        let handle = assets.add(GizmoAsset::new());
        let owner = world
            .spawn((
                ChildOf(root),
                Gizmo {
                    handle,
                    depth_bias: -0.002,
                    ..default()
                },
            ))
            .id();
        if world.contains_resource::<Assets<Mesh>>()
            && world.contains_resource::<Assets<StandardMaterial>>()
        {
            spawn_fills(world, owner, &demo);
        }
        world.entity_mut(owner).insert(demo);
    });
    true
}

fn spawn_fills(world: &mut World, owner: Entity, demo: &Demo) {
    let pairs: Vec<[Mesh; 2]> = match demo {
        Demo::Bounds { .. } => return,
        Demo::Primitives { .. } => vec![
            [
                Rectangle::new(1.4, 1.2).into(),
                Cuboid::new(1.4, 1.2, 1.).into(),
            ],
            [Circle::new(0.9).into(), Sphere::new(0.9).into()],
            [
                Capsule2d::new(0.45, 1.).into(),
                Capsule3d::new(0.45, 1.).into(),
            ],
            [Annulus::new(0.5, 0.95).into(), Torus::new(0.5, 0.95).into()],
        ],
        Demo::Heart { .. } => {
            let heart = Heart::new();
            vec![[heart.surface(false), heart.surface(true)]]
        }
    };
    let material = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: if matches!(demo, Demo::Heart { .. }) {
                Color::srgb(0.65, 0.06, 0.2)
            } else {
                Color::srgb(0.12, 0.33, 0.56)
            },
            unlit: true,
            ..default()
        });
    for (pair, meshes) in pairs.into_iter().enumerate() {
        for (index, mesh) in meshes.into_iter().enumerate() {
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            world.spawn((
                ChildOf(owner),
                Fill {
                    pair,
                    solid: index == 1,
                },
                Mesh3d(mesh),
                MeshMaterial3d(material.clone()),
                Visibility::Hidden,
            ));
        }
    }
}

fn animate(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    assets: Option<ResMut<Assets<GizmoAsset>>>,
    targets: Query<&UiTargetCamera>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut demos: Query<(
        &ChildOf,
        &mut Demo,
        &Gizmo,
        &mut Transform,
        Option<&Children>,
    )>,
    mut fills: Query<(&Fill, &mut Transform, &mut Visibility), Without<Demo>>,
) {
    let Some(mut assets) = assets else { return };
    let pressed = |key| keys.as_ref().is_some_and(|keys| keys.just_pressed(key));
    let t = time.elapsed_secs();
    for (parent, mut demo, gizmo, mut transform, children) in &mut demos {
        let Ok(target) = targets.get(parent.parent()) else {
            continue;
        };
        let Ok(camera) = cameras.get(target.0) else {
            continue;
        };
        let Some(mut lines) = assets.get_mut(&gizmo.handle) else {
            continue;
        };
        transform.rotation = camera.rotation();
        transform.translation = camera.transform_point(Vec3::NEG_Z * 5.);
        lines.clear();
        let flat = Isometry2d::new(Vec2::NEG_X * 1.25, Rot2::radians(t * 0.5));
        let solid = Isometry3d::new(Vec3::X * 1.25, Quat::from_euler(EulerRot::YXZ, t, 0.5, 0.3));
        let active = match &mut *demo {
            Demo::Bounds { circles } => {
                *circles ^= pressed(KeyCode::Space);
                draw_bounds(&mut lines, t, *circles);
                continue;
            }
            Demo::Primitives { pair } => {
                if pressed(KeyCode::ArrowUp) {
                    *pair = (*pair + 1) % 4;
                } else if pressed(KeyCode::ArrowDown) {
                    *pair = (*pair + 3) % 4;
                }
                draw_pair(&mut lines, flat, solid, *pair);
                *pair
            }
            Demo::Heart { circles } => {
                *circles ^= pressed(KeyCode::KeyB);
                draw_heart(&mut lines, flat, solid, *circles);
                0
            }
        };
        let Some(children) = children else { continue };
        for child in children.iter() {
            let Ok((fill, mut pose, mut visibility)) = fills.get_mut(child) else {
                continue;
            };
            if fill.pair != active {
                *visibility = Visibility::Hidden;
                continue;
            }
            *visibility = Visibility::Inherited;
            *pose = if fill.solid {
                Transform::from_translation(solid.translation.into()).with_rotation(solid.rotation)
            } else {
                Transform::from_translation(flat.translation.extend(0.))
                    .with_rotation(Quat::from_rotation_z(flat.rotation.as_radians()))
            };
        }
    }
}

fn outline(
    lines: &mut GizmoAsset,
    shape: &impl Bounded2d,
    pose: Isometry2d,
    circles: bool,
    probe: Option<BoundingCircle>,
) {
    if circles {
        let bounds = shape.bounding_circle(pose);
        let hit = probe.is_some_and(|p| bounds.intersects(&p));
        lines.circle_2d(
            bounds.center,
            bounds.circle.radius,
            if hit { PINK } else { GOLD },
        );
    } else {
        let bounds = shape.aabb_2d(pose);
        let hit = probe.is_some_and(|p| bounds.intersects(&p));
        lines.rect_2d(
            bounds.center(),
            bounds.max - bounds.min,
            if hit { PINK } else { GOLD },
        );
    }
}

fn draw_bounds(lines: &mut GizmoAsset, t: f32, circles: bool) {
    let probe = BoundingCircle::new(Vec2::new(2.3 * t.sin(), (2. * t).sin()), 0.38);
    lines.circle_2d(probe.center, probe.circle.radius, Color::WHITE);
    for (i, x) in [-1.65, 0., 1.65].into_iter().enumerate() {
        let pose = Isometry2d::new(Vec2::new(x, 0.), Rot2::radians(t + i as f32));
        match i {
            0 => {
                let shape = Rectangle::new(1.2, 0.65);
                lines.primitive_2d(&shape, pose, CYAN);
                outline(lines, &shape, pose, circles, Some(probe));
            }
            1 => {
                let shape = RegularPolygon::new(0.7, 3);
                lines.primitive_2d(&shape, pose, CYAN);
                outline(lines, &shape, pose, circles, Some(probe));
            }
            _ => {
                let shape = Capsule2d::new(0.3, 0.8);
                lines.primitive_2d(&shape, pose, CYAN);
                outline(lines, &shape, pose, circles, Some(probe));
            }
        }
    }
}

fn draw_pair(lines: &mut GizmoAsset, flat: Isometry2d, solid: Isometry3d, pair: usize) {
    match pair {
        0 => {
            lines.primitive_2d(&Rectangle::new(1.4, 1.2), flat, CYAN);
            lines.primitive_3d(&Cuboid::new(1.4, 1.2, 1.), solid, GOLD);
        }
        1 => {
            lines.primitive_2d(&Circle::new(0.9), flat, CYAN);
            lines.primitive_3d(&Sphere::new(0.9), solid, GOLD);
        }
        2 => {
            lines.primitive_2d(&Capsule2d::new(0.45, 1.), flat, CYAN);
            lines.primitive_3d(&Capsule3d::new(0.45, 1.), solid, GOLD);
        }
        _ => {
            lines.primitive_2d(&Annulus::new(0.5, 0.95), flat, CYAN);
            lines.primitive_3d(&Torus::new(0.5, 0.95), solid, GOLD);
        }
    }
}

// Use the same sampled boundary for drawing, extrusion and bounds.
struct Heart([Vec2; 96]);

impl Primitive2d for Heart {}

impl Bounded2d for Heart {
    fn aabb_2d(&self, pose: impl Into<Isometry2d>) -> Aabb2d {
        Aabb2d::from_point_cloud(pose, &self.0)
    }

    fn bounding_circle(&self, pose: impl Into<Isometry2d>) -> BoundingCircle {
        BoundingCircle::from_point_cloud(pose, &self.0)
    }
}

impl Heart {
    fn new() -> Self {
        Self(std::array::from_fn(|i| {
            let a = TAU * i as f32 / 96.;
            let y = 13. * a.cos() - 5. * (2. * a).cos() - 2. * (3. * a).cos() - (4. * a).cos();
            Vec2::new(16. * a.sin().powi(3), y) / 18.
        }))
    }

    fn surface(&self, solid: bool) -> Mesh {
        let depth = if solid { 0.25 } else { 0. };
        let mut vertices = Vec::new();
        for (i, p) in self.0.iter().enumerate() {
            let q = self.0[(i + 1) % self.0.len()];
            let (a, b) = (p.extend(depth), q.extend(depth));
            vertices.extend([Vec3::Z * depth, b, a]);
            if solid {
                let (c, d) = (p.extend(-depth), q.extend(-depth));
                vertices.extend([Vec3::NEG_Z * depth, c, d, a, b, c, c, b, d]);
            }
        }
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vertices)
        .with_computed_flat_normals()
    }
}

fn draw_heart(lines: &mut GizmoAsset, flat: Isometry2d, solid: Isometry3d, circles: bool) {
    let heart = Heart::new();
    lines.lineloop_2d(heart.0.iter().map(|&p| flat * p), PINK);
    outline(lines, &heart, flat, circles, None);

    for z in [-0.25, 0.25] {
        lines.lineloop(heart.0.iter().map(|p| solid * p.extend(z)), PINK);
    }
    for p in heart.0.iter().step_by(6) {
        lines.line(solid * p.extend(-0.25), solid * p.extend(0.25), CYAN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_gizmos_draw_and_despawn_with_their_root() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<GizmoAsset>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>();
        plugin(&mut app);
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        for id in ["bounding_2d", "render_primitives", "custom_primitives"] {
            let world = app.world_mut();
            let root = world
                .spawn((UiTargetCamera(camera), Transform::default()))
                .id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            app.update();
            let world = app.world_mut();
            let (child, gizmo) = world.query::<(Entity, &Gizmo)>().single(world).unwrap();
            let lines = world
                .resource::<Assets<GizmoAsset>>()
                .get(&gizmo.handle)
                .unwrap();
            assert!(
                !lines.buffer().strip_positions.is_empty()
                    || !lines.buffer().list_positions.is_empty()
            );
            let mut meshes = world.query_filtered::<&Visibility, With<Fill>>();
            let visible = meshes
                .iter(world)
                .filter(|v| **v != Visibility::Hidden)
                .count();
            assert_eq!(visible, if id == "bounding_2d" { 0 } else { 2 });
            world.despawn(root);
            assert!(world.get_entity(child).is_err());
        }
    }

    #[test]
    fn unknown_ids_and_missing_gizmo_assets_are_safe() {
        let mut world = World::new();
        let root = world.spawn_empty().id();
        assert!(!spawn("other", root, &mut world.commands()));
        assert!(spawn("bounding_2d", root, &mut world.commands()));
        world.flush();
        assert!(world.get::<Children>(root).is_none());
    }
}
