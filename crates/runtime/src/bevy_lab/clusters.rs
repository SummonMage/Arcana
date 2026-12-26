//! CPU cluster LOD by default, with an opt-in Bevy meshlet renderer.
mod native;
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    asset::RenderAssetUsages,
    camera::{visibility::RenderLayers, RenderTarget},
    mesh::Indices,
    prelude::*,
    render::{
        render_resource::{Extent3d, PrimitiveTopology, TextureFormat},
        renderer::RenderDevice,
    },
    ui::FocusPolicy,
};

const STAGE: RenderLayers = RenderLayers::layer(57);
const SIDE: usize = 24;
const PATCH: usize = 16;
const WIDTH: usize = SIDE * PATCH + 1;
const STEPS: [usize; 3] = [2, 4, 8];

#[derive(Component, Clone, Copy)]
enum Demo {
    Relief,
    Palette,
}

#[derive(Component)]
struct Cluster {
    center: Vec3,
    levels: [Handle<Mesh>; 3],
}

#[derive(Component)]
struct Orbit {
    seconds: f32,
    readout: Entity,
    screen: Entity,
    demo: Demo,
    unsupported: bool,
}

#[derive(Component)]
struct Screen(Handle<Image>);

pub(super) fn plugin(app: &mut App) {
    app.insert_non_send(None::<native::Renderer>)
        .add_systems(Update, (setup, resize, orbit).chain());
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "meshlet" => Demo::Relief,
        "many_meshlet_materials" => Demo::Palette,
        _ => return false,
    };
    commands.entity(root).insert(demo);
    true
}

struct Sample {
    position: [f32; 3],
    normal: [f32; 3],
    color: [f32; 4],
}

// Generate one continuous surface before partitioning. Even normals at the
// perimeter of a cluster use samples from both sides of the join.
fn surface() -> Vec<Sample> {
    let positions: Vec<_> = (0..WIDTH * WIDTH)
        .map(|i| {
            let x = (i % WIDTH) as f32 / PATCH as f32 - SIDE as f32 * 0.5;
            let z = (i / WIDTH) as f32 / PATCH as f32 - SIDE as f32 * 0.5;
            let r = x.hypot(z) + 0.45 * (1.6 * z + x).sin();
            let ridge = (1.7 * r).cos() * 0.45 + (x * 0.7 + z * 0.45).sin() * 0.6;
            let detail = (8. * x + z).sin() * (7. * z - x).cos() * 0.09
                + (19. * x + 12. * z).cos() * 0.035;
            Vec3::new(x, ridge + detail, z)
        })
        .collect();
    let at = |x: usize, z: usize| positions[z.min(WIDTH - 1) * WIDTH + x.min(WIDTH - 1)];
    positions
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let (x, z) = (i % WIDTH, i / WIDTH);
            let dx = at(x + 1, z) - at(x.saturating_sub(1), z);
            let dz = at(x, z + 1) - at(x, z.saturating_sub(1));
            let tint = Vec3::new(0.02, 0.19, 0.28)
                .lerp(Vec3::new(0.95, 0.73, 0.4), (0.5 + p.y * 0.47).clamp(0., 1.));
            Sample {
                position: p.to_array(),
                normal: dz.cross(dx).normalize().to_array(),
                color: tint.extend(1.).to_array(),
            }
        })
        .collect()
}

struct Topology {
    offsets: Vec<usize>,
    indices: Vec<u16>,
}

// Fan each cell from its center. Interior edges use only their endpoints;
// patch edges always include every unit segment, regardless of the neighbor.
fn topology(step: usize) -> Topology {
    let mut offsets = Vec::new();
    let mut indices = Vec::new();
    let mut lookup = [[None; PATCH + 1]; PATCH + 1];
    let mut vertex = |x: usize, z: usize| {
        *lookup[z][x].get_or_insert_with(|| {
            offsets.push(z * WIDTH + x);
            (offsets.len() - 1) as u16
        })
    };
    for z in (0..PATCH).step_by(step) {
        for x in (0..PATCH).step_by(step) {
            let center = vertex(x + step / 2, z + step / 2);
            let mut prev = vertex(x, z);
            let mut edge = |border: bool, point: &dyn Fn(usize) -> (usize, usize)| {
                let stride = if border { 1 } else { step };
                for t in (stride..=step).step_by(stride) {
                    let (u, v) = point(t);
                    let next = vertex(u, v);
                    indices.extend([center, prev, next]);
                    prev = next;
                }
            };
            edge(x == 0, &|t| (x, z + t));
            edge(z + step == PATCH, &|t| (x + t, z + step));
            edge(x + step == PATCH, &|t| (x + step, z + step - t));
            edge(z == 0, &|t| (x + step - t, z));
        }
    }
    Topology { offsets, indices }
}

impl Topology {
    fn mesh(&self, samples: &[Sample], start: usize, relief: bool) -> Mesh {
        let vertices = self.offsets.iter().map(|&offset| &samples[start + offset]);
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vertices.clone().map(|v| v.position).collect::<Vec<_>>(),
            )
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_NORMAL,
                vertices.clone().map(|v| v.normal).collect::<Vec<_>>(),
            )
            .with_inserted_indices(Indices::U16(self.indices.clone()));
        if relief {
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_COLOR,
                vertices.map(|v| v.color).collect::<Vec<_>>(),
            );
        }
        mesh
    }
}

fn tile_material(i: usize) -> StandardMaterial {
    let hue = (i * 137 % (SIDE * SIDE)) as f32 * 360. / (SIDE * SIDE) as f32;
    StandardMaterial {
        base_color: Color::hsl(hue, 0.72, 0.6),
        perceptual_roughness: 0.36 + 0.02 * (i % SIDE) as f32,
        ..default()
    }
}

fn setup(
    roots: Query<(Entity, &Demo), Added<Demo>>,
    mut commands: Commands,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials)
    else {
        return;
    };
    for (root, demo) in &roots {
        let target = images.add(Image::new_target_texture(
            960, 540, TextureFormat::Rgba8Unorm, Some(TextureFormat::Rgba8UnormSrgb),
        ));
        let screen = commands.spawn((
            Screen(target.clone()),
            ImageNode::new(target.clone()),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ChildOf(root), Pickable::IGNORE, FocusPolicy::Pass,
        )).id();
        let readout = commands.spawn((
            Text::new("CPU cluster LOD"),
            TextFont::from_font_size(16.),
            BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
            ZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                bottom: percent(3),
                left: percent(6),
                padding: UiRect::all(px(8)),
                ..default()
            },
            ChildOf(root), Pickable::IGNORE, FocusPolicy::Pass,
        )).id();
        let initial_eye = eye(0.);
        commands.spawn((
            Camera3d::default(),
            Camera {
                order: -10,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.055, 0.08, 0.15)),
                ..default()
            },
            RenderTarget::Image(target.into()),
            Orbit { seconds: 0., readout, screen, demo: *demo, unsupported: false },
            initial_eye, STAGE, ChildOf(root),
        ));
        commands.spawn((
            DirectionalLight::default(),
            Transform::from_xyz(-3., 5., 2.).looking_at(Vec3::ZERO, Vec3::Y),
            STAGE, ChildOf(root),
        ));

        let samples = surface();
        let layouts = STEPS.map(topology);
        let relief = matches!(demo, Demo::Relief);
        let shared = relief.then(|| materials.add(StandardMaterial::default()));
        for i in 0..SIDE * SIDE {
            let start = ((i / SIDE) * WIDTH + i % SIDE) * PATCH;
            let center = samples[start + (WIDTH + 1) * PATCH / 2].position.into();
            let levels = layouts.each_ref().map(|layout| {
                meshes.add(layout.mesh(&samples, start, relief))
            });
            let material = shared.clone().unwrap_or_else(|| materials.add(tile_material(i)));
            commands.spawn((
                Mesh3d(levels[detail(center, initial_eye.translation)].clone()),
                MeshMaterial3d(material),
                Cluster { center, levels },
                STAGE, ChildOf(root),
            ));
        }
    }
}

fn resize(
    screens: Query<(&ComputedNode, &Screen), Changed<ComputedNode>>,
    images: Option<ResMut<Assets<Image>>>,
) {
    let Some(mut images) = images else { return };
    for (node, screen) in &screens {
        let size = node.size().as_uvec2();
        if size.min_element() < 2 {
            continue;
        }
        if let Some(mut image) = images.get_mut(&screen.0) {
            if image.size() != size {
                image.resize(Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                });
            }
        }
    }
}

fn eye(seconds: f32) -> Transform {
    let angle = seconds * 0.19;
    let radius = 11. - 7. * (seconds * 0.41).cos();
    Transform::from_xyz(radius * angle.sin(), radius * 0.78, radius * angle.cos())
        .looking_at(Vec3::ZERO, Vec3::Y)
}

fn detail(center: Vec3, eye: Vec3) -> usize {
    let distance = center.distance(eye);
    usize::from(distance > 7.) + usize::from(distance > 14.)
}

fn orbit(
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    device: Option<Res<RenderDevice>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut renderer: NonSendMut<Option<native::Renderer>>,
    mut cameras: Query<(&ChildOf, &mut Orbit, &mut Transform, &mut Camera)>,
    mut screens: Query<(&Screen, &mut ImageNode)>,
    mut clusters: Query<(&ChildOf, &Cluster, &mut Mesh3d)>,
    mut labels: Query<&mut Text>,
) {
    let renderer = &mut *renderer;
    if renderer.as_ref().is_some_and(|r| !screens.contains(r.screen)) {
        *renderer = None;
    }
    let Some(time) = time else { return };
    let toggle = keys.is_some_and(|k| k.just_pressed(KeyCode::KeyT))
        && !blocked.is_some_and(|b| b.0);
    for (root, mut orbit, mut camera, mut cpu) in &mut cameras {
        orbit.seconds += time.delta_secs();
        *camera = eye(orbit.seconds);
        if let (Ok((screen, mut node)), Some(images)) =
            (screens.get_mut(orbit.screen), images.as_deref_mut())
        {
            if toggle && renderer.is_none() {
                *renderer = native::Renderer::start(orbit.screen, orbit.demo, device.as_deref(), images);
                orbit.unsupported = renderer.is_none();
            } else if toggle && renderer.as_ref().is_some_and(|r| r.screen == orbit.screen) {
                *renderer = None;
            }
            if let Some(active) = renderer.as_mut().filter(|r| r.screen == orbit.screen) {
                if active.draw(*camera, images, &mut node) {
                    cpu.is_active = false;
                    if let Ok(mut label) = labels.get_mut(orbit.readout) {
                        label.0 = "Native Bevy meshlets    GPU cluster LOD    T: CPU".into();
                    }
                    continue;
                }
                *renderer = None;
                orbit.unsupported = true;
            }
            if !cpu.is_active {
                cpu.is_active = true;
                node.image = screen.0.clone();
            }
        }
        let mut counts = [0; 3];
        for (owner, cluster, mut mesh) in &mut clusters {
            if owner.parent() != root.parent() {
                continue;
            }
            let level = detail(cluster.center, camera.translation);
            counts[level] += 1;
            let handle = &cluster.levels[level];
            if mesh.0 != *handle {
                mesh.0 = handle.clone();
            }
        }
        if let Ok(mut label) = labels.get_mut(orbit.readout) {
            let [fine, medium, coarse] = counts;
            label.0 = format!("CPU cluster LOD    Fine {fine}    Medium {medium}    Coarse {coarse}");
            if orbit.unsupported {
                label.0.push_str("    Native meshlets unavailable");
            } else {
                label.0.push_str("    T: native");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_levels_have_the_same_unbroken_boundary_and_no_internal_holes() {
        let mut previous = usize::MAX;
        for step in STEPS {
            let layout = topology(step);
            assert!(layout.indices.len() < previous);
            previous = layout.indices.len();
            let mut edges = HashSet::new();
            for tri in layout.indices.chunks_exact(3) {
                for i in 0..3 {
                    let a = layout.offsets[tri[i] as usize];
                    let b = layout.offsets[tri[(i + 1) % 3] as usize];
                    assert_ne!(a, b);
                    assert!(edges.insert((a, b)), "overlapping edge at step {step}");
                }
            }
            // Cancel shared edges with opposite winding. The only edges left
            // must be the same unit segments at every level, in global grid order.
            let mut boundary: HashSet<_> = edges.iter().copied()
                .filter(|&(a, b)| !edges.contains(&(b, a)))
                .collect();
            for t in 0..PATCH {
                let right = t * WIDTH + PATCH;
                let bottom = PATCH * WIDTH + t;
                assert!(boundary.remove(&(t * WIDTH, (t + 1) * WIDTH)));
                assert!(boundary.remove(&(bottom, bottom + 1)));
                assert!(boundary.remove(&(right + WIDTH, right)));
                assert!(boundary.remove(&(t + 1, t)));
            }
            assert!(boundary.is_empty(), "interior gap at step {step}");
        }
    }

    #[test]
    fn orbit_changes_detail_independently_across_the_surface() {
        let near = eye(0.).translation;
        assert_eq!(detail(Vec3::ZERO, near), 0);
        assert_eq!(detail(Vec3::new(0., 0., -11.), near), 2);
        assert_eq!(detail(Vec3::ZERO, eye(7.).translation), 2);
    }

    #[test]
    fn cpu_lod_swaps_real_patch_meshes_without_reassigning_materials() {
        use bevy::ecs::system::RunSystemOnce;
        use std::{collections::HashSet, time::Duration};

        for (id, expected_materials) in [("meshlet", 1), ("many_meshlet_materials", SIDE * SIDE)] {
            let mut world = World::new();
            world.init_resource::<Assets<Image>>();
            world.init_resource::<Assets<Mesh>>();
            world.init_resource::<Assets<StandardMaterial>>();
            world.init_resource::<Time>();
            world.insert_non_send(None::<native::Renderer>);
            let root = world.spawn_empty().id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            world.run_system_once(setup).unwrap();

            let mut patches = world.query::<(
                Entity,
                &Cluster,
                &Mesh3d,
                &MeshMaterial3d<StandardMaterial>,
            )>();
            let initial: Vec<_> = patches
                .iter(&world)
                .map(|(entity, cluster, mesh, material)| {
                    let level = detail(cluster.center, eye(0.).translation);
                    assert_eq!(mesh.0, cluster.levels[level]);
                    (entity, mesh.0.id(), material.0.id())
                })
                .collect();
            assert_eq!(initial.len(), SIDE * SIDE);
            let materials: HashSet<_> = initial.iter().map(|entry| entry.2).collect();
            assert_eq!(materials.len(), expected_materials);

            world.resource_mut::<Time>().advance_by(Duration::from_secs(7));
            world.run_system_once(orbit).unwrap();
            let meshes = world.resource::<Assets<Mesh>>();
            let mut simplified = 0;
            for (entity, previous, material_id) in initial {
                let (_, cluster, mesh, material) = patches.get(&world, entity).unwrap();
                let level = detail(cluster.center, eye(7.).translation);
                assert_eq!(mesh.0, cluster.levels[level]);
                assert_eq!(material.0.id(), material_id);
                let old = meshes.get(previous).unwrap();
                let current = meshes.get(&mesh.0).unwrap();
                if current.count_vertices() < old.count_vertices() {
                    simplified += 1;
                }
            }
            assert!(simplified > 0, "{id} never switched to a simpler mesh");
        }
    }
}
