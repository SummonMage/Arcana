//! Bounded GPU workloads. A lab owns its render target, camera and grid.
use arcana_project::bevy_lab::{Lab, DEFAULT_GRID_SIZE};
use bevy::{camera::{visibility::RenderLayers, RenderTarget}, prelude::*};
use bevy::render::render_resource::TextureFormat;
use std::f32::consts::TAU;

const LAYER: RenderLayers = RenderLayers::layer(59);

#[derive(Component)]
struct Grid {
    lights: bool,
    side: u32,
}

#[derive(Component)]
struct Cell(f32);
#[derive(Component)]
struct Orbit;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (setup, animate).chain());
}

pub(super) fn spawn(lab: &Lab, root: Entity, commands: &mut Commands) -> bool {
    let lights = match lab.id {
        "many_lights" => true,
        "many_materials" => false,
        _ => return false,
    };
    commands.entity(root).insert(Grid { lights, side: lab.grid_size.unwrap_or(DEFAULT_GRID_SIZE) });
    true
}

fn setup(
    mut commands: Commands,
    grids: Query<(Entity, &Grid), Added<Grid>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials) else {return};
    for (root, grid) in &grids {
        let target = images.add(Image::new_target_texture(800, 450, TextureFormat::Rgba8Unorm, Some(TextureFormat::Rgba8UnormSrgb)));
        commands.spawn((
            ImageNode::new(target.clone()),
            Node { width: percent(100), height: percent(100), position_type: PositionType::Absolute, ..default() },
            ChildOf(root),
        ));
        commands.spawn((
            Camera3d::default(), Camera {order: -8, ..default()}, RenderTarget::Image(target.into()),
            Orbit, LAYER, ChildOf(root),
        ));
        let side = grid.side;
        let spacing = 14. / side as f32;
        // The wall is 11 units high. Overlapping rows would have coplanar
        // front faces, leaving their colour up to the GPU's draw order.
        let mesh = meshes.add(Cuboid::new(spacing * 0.91, 10. / side as f32, 0.2));
        let white = materials.add(StandardMaterial { base_color: Color::WHITE, ..default() });
        if !grid.lights {
            commands.spawn((DirectionalLight::default(), Transform::from_xyz(2., 1., 4.).looking_at(Vec3::ZERO, Vec3::Y), LAYER, ChildOf(root)));
        }
        for i in 0..side * side {
            let u = (i % side) as f32 / side as f32;
            let v = (i / side) as f32 / side as f32;
            let angle = (u - 0.5) * 2.4;
            let x = angle.sin() * 7.;
            let z = (1. - angle.cos()) * 7.;
            let y = (v - 0.5) * 11.;
            let phase = TAU * (u + v * 2.);
            let mut tile = commands.spawn((
                Mesh3d(mesh.clone()),
                Transform::from_xyz(x,y,z).with_rotation(Quat::from_rotation_y(-angle)),
                LAYER, ChildOf(root),
            ));
            if grid.lights {
                tile.insert(MeshMaterial3d(white.clone()));
                commands.spawn((
                    PointLight {color: Color::hsl(phase.to_degrees() % 360., 0.9, 0.5),
                        // Keep each tile's illumination local. Summing neighboring
                        // lights in extraction order produced unstable highlights.
                        intensity: 8000., range: spacing * 0.49, ..default()},
                    Transform::from_xyz(x - 0.18 * angle.sin(), y, z + 0.18 * angle.cos()),
                    Cell(phase), LAYER, ChildOf(root),
                ));
            } else {
                tile.insert((MeshMaterial3d(materials.add(StandardMaterial::default())), Cell(phase)));
            }
        }
    }
}

fn animate(
    time: Option<Res<Time>>,
    mut cameras: Query<&mut Transform, With<Orbit>>,
    mut lights: Query<(&Cell, &mut PointLight)>,
    tiles: Query<(&Cell, &MeshMaterial3d<StandardMaterial>)>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(time) = time else {return};
    let t = time.elapsed_secs();
    for mut camera in &mut cameras {
        *camera = Transform::from_xyz(3. * (0.6*t).sin(), t.sin(), 15.).looking_at(Vec3::ZERO, Vec3::Y);
    }
    for (cell, mut light) in &mut lights {
        light.intensity = 4200. + 3800. * (cell.0 + t * 3.).sin();
    }
    if let Some(mut materials) = materials {
        for (cell, handle) in &tiles {
            if let Some(mut material) = materials.get_mut(handle) {
                material.base_color = Color::hsl((cell.0.to_degrees() + t*45.) % 360., 0.85, 0.53);
            }
        }
    }
}

#[test]
fn editable_grids_animate_distinct_workloads_and_drop_with_root() {
    for lights in [true, false] {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>().init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>().init_resource::<Time>();
        plugin(&mut app);
        let root = app.world_mut().spawn(Grid {lights, side:16}).id();
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<&PointLight>().iter(world).count(), if lights {256} else {0});
        let handles = world.query::<&MeshMaterial3d<StandardMaterial>>().iter(world).map(|m|m.id()).collect::<std::collections::HashSet<_>>();
        assert_eq!(handles.len(), if lights {1} else {256});
        let energy = |world: &mut World| world.query::<&PointLight>().iter(world).next().map(|v| v.intensity);
        let before = energy(world);
        let first = *handles.iter().next().unwrap();
        let color = |world: &World| world.resource::<Assets<StandardMaterial>>().get(first).unwrap().base_color;
        let rgb = color(world);
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs(1));
        app.update();
        if lights {assert_ne!(before, energy(app.world_mut()));} else {assert_ne!(rgb, color(app.world()));}
        app.world_mut().despawn(root);
        assert_eq!(app.world_mut().query::<&Cell>().iter(app.world()).count(), 0);
    }
}
