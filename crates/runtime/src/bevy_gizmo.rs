//! Retained wire drawings shared by Studio and the player. Vertex positions
//! stay local: Bevy handles parent transforms and camera projection.

use arcana_project::bevy_gizmo::{GizmoSpec, Shape, Style};
use bevy::prelude::*;
use std::f32::consts::FRAC_PI_2;

#[derive(Component)]
#[require(Transform, Visibility)]
pub struct BevyGizmo(pub GizmoSpec);

pub struct BevyGizmoPlugin;

impl Plugin for BevyGizmoPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (sync_gizmos, animate_gizmos).chain());
    }
}

fn sync_gizmos(
    mut commands: Commands,
    mut assets: ResMut<Assets<GizmoAsset>>,
    mut removed: RemovedComponents<BevyGizmo>,
    changed: Query<(Entity, &BevyGizmo), Changed<BevyGizmo>>,
) {
    for entity in removed.read() {
        commands.entity(entity).try_remove::<Gizmo>();
    }
    for (entity, BevyGizmo(spec)) in &changed {
        let style = match spec.style {
            Style::Solid => GizmoLineStyle::Solid,
            Style::Dotted => GizmoLineStyle::Dotted,
            Style::Dashed => GizmoLineStyle::Dashed {
                gap_scale: 2.,
                line_scale: 4.,
            },
        };
        commands.entity(entity).insert(Gizmo {
            handle: assets.add(draw(spec)),
            line_config: GizmoLineConfig {
                width: spec.width,
                style,
                ..default()
            },
            ..default()
        });
    }
}

fn animate_gizmos(time: Res<Time>, mut query: Query<(&BevyGizmo, &mut Gizmo)>) {
    for (BevyGizmo(spec), mut gizmo) in &mut query {
        if spec.speed != 0. {
            // Bevy's dotted/dashed shader repeats every two UV units. Only
            // the uniform changes; no mesh rebuild, body or transform update.
            let phase = (time.elapsed_secs_f64() * f64::from(spec.speed)).rem_euclid(1.);
            gizmo.line_config.animation_offset = 2. * phase as f32;
        }
    }
}

fn color([r, g, b]: [f32; 3]) -> Color {
    Color::srgb(r, g, b)
}

fn draw(spec: &GizmoSpec) -> GizmoAsset {
    let mut g = GizmoAsset::new();
    let c = color(spec.color);
    let origin = Isometry3d::IDENTITY;
    // Grid, rect, circle and ellipse are XY by default. The arc is already XZ.
    let flat = Isometry3d::from_rotation(Quat::from_rotation_x(FRAC_PI_2));
    match &spec.shape {
        Shape::Text { text, size, anchor } => {
            g.text(origin, text, *size, Vec2::from_array(*anchor), c);
        }
        Shape::Line {
            start,
            end,
            end_color,
        } => g.line_gradient(
            Vec3::from_array(*start),
            Vec3::from_array(*end),
            c,
            end_color.map(color).unwrap_or(c),
        ),
        Shape::Arrow { start, end } => {
            g.arrow(Vec3::from_array(*start), Vec3::from_array(*end), c);
        }
        Shape::Ray { start, vector } => {
            g.ray(Vec3::from_array(*start), Vec3::from_array(*vector), c);
        }
        Shape::Axes { length } => {
            g.axes(origin, *length);
        }
        Shape::Cross { half_size } => g.cross(origin, *half_size, c),
        Shape::Polyline { points, closed } => {
            let vertices = points.iter().copied().map(Vec3::from_array);
            if *closed {
                g.lineloop(vertices, c);
            } else {
                g.linestrip(vertices, c);
            }
        }
        Shape::Bezier { points } => {
            let curve = CubicSegment::new_bezier(points.map(Vec3::from_array));
            g.curve_3d(curve, (0..=64).map(|i| i as f32 / 64.), c);
        }
        Shape::Grid { cells, spacing } => {
            g.grid(flat, UVec2::from_array(*cells), Vec2::splat(*spacing), c)
                .outer_edges();
        }
        Shape::Grid3d { cells, spacing } => {
            g.grid_3d(origin, UVec3::from_array(*cells), Vec3::splat(*spacing), c)
                .outer_edges();
        }
        Shape::Rect { size } => g.rect(flat, Vec2::from_array(*size), c),
        Shape::Ellipse { radii } => {
            g.ellipse(flat, Vec2::from_array(*radii), c).resolution(64);
        }
        Shape::Circle { radius } => {
            g.circle(flat, *radius, c).resolution(64);
        }
        Shape::Arc {
            radius,
            angle_degrees,
        } => {
            g.arc_3d(angle_degrees.to_radians(), *radius, origin, c)
                .resolution(64);
        }
        Shape::Sphere { radius } => {
            g.sphere(origin, *radius, c).resolution(64);
        }
        Shape::Cuboid { size } => {
            g.primitive_3d(&Cuboid::from_size(Vec3::from_array(*size)), origin, c);
        }
        Shape::Cylinder { radius, height } => {
            g.primitive_3d(&Cylinder::new(*radius, *height), origin, c)
                .resolution(16);
        }
        Shape::Cone { radius, height } => {
            g.primitive_3d(&Cone::new(*radius, *height), origin, c)
                .resolution(16);
        }
        Shape::Capsule { radius, height } => {
            g.primitive_3d(&Capsule3d::new(*radius, *height), origin, c)
                .resolution(12);
        }
        Shape::Torus {
            inner_radius,
            outer_radius,
        } => {
            g.primitive_3d(&Torus::new(*inner_radius, *outer_radius), origin, c)
                .major_resolution(24)
                .minor_resolution(12);
        }
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn example(shape: Shape) -> BevyGizmo {
        BevyGizmo(GizmoSpec {
            shape,
            color: [1., 0., 0.],
            width: 3.,
            style: Style::Dashed,
            speed: -1.,
        })
    }

    #[test]
    fn stroke_text_respects_anchors_and_rejects_unrenderable_labels() {
        let label = |anchor: f32| {
            let spec = example(Shape::Text {
                text: "Hello".into(),
                size: 1.,
                anchor: [anchor, 0.],
            });
            draw(&spec.0).buffer().strip_positions.clone()
        };
        let left = label(-0.5);
        let right = label(0.5);
        assert!(left.len() > 20);
        assert_eq!(left.len(), right.len());
        assert!(left[0].x > right[0].x + 1.);
        for bad in [" ", "a\0b", "☀"] {
            let value = serde_json::json!({"kind":"text","text":bad,"size":1.0});
            assert!(arcana_project::bevy_gizmo::parse(&value).is_none());
        }
    }

    #[test]
    fn draws_local_geometry_and_gradient() {
        let spec = example(Shape::Line {
            start: [0.; 3],
            end: [1., 0., 0.],
            end_color: Some([0., 0., 1.]),
        });
        let asset = draw(&spec.0);
        let buffer = asset.buffer();
        assert_eq!(buffer.list_positions.as_slice(), &[Vec3::ZERO, Vec3::X]);
        assert_eq!(buffer.list_colors[0].red, 1.);
        assert_eq!(buffer.list_colors[1].blue, 1.);
        let bezier = example(Shape::Bezier {
            points: [[0.; 3], [0., 1., 0.], [1., 1., 0.], [1., 0., 0.]],
        });
        let curve = draw(&bezier.0);
        assert_eq!(curve.buffer().strip_positions[32], Vec3::new(0.5, 0.75, 0.));
    }

    #[test]
    fn animates_without_rebuilding_and_handles_live_edits() {
        let mut app = App::new();
        app.init_resource::<Assets<GizmoAsset>>()
            .init_resource::<Time>()
            .add_plugins(BevyGizmoPlugin);
        let id = app
            .world_mut()
            .spawn(example(Shape::Circle { radius: 2. }))
            .id();
        app.update();
        let handle = app.world().get::<Gizmo>(id).unwrap().handle.clone();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(250));
        app.update();
        let gizmo = app.world().get::<Gizmo>(id).unwrap();
        assert_eq!(gizmo.handle, handle);
        assert_eq!(gizmo.line_config.animation_offset, 1.5);
        assert_eq!(gizmo.line_config.width, 3.);
        app.world_mut()
            .entity_mut(id)
            .insert(example(Shape::Axes { length: 1. }));
        app.update();
        assert_ne!(app.world().get::<Gizmo>(id).unwrap().handle, handle);
        app.world_mut().entity_mut(id).remove::<BevyGizmo>();
        app.update();
        assert!(app.world().get::<Gizmo>(id).is_none());
    }
}
