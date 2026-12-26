//! Headless behavior checks for the Math and Transforms examples.

use std::f32::consts::{FRAC_PI_4, PI, SQRT_2};

use bevy::{
    gizmos::gizmos::GizmoBuffer,
    math::{Isometry2d, StableInterpolate},
    prelude::*,
};

#[test]
fn bounding_2d() {
    // Cast toward the spinning square from above. At 45 degrees its AABB
    // reaches the enclosing circle, while the circle itself never changes.
    let square = Rectangle::new(80., 80.);
    let center = Vec2::new(0., 75.);
    let upright = square.aabb_2d(center);
    let turned = Isometry2d::new(center, Rot2::radians(FRAC_PI_4));
    let diamond = square.aabb_2d(turned);
    let circle = square.bounding_circle(turned);
    assert_eq!(circle, square.bounding_circle(center));

    let ray = RayCast2d::new(Vec2::Y * 250., Dir2::NEG_Y, 130.);
    assert_eq!(ray.aabb_intersection_at(&upright), None);
    let hit = ray.aabb_intersection_at(&diamond).unwrap();
    assert!((hit - (250. - 75. - 40. * SQRT_2)).abs() < 1e-4);
    assert!((ray.circle_intersection_at(&circle).unwrap() - hit).abs() < 1e-4);

    let box_cast = AabbCast2d {
        aabb: Aabb2d::new(Vec2::ZERO, Vec2::splat(15.)),
        ray: ray.clone(),
    };
    let circle_cast = BoundingCircleCast {
        circle: BoundingCircle::new(Vec2::ZERO, 15.),
        ray,
    };
    assert_eq!(box_cast.aabb_collision_at(upright), Some(120.));
    assert!((circle_cast.circle_collision_at(circle).unwrap() - (hit - 15.)).abs() < 1e-4);
}

#[test]
fn render_primitives() {
    // Compare the two sides of the demo without rasterizing either one.
    let rectangle = Rectangle::new(100., 200.);
    let angle = FRAC_PI_4;
    let left = Isometry2d::new(Vec2::new(-200., 0.), Rot2::radians(angle));
    let mut gizmos = GizmoBuffer::<DefaultGizmoConfigGroup, ()>::default();
    gizmos.primitive_2d(&rectangle, left, Color::WHITE);

    let right = Transform::from_xyz(200., 0., 0.).with_rotation(Quat::from_rotation_z(angle));
    let mesh = rectangle.mesh().build();
    let corners = mesh
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap();
    assert_eq!(corners.len(), 4);
    let outline = &gizmos.strip_positions;
    assert_eq!(outline[0], outline[4]);
    for &corner in corners {
        let opposite = right.transform_point(Vec3::from(corner)) - 400. * Vec3::X;
        assert!(outline[..4].iter().any(|p| p.abs_diff_eq(opposite, 1e-4)));
    }
}

#[test]
fn custom_primitives() {
    // The demo's two circular lobes meet the pointed base at 45 degrees.
    struct Heart(f32);

    impl Primitive2d for Heart {}

    impl Measured2d for Heart {
        fn area(&self) -> f32 {
            let circle = Circle::new(self.0).area();
            let triangle = self.0 * self.0 * (1. + SQRT_2) / 2.;
            2. * circle + 4. * (triangle - circle * 3. / 16.)
        }

        fn perimeter(&self) -> f32 {
            self.0 * (2.5 * PI + 2. * SQRT_2 + 2.)
        }
    }

    // Bevy should subtract the inner heart from the caps but add its walls.
    let hollow = Ring::new(Heart(0.5), Heart(0.3));
    let solid = Extrusion::new(hollow, 1.);
    let cap = (1.25 * PI + 2. * (1. + SQRT_2)) * (0.5_f32.powi(2) - 0.3_f32.powi(2));
    let walls = (2.5 * PI + 2. * (1. + SQRT_2)) * (0.5 + 0.3);
    assert!((solid.volume() - cap).abs() < 1e-5);
    assert!((solid.area() - (2. * cap + walls)).abs() < 1e-5);
}

#[test]
fn align() {
    // The ship's nose must point along the first vector. Its right axis
    // can only follow the part of the second vector orthogonal to the nose.
    let first = Vec3::Y;
    let second = (Vec3::Y + Vec3::Z).normalize();
    let target = Transform::IDENTITY.aligned_by(Vec3::NEG_Z, first, Vec3::X, second);
    assert!(target.forward().abs_diff_eq(first, 1e-6));
    assert!(target.right().abs_diff_eq(Vec3::Z, 1e-6));

    let mut ship = Transform::IDENTITY;
    let initial = ship.rotation.angle_between(target.rotation);
    ship.rotation.smooth_nudge(&target.rotation, 3., 0.25);
    let remaining = ship.rotation.angle_between(target.rotation);
    assert!(remaining > 0. && remaining < initial);
}

#[test]
fn smooth_follow() {
    // A long frame should stop the speed-5 target at its destination.
    let destination = Vec3::new(1., 0., -1.);
    let mut target = Vec3::ZERO;
    let delta = destination - target;
    target += Dir3::new(delta).unwrap() * delta.length().min(5. * 0.5);
    assert!(target.abs_diff_eq(destination, 1e-6));

    // For a stationary target the follower closes the same fraction of
    // the gap regardless of frame rate.
    let start = Vec3::new(0., -2., 0.);
    let mut coarse = start;
    coarse.smooth_nudge(&target, 2., 0.5);
    let mut fine = start;
    for _ in 0..30 {
        fine.smooth_nudge(&target, 2., 1. / 60.);
    }
    let expected = target + (start - target) * (-1_f32).exp();
    assert!(coarse.abs_diff_eq(expected, 1e-6));
    assert!(fine.abs_diff_eq(coarse, 1e-6));
}
