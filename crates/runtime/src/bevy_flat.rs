//! Native 2D geometry in a separate camera layer over the 3D viewport.
use arcana_project::bevy_flat::{parse, Alpha, Flat, Shape, KIND};
use bevy::{
    asset::RenderAssetUsages,
    camera::{visibility::RenderLayers, CameraUpdateSystems},
    mesh::{CircularMeshUvMode, CircularSectorMeshBuilder, CircularSegmentMeshBuilder, Indices},
    prelude::*,
    sprite_render::AlphaMode2d,
};
use std::f32::consts::{FRAC_PI_2, TAU};

#[derive(Component)]
pub struct FlatCamera(Entity);

#[derive(Component)]
struct Drawing(Flat);

pub fn spawn(commands: &mut Commands, source: Entity, scene: &arcana_project::Scene) -> Option<Entity> {
    let mut root = None;
    for entity in &scene.entities {
        let data = |kind| entity.components.iter().find(|c| c.kind == kind).map(|c| &c.data);
        let Some(spec) = data(KIND).and_then(parse) else { continue };
        let camera = *root.get_or_insert_with(|| commands.spawn((
            FlatCamera(source), Camera2d, RenderLayers::layer(23),
            Camera { order: 1, is_active: false, clear_color: ClearColorConfig::None, ..default() },
        )).id());
        let pose = data("Transform").and_then(crate::scene::parse_transform).unwrap_or_default();
        commands.spawn((Drawing(spec), pose, RenderLayers::layer(23), ChildOf(camera)));
    }
    root
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (materialize, resolve).chain())
        .add_systems(PostUpdate, follow.before(CameraUpdateSystems));
}

fn follow(
    source: Query<(&Camera, Ref<bevy::camera::RenderTarget>), Without<FlatCamera>>,
    mut views: Query<(&FlatCamera, &mut Camera, &mut bevy::camera::RenderTarget)>,
) {
    for (owner, mut camera, mut target) in &mut views {
        let Ok((original, original_target)) = source.get(owner.0) else {
            camera.is_active = false;
            continue;
        };
        camera.is_active = original.is_active;
        camera.order = original.order + 1;
        camera.viewport.clone_from(&original.viewport);
        if original_target.is_changed() || target.is_added() {
            *target = (*original_target).clone();
        }
    }
}

fn materialize(
    mut commands: Commands,
    pending: Query<(Entity, &Drawing), Without<Mesh2d>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    server: Option<Res<AssetServer>>,
) {
    for (id, Drawing(spec)) in &pending {
        let [r,g,b,a] = spec.color;
        let material = ColorMaterial {
            color: Color::srgba(r,g,b,a),
            alpha_mode: match spec.alpha_mode {
                Alpha::Blend => AlphaMode2d::Blend,
                Alpha::Opaque => AlphaMode2d::Opaque,
                Alpha::Mask => AlphaMode2d::Mask(0.5),
            },
            ..default()
        };
        let handle = materials.add(material);
        let mut entity = commands.entity(id);
        entity.insert((Mesh2d(meshes.add(geometry(spec))), MeshMaterial2d(handle)));
        if let (Some(path), Some(server)) = (&spec.texture, server.as_deref()) {
            if local_asset(path) {
                entity.insert(Pending(server.load(path.clone())));
            }
        }
    }
}

fn local_asset(path: &str) -> bool {
    let Some(root) = std::env::var_os("BEVY_ASSET_ROOT") else { return false };
    let Ok(root) = std::path::Path::new(&root).join("assets").canonicalize() else { return false };
    root.join(path).canonicalize().is_ok_and(|p| p.starts_with(root) && p.is_file())
}

#[derive(Component)]
struct Pending(Handle<Image>);

fn resolve(
    mut commands: Commands,
    images: Res<Assets<Image>>,
    server: Option<Res<AssetServer>>,
    pending: Query<(Entity, &Pending, &MeshMaterial2d<ColorMaterial>)>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    let Some(server) = server else { return };
    for (entity, Pending(image), material) in &pending {
        if images.contains(image) {
            if let Some(mut target) = materials.get_mut(&material.0) {
                target.texture = Some(image.clone());
            }
        } else if !matches!(server.load_state(image), bevy::asset::LoadState::Failed(_)) {
            continue;
        }
        commands.entity(entity).remove::<Pending>();
    }
}

fn geometry(spec: &Flat) -> Mesh {
    macro_rules! profile {
        ($p:expr) => {{
            let shape = $p;
            if spec.ring { Mesh::from(shape.to_ring(0.05)) } else { Mesh::from(shape) }
        }};
    }
    let mut mesh = match spec.shape {
        Shape::Circle => profile!(Circle::new(0.5)),
        Shape::Rectangle if spec.ring => Mesh::from(Ring::new(
            Rectangle::new(1.,1.), Rectangle::new(0.8,0.9))),
        Shape::Rectangle => Mesh::from(Rectangle::new(1.,1.)),
        Shape::Rhombus => profile!(Rhombus::new(0.75,1.)),
        Shape::Triangle => profile!(Triangle2d::new(Vec2::Y*0.5, Vec2::splat(-0.5), Vec2::new(0.5,-0.5))),
        Shape::Line => Mesh::from(Segment2d::new(Vec2::new(-0.5,0.5),Vec2::new(0.5,-0.5))),
        Shape::Polyline => Mesh::from(Polyline2d::new(vec![
            Vec2::new(-0.5,0.5),Vec2::new(0.,-0.5),Vec2::splat(0.5)
        ])),
        Shape::Capsule => profile!(Capsule2d::new(0.25,0.5)),
        Shape::Hexagon => profile!(RegularPolygon::new(0.5,6)),
        Shape::Annulus => Mesh::from(Annulus::new(0.25,0.5)),
        Shape::Ellipse => {
            let oval = Ellipse::new(0.25,0.5);
            if spec.ring { Mesh::from(Ring::new(oval,Ellipse::new(0.2,0.45))) }
            else { Mesh::from(oval) }
        }
        Shape::Sector if spec.turns.is_some() => {
            let sector = CircularSector::from_turns(0.5,spec.turns.unwrap());
            CircularSectorMeshBuilder::new(sector)
                .uv_mode(CircularMeshUvMode::Mask { angle: -sector.half_angle() }).build()
        }
        Shape::Segment if spec.turns.is_some() => {
            let segment = CircularSegment::from_turns(0.5,spec.turns.unwrap());
            CircularSegmentMeshBuilder::new(segment)
                .uv_mode(CircularMeshUvMode::Mask { angle: FRAC_PI_2 }).build()
        }
        Shape::Sector if spec.ring => Mesh::from(Ring::new(
            CircularSector::new(0.5,1.), CircularSector::new(0.45,1.))),
        Shape::Sector => Mesh::from(CircularSector::new(0.5,1.)),
        Shape::Segment => profile!(CircularSegment::new(0.5,1.25)),
        Shape::Star => star(),
    };
    if let Some(corners) = spec.corners {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, corners.to_vec());
    }
    mesh
}

fn star() -> Mesh {
    let mut points = vec![[0.; 3]];
    let mut colors = vec![[0.,0.,0.,1.]];
    let mut indices = vec![0,1,10];
    for i in 0..10 {
        let (s,c) = (TAU * i as f32 / 10.).sin_cos();
        let radius = if i%2 == 0 {0.5} else {0.25};
        points.push([radius*s,radius*c,0.]);
        colors.push([1.,1.,0.,1.]);
        if i > 0 { indices.extend([0,i+1,i]); }
    }
    Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, points)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices))
}
