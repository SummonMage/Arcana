//! Live mesh handles and in-memory generation, rendered into the lab's UI.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    mesh::VertexAttributeValues,
    prelude::*,
    render::render_resource::TextureFormat,
    ui::FocusPolicy,
};
use std::convert::Infallible;

#[derive(Component)]
#[require(Transform, Visibility)]
enum Preview {
    Alter,
    Generated,
}

#[derive(Component)]
struct Right {
    cube: Handle<Mesh>,
    sphere: Handle<Mesh>,
    enlarged: bool,
}

#[derive(Component)]
struct PendingTorus;

pub(crate) fn plugin(app: &mut App) {
    // Populate reserved handles on the update after setup, never before the
    // owning entity exists or after it has been despawned.
    app.add_systems(Update, (populate, setup, alter).chain());
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let preview = match id {
        "alter_mesh" => Preview::Alter,
        "generated_assets" => Preview::Generated,
        _ => return false,
    };
    commands.entity(root).insert(preview);
    true
}

fn setup(
    mut commands: Commands,
    roots: Query<(Entity, &Preview), Added<Preview>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    server: Option<Res<AssetServer>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials)
    else {
        return;
    };
    for (root, preview) in &roots {
        let (stage, eye, color) = match preview {
            Preview::Alter => (
                RenderLayers::layer(60),
                Vec3::new(0., 3., 12.),
                Color::srgb(0.6, 0.8, 0.6),
            ),
            Preview::Generated => (RenderLayers::layer(61), Vec3::Z * 5., Color::WHITE),
        };
        let screen = images.add(Image::new_target_texture(
            1280,
            720,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ));
        commands.spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ImageNode::new(screen.clone()),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
        commands.spawn((
            ChildOf(root),
            Camera3d::default(),
            Camera {
                order: -15,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.04, 0.09, 0.16)),
                ..default()
            },
            RenderTarget::Image(screen.into()),
            stage.clone(),
            Msaa::Off,
            Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        commands.spawn((
            ChildOf(root),
            DirectionalLight::default(),
            Transform::from_xyz(1., 1., 1.).looking_at(Vec3::ZERO, Vec3::Y),
            stage.clone(),
        ));
        let material = materials.add(StandardMaterial::from(color));
        let shape = |mesh, transform: Transform| {
            (
                ChildOf(root),
                stage.clone(),
                Mesh3d(mesh),
                MeshMaterial3d(material.clone()),
                transform,
            )
        };
        match preview {
            Preview::Alter => {
                // Use private procedural assets so editing the shared cube
                // never changes a model loaded by the host.
                let cube = meshes.add(Cuboid::new(2., 2., 2.));
                commands.spawn(shape(cube.clone(), Transform::from_xyz(-3., 0., 0.)));
                commands.spawn((
                    shape(cube.clone(), Transform::from_xyz(3., 0., 0.)),
                    Right {
                        cube,
                        sphere: meshes.add(Sphere::new(1.2)),
                        enlarged: false,
                    },
                ));
                commands.spawn((
                    ChildOf(root),
                    Node {
                        position_type: PositionType::Absolute,
                        left: percent(6),
                        bottom: percent(4),
                        ..default()
                    },
                    Text::new("Space: swap the right mesh\nEnter: resize every copy of the cube"),
                    TextFont::from_font_size(18.),
                    Pickable::IGNORE,
                    FocusPolicy::Pass,
                ));
            }
            Preview::Generated => {
                let Some(server) = &server else { continue };
                let cone =
                    server.add_async(async { Ok::<_, Infallible>(Mesh::from(Cone::new(1., 2.))) });
                commands.spawn(shape(cone, Transform::from_xyz(-2., 0., 0.)));
                commands.spawn((
                    shape(
                        meshes.reserve_handle(),
                        Transform::from_xyz(2., 0., 0.)
                            .with_rotation(Quat::from_rotation_x(50f32.to_radians())),
                    ),
                    PendingTorus,
                ));
            }
        }
    }
}

fn populate(
    mut commands: Commands,
    pending: Query<(Entity, &Mesh3d), With<PendingTorus>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
) {
    let Some(mut meshes) = meshes else { return };
    for (entity, handle) in &pending {
        meshes
            .insert(handle, Mesh::from(Torus::new(0.8, 1.2)))
            .expect("the entity holds the reserved mesh handle");
        commands.entity(entity).remove::<PendingTorus>();
    }
}

fn alter(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    mut shapes: Query<(&mut Right, &mut Mesh3d)>,
) {
    let (Some(keys), Some(mut meshes)) = (keys, meshes) else {
        return;
    };
    if blocked.is_some_and(|gate| gate.0) {
        return;
    }
    for (mut right, mut mesh) in &mut shapes {
        if keys.just_pressed(KeyCode::Space) {
            mesh.0 = if mesh.0 == right.cube {
                right.sphere.clone()
            } else {
                right.cube.clone()
            };
        }
        if keys.just_pressed(KeyCode::Enter) {
            let Some(mut cube) = meshes.get_mut(&right.cube) else {
                continue;
            };
            if let Some(VertexAttributeValues::Float32x3(positions)) =
                cube.attribute_mut(Mesh::ATTRIBUTE_POSITION)
            {
                let factor = if right.enlarged { 0.5 } else { 2. };
                for coordinate in positions.iter_mut().flatten() {
                    *coordinate *= factor;
                }
                right.enlarged = !right.enlarged;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(id: &str) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        app.update();
        (app, root)
    }

    fn press(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(key);
        app.update();
    }

    fn snapshot(app: &App, entity: Entity) -> (AssetId<Mesh>, [f32; 3]) {
        let id = app.world().get::<Mesh3d>(entity).unwrap().0.id();
        let mesh = app.world().resource::<Assets<Mesh>>().get(id).unwrap();
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("expected vertex positions");
        };
        (id, pos[0])
    }

    #[test]
    fn swap_detaches_only_the_right_mesh_from_shared_vertex_edits() {
        let (mut app, _) = preview("alter_mesh");
        let world = app.world_mut();
        let left = world
            .query_filtered::<Entity, (With<Mesh3d>, Without<Right>)>()
            .single(world)
            .unwrap();
        let right = world
            .query_filtered::<Entity, With<Right>>()
            .single(world)
            .unwrap();
        let cube = snapshot(&app, left);
        assert_eq!(snapshot(&app, right), cube);
        press(&mut app, KeyCode::Enter);
        let enlarged = (cube.0, cube.1.map(|x| x * 2.));
        assert_eq!(snapshot(&app, left), enlarged);
        assert_eq!(snapshot(&app, right), enlarged);
        press(&mut app, KeyCode::Space);
        let sphere = snapshot(&app, right);
        assert_ne!(sphere.0, cube.0);
        press(&mut app, KeyCode::Enter);
        assert_eq!(snapshot(&app, left), cube);
        assert_eq!(snapshot(&app, right), sphere);
        press(&mut app, KeyCode::Space);
        assert_eq!(snapshot(&app, right), cube);
        app.insert_resource(ControlsBlocked(true));
        press(&mut app, KeyCode::Space);
        press(&mut app, KeyCode::Enter);
        assert_eq!(snapshot(&app, right), cube);
        assert_eq!(snapshot(&app, left), cube);
    }

    #[test]
    fn async_cone_and_reserved_torus_load_and_leave_with_the_preview() {
        let (mut app, root) = preview("generated_assets");
        let world = app.world_mut();
        let torus = world
            .query_filtered::<&Mesh3d, With<PendingTorus>>()
            .single(world)
            .unwrap()
            .0
            .id();
        let cone = world
            .query_filtered::<&Mesh3d, Without<PendingTorus>>()
            .single(world)
            .unwrap()
            .0
            .id();
        assert_ne!(cone, torus);
        assert!(!world.resource::<Assets<Mesh>>().contains(torus));
        for _ in 0..100 {
            app.update();
            if app.world().resource::<Assets<Mesh>>().contains(cone) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let world = app.world_mut();
        let meshes = world.resource::<Assets<Mesh>>();
        assert!(meshes.contains(cone));
        assert!(meshes.contains(torus));
        let (target, layer) = world
            .query::<(&RenderTarget, &RenderLayers)>()
            .single(world)
            .unwrap();
        assert!(matches!(target, RenderTarget::Image(_)));
        assert!(!layer.intersects(&RenderLayers::default()));
        world.despawn(root);
        for _ in 0..3 {
            app.update();
        }
        let world = app.world_mut();
        assert!(world.query::<&Camera3d>().iter(world).next().is_none());
        assert!(world.resource::<Assets<Mesh>>().is_empty());
        assert!(world.resource::<Assets<StandardMaterial>>().is_empty());
        assert!(world.resource::<Assets<Image>>().is_empty());
    }
}
