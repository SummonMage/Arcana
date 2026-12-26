//! Pointer backends scoped to a lab, without enabling picking on every scene mesh.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{CameraUpdateSystems, RenderTarget, visibility::RenderLayers},
    picking::{
        PickingSystems,
        backend::{HitData, PointerHits, ray::RayMap},
        events::PointerState,
        mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings},
        pointer::{PointerInteraction, PointerLocation},
    },
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::widget::ViewportNode,
};

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Demo {
    Simple,
    Mesh,
    Custom,
    Debug,
    Mirrors,
    Plane,
}

#[derive(Component)]
struct Surface {
    name: &'static str,
    normal: Handle<StandardMaterial>,
    hover: Handle<StandardMaterial>,
    selected: bool,
}

#[derive(Component)]
struct Readout;

// Keep diagnostics on the lab, never on the host's global picking plugin.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum Diagnostics {
    Normal,
    Noisy,
    Disabled,
}

#[derive(Debug)]
struct Triangle {
    vertices: Option<[Vec3; 3]>,
    index: Option<usize>,
    weights: Vec3,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        PreUpdate,
        (
            mesh_hits
                .in_set(PickingSystems::Backend)
                .run_if(any_with_component::<Surface>)
                .run_if(resource_exists::<Assets<Mesh>>)
                .run_if(resource_exists::<RayMap>)
                .run_if(resource_exists::<Messages<PointerHits>>),
            prioritize_lab_hits
                .after(PickingSystems::Backend)
                .before(PickingSystems::Hover)
                .run_if(any_with_component::<super::LabRoot>)
                .run_if(resource_exists::<Messages<PointerHits>>),
        ),
    )
    .add_systems(
        Update,
        (
            cycle_diagnostics
                .run_if(any_with_component::<Diagnostics>)
                .before(show_hits),
            show_hits
                .run_if(any_with_component::<Demo>)
                .run_if(resource_exists::<GizmoConfigStore>)
                .run_if(resource_exists::<Assets<Mesh>>)
                .run_if(resource_exists::<RayMap>),
            control_2d.run_if(any_with_component::<ProjectionView>),
            preview_drop
                .run_if(any_with_component::<DragSource>)
                .run_if(resource_exists::<PointerState>),
        ),
    )
    .add_systems(
        PostUpdate,
        project_2d
            .after(CameraUpdateSystems)
            .after(TransformSystems::Propagate)
            .run_if(any_with_component::<ProjectionView>),
    );
}

// Studio draws its full-window UI above the scene camera. Only promote actual
// lab hits, not the game viewport or arbitrary hits on the same window.
fn prioritize_lab_hits(
    mut hits: MessageMutator<PointerHits>,
    roots: Query<(), With<super::LabRoot>>,
    parents: Query<&ChildOf>,
) {
    for group in hits.read() {
        if !group.picks.is_empty()
            && group.picks.iter().all(|(entity, _)| {
                parents.iter_ancestors(*entity).any(|e| roots.contains(e))
            })
        {
            group.order += 2.0;
        }
    }
}

fn panel(left: f32, top: f32, width: f32, height: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: percent(left),
        top: percent(top),
        width: percent(width),
        height: percent(height),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    }
}

const BLUE: Color = Color::srgb(0.09, 0.42, 0.78);
const GOLD: Color = Color::srgb(1.0, 0.69, 0.15);
const TEAL: Color = Color::srgb(0.04, 0.75, 0.61);
const DARK: Color = Color::srgb(0.055, 0.095, 0.17);

fn label(commands: &mut Commands, parent: Entity, value: &str) -> Entity {
    commands.spawn((
        Text::new(value),
        TextFont::from_font_size(16.),
        Pickable::IGNORE,
        ChildOf(parent),
    )).id()
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "simple_picking" => Demo::Simple,
        "mesh_picking" => Demo::Mesh,
        "custom_hit_data" => Demo::Custom,
        "debug_picking" => Demo::Debug,
        "mesh_ray_cast" => Demo::Mirrors,
        "3d_viewport_to_world" => Demo::Plane,
        "dragdrop_picking" => {
            board(commands, root);
            return true;
        }
        "draggable_slider" => {
            sliders(commands, root);
            return true;
        }
        "sprite_picking" | "2d_viewport_to_world" => {
            let sprites = id == "sprite_picking";
            commands.queue(move |world: &mut World| view_2d(world, root, sprites));
            return true;
        }
        _ => return false,
    };
    commands.entity(root).insert(demo);
    if demo == Demo::Debug {
        commands.entity(root).insert(Diagnostics::Normal)
            .observe(|click: On<PointerClick>, modes: Query<&Diagnostics>| {
                if matches!(modes.get(click.entity), Ok(Diagnostics::Normal | Diagnostics::Noisy)) {
                    debug!("Picking click: {:?}", *click);
                }
            })
            .observe(|motion: On<PointerMove>, modes: Query<&Diagnostics>| {
                if matches!(modes.get(motion.entity), Ok(Diagnostics::Noisy)) {
                    trace!("Picking move: {:?}", *motion);
                }
            });
    }
    if demo == Demo::Simple {
        let button = commands.spawn((
            panel(35., 17., 30., 10.), BackgroundColor(BLUE), ChildOf(root),
        )).observe(add_cube).id();
        label(commands, button, "+  Add cube");
    } else {
        let info = label(commands, root, "");
        commands.entity(info).insert((panel(3., 80., 94., 8.), Readout, ZIndex(5)));
    }
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err()
            || !world.contains_resource::<Assets<Mesh>>()
            || !world.contains_resource::<Assets<StandardMaterial>>()
        {
            return;
        }
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let cube = meshes.add(Cuboid::from_length(1.));
        let ball = meshes.add(Sphere::new(0.65).mesh().ico(2).unwrap());
        let torus = meshes.add(Torus::default());
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let hover = materials.add(GOLD);
        let mut surface = |name, mesh: Handle<Mesh>, color, point: Vec3, scale| {
            let normal = world.resource_mut::<Assets<StandardMaterial>>()
                .add(StandardMaterial { base_color: color, ..default() });
            world.spawn((
                Mesh3d(mesh), MeshMaterial3d(normal.clone()),
                Transform::from_translation(point).with_scale(scale),
                Surface { name, normal, hover: hover.clone(), selected: false },
                ChildOf(root),
            )).observe(highlight).observe(restore).observe(rotate).observe(select);
        };
        let center = Vec3::new(0., 1.2, 0.);
        match demo {
            Demo::Simple => surface("Cube", cube, BLUE, center, Vec3::ONE),
            Demo::Custom => surface("Sphere", ball, TEAL, center, Vec3::splat(1.9)),
            Demo::Plane => surface("Ground", cube, DARK, Vec3::new(0., -0.05, 0.), Vec3::new(12., 0.1, 12.)),
            Demo::Mesh | Demo::Debug => {
                surface("Cube", cube, BLUE, center - Vec3::X * 1.55, Vec3::ONE);
                surface("Sphere", ball, TEAL, center, Vec3::ONE);
                surface("Torus", torus, Color::srgb(0.85, 0.24, 0.45), center + Vec3::X * 1.55, Vec3::ONE);
            }
            Demo::Mirrors => {
                for sign in [-1., 1.] {
                    surface("Mirror", cube.clone(), DARK, center + Vec3::X * sign * 2., Vec3::new(0.1, 3., 3.));
                    surface("Mirror", cube.clone(), DARK, center + Vec3::Y * sign * 1.5, Vec3::new(4., 0.1, 3.));
                }
                surface("Mirror", cube, BLUE, center - Vec3::Z * 1.5, Vec3::new(4., 3., 0.1));
                surface("Sphere", ball, TEAL, center, Vec3::ONE);
            }
        }
        world.spawn((
            PointLight { intensity: 750_000., ..default() },
            Transform::from_xyz(-2., 4., 4.), ChildOf(root),
        ));
    });
    true
}

fn add_cube(
    click: On<PointerClick>,
    buttons: Query<&ChildOf>,
    cubes: Query<(&ChildOf, &Mesh3d, &Surface)>,
    mut commands: Commands,
) {
    let Ok(root) = buttons.get(click.entity) else { return };
    let mut matching = cubes.iter().filter(|(parent, ..)| parent.parent() == root.parent());
    let Some((_, mesh, skin)) = matching.next() else { return };
    let i = 1 + matching.count();
    let col = [0., -1., 1., -2., 2.][i % 5];
    commands.spawn((
        mesh.clone(), MeshMaterial3d(skin.normal.clone()),
        Surface { name: "Cube", normal: skin.normal.clone(), hover: skin.hover.clone(), selected: false },
        Transform::from_xyz(col * 1.15, 1.2 - (i / 5 % 3) as f32, -((i / 15) as f32)),
        ChildOf(root.parent()),
    )).observe(highlight).observe(restore).observe(rotate);
}

fn highlight(over: On<PointerOver>, mut surfaces: Query<(&Surface, &mut MeshMaterial3d<StandardMaterial>)>) {
    if let Ok((skin, mut material)) = surfaces.get_mut(over.entity) {
        material.0 = skin.hover.clone();
    }
}

fn restore(out: On<PointerOut>, mut surfaces: Query<(&Surface, &mut MeshMaterial3d<StandardMaterial>)>) {
    let Ok((skin, mut material)) = surfaces.get_mut(out.entity) else { return };
    if !skin.selected {
        material.0 = skin.normal.clone();
    }
}

fn select(click: On<PointerClick>, demos: Query<&Demo>, mut surfaces: Query<(&ChildOf, &mut Surface)>) {
    let Ok((parent, mut skin)) = surfaces.get_mut(click.entity) else { return };
    if matches!(demos.get(parent.parent()), Ok(Demo::Debug)) {
        skin.selected = !skin.selected;
    }
}

fn cycle_diagnostics(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut modes: Query<&mut Diagnostics>,
) {
    if blocked.is_some_and(|b| b.0) || !keys.is_some_and(|k| k.just_pressed(KeyCode::F3)) {
        return;
    }
    for mut mode in &mut modes {
        *mode = match *mode {
            Diagnostics::Normal => Diagnostics::Noisy,
            Diagnostics::Noisy => Diagnostics::Disabled,
            Diagnostics::Disabled => Diagnostics::Normal,
        };
    }
}

fn rotate(drag: On<PointerDrag>, mut shapes: Query<&mut Transform, With<Surface>>) {
    if let Ok(mut transform) = shapes.get_mut(drag.entity) {
        transform.rotate_y(drag.delta.x * 0.018);
        transform.rotate_x(drag.delta.y * 0.018);
    }
}

fn mesh_hits(
    roots: Query<(Entity, &Demo, &UiTargetCamera)>,
    cameras: Query<&Camera>,
    surfaces: Query<&ChildOf, With<Surface>>,
    rays: Res<RayMap>,
    mut cast: MeshRayCast,
    mut hits: MessageWriter<PointerHits>,
) {
    for (root, demo, target) in &roots {
        if matches!(demo, Demo::Plane | Demo::Mirrors) { continue; }
        let Ok(camera) = cameras.get(target.0) else { continue };
        let belongs = |e| surfaces.get(e).is_ok_and(|p| p.parent() == root);
        let settings = MeshRayCastSettings::default().with_filter(&belongs);
        for (id, ray) in rays.iter().filter(|(id, _)| id.camera == target.0) {
            if let Some((e, hit)) = cast.cast_ray(*ray, &settings).first() {
                let data = if *demo == Demo::Custom {
                    HitData::new_with_extra(target.0, hit.distance, Some(hit.point), Some(hit.normal), Triangle {
                        vertices: hit.triangle, index: hit.triangle_index, weights: hit.barycentric_coords,
                    })
                } else {
                    HitData::new(target.0, hit.distance, Some(hit.point), Some(hit.normal))
                };
                hits.write(PointerHits::new(id.pointer, vec![(*e, data)], camera.order as f32));
            }
        }
    }
}

fn show_hits(
    roots: Query<(Entity, &Demo, &UiTargetCamera, Option<&Diagnostics>)>,
    surfaces: Query<(&ChildOf, &Surface)>,
    mut labels: Query<(&ChildOf, &mut Text), With<Readout>>,
    pointers: Query<&PointerInteraction>,
    rays: Res<RayMap>,
    mut cast: MeshRayCast,
    mut gizmos: Gizmos,
    time: Option<Res<Time>>,
) {
    for (root, demo, target, mode) in &roots {
        let Some((_, mut text)) = labels.iter_mut().find(|(p, _)| p.parent() == root) else { continue };
        if mode == Some(&Diagnostics::Disabled) {
            if !text.0.is_empty() { text.0.clear(); }
            continue;
        }
        let mut info = String::new();
        if *demo == Demo::Mirrors {
            let filter = |e| surfaces.get(e).is_ok_and(|(p, _)| p.parent() == root);
            let settings = MeshRayCastSettings::default().with_filter(&filter);
            let mut trace = |mut ray: Ray3d, color| {
                let mut count = 0;
                for _ in 0..12 {
                    let Some((_, hit)) = cast.cast_ray(ray, &settings).first() else { break };
                    gizmos.line(ray.origin, hit.point, color);
                    gizmos.sphere(hit.point, 0.04, color);
                    let Ok(direction) = Dir3::new(ray.direction.reflect(hit.normal)) else { break };
                    ray = Ray3d::new(hit.point + direction * 0.001, direction);
                    count += 1;
                }
                count
            };
            let t = time.as_ref().map_or(0., |time| time.elapsed_secs());
            let direction = Dir3::new(Vec3::new(1., t.sin(), -0.12)).unwrap();
            trace(Ray3d::new(Vec3::new(0., 1.2, 1.), direction), GOLD);
            for (_, ray) in rays.iter().filter(|(id, _)| id.camera == target.0) {
                info = format!("Pointer ray: {} hits", trace(*ray, Color::WHITE));
            }
        } else if *demo == Demo::Plane {
            for (_, ray) in rays.iter().filter(|(id, _)| id.camera == target.0) {
                if let Some(point) = ray.plane_intersection_point(Vec3::ZERO, InfinitePlane3d::new(Dir3::Y)) {
                    gizmos.circle(Isometry3d::new(point + Vec3::Y * 0.01, Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)), 0.4, GOLD);
                    gizmos.arrow(point, point + Vec3::Y * 0.65, TEAL);
                    info = format!("Ground  x {:.2}   z {:.2}", point.x, point.z);
                }
            }
        } else {
            for (entity, hit) in pointers.iter().filter_map(PointerInteraction::get_nearest_hit) {
                let Ok((p, skin)) = surfaces.get(*entity) else { continue };
                if p.parent() != root { continue; }
                let (Some(point), Some(normal)) = (hit.position, hit.normal) else { continue };
                gizmos.arrow(point, point + normal * 0.65, Color::WHITE);
                info = format!("{}   depth {:.2}    hit ({:.2}, {:.2}, {:.2})", skin.name, hit.depth, point.x, point.y, point.z);
                if mode == Some(&Diagnostics::Noisy) {
                    info.push_str(&format!("    normal ({:.2}, {:.2}, {:.2})", normal.x, normal.y, normal.z));
                }
                if let Some(tri) = hit.extra_as::<Triangle>() {
                    if let Some([a,b,c]) = tri.vertices {
                        gizmos.linestrip([a,b,c,a], Color::WHITE);
                    }
                    let w = tri.weights;
                    info = format!("Triangle {}   barycentric ({:.2}, {:.2}, {:.2})", tri.index.unwrap_or_default(), w.x, w.y, w.z);
                }
            }
        }
        if let Some(mode) = mode {
            info = format!("F3: {mode:?}    {info}");
        }
        if text.0 != info { text.0 = info; }
    }
}

#[derive(Component)]
struct DragSource;

#[derive(Component)]
struct DropPreview;

#[derive(Component)]
struct Dropped;

fn board(commands: &mut Commands, root: Entity) {
    let source = commands.spawn((
        DragSource, BackgroundColor(BLUE), panel(5., 41., 22., 18.), ChildOf(root),
    )).id();
    label(commands, source, "Drag me");
    for left in [32., 65.] {
        let target = commands.spawn((
            BackgroundColor(DARK), panel(left, 25., 30., 50.), ChildOf(root),
        )).observe(place).id();
        label(commands, target, "Drop here");
        commands.spawn((
            DropPreview, circle(None), BackgroundColor(GOLD.with_alpha(0.5)),
            Pickable::IGNORE, ChildOf(target),
        ));
    }
}

fn circle(position: Option<Vec3>) -> impl Bundle {
    let mut node = Node {
        position_type: PositionType::Absolute,
        width: px(50),
        height: px(50),
        border_radius: BorderRadius::MAX,
        ..default()
    };
    position_circle(&mut node, position);
    (node, UiTransform::from_translation(Val2::percent(-50., -50.)))
}

fn position_circle(node: &mut Node, position: Option<Vec3>) {
    if let Some(hit) = position {
        node.display = Display::Flex;
        // UI hit positions are relative to the target's center.
        node.left = percent((hit.x + 0.5) * 100.);
        node.top = percent((hit.y + 0.5) * 100.);
    } else {
        node.display = Display::None;
    }
}

fn preview_drop(
    pointers: Res<PointerState>,
    mut sources: Query<(Entity, &mut BackgroundColor), With<DragSource>>,
    mut previews: Query<(&ChildOf, &mut Node), With<DropPreview>>,
) {
    let Ok((source, mut color)) = sources.single_mut() else { return };
    // Cancellation clears PointerState even when the source gets no DragEnd.
    let drag = pointers.pointer_buttons.values().find(|state| state.dragging.contains_key(&source));
    color.set_if_neq(BackgroundColor(if drag.is_some() { TEAL } else { BLUE }));
    for (target, mut node) in &mut previews {
        let position = drag
            .and_then(|state| state.dragging_over.get(&target.parent()))
            .and_then(|hit| hit.position);
        if position.is_some() || node.display != Display::None {
            position_circle(&mut node, position);
        }
    }
}

fn place(event: On<PointerDragDrop>, sources: Query<(), With<DragSource>>, mut commands: Commands) {
    // A hit bubbling from a placed circle isn't in the target's coordinate space.
    if event.original_event_target() != event.entity || !sources.contains(event.dropped) {
        return;
    }
    let Some(position) = event.hit.position else { return };
    commands.spawn((
        Dropped, circle(Some(position)), BackgroundColor(GOLD), ChildOf(event.entity),
        Pickable { should_block_lower: false, ..default() },
    )).observe(|click: On<PointerClick>, mut commands: Commands| {
        commands.entity(click.entity).despawn();
    });
}

#[derive(Component)]
struct Slider {
    capture: bool,
    value: f32,
    fill: Entity,
}

fn sliders(commands: &mut Commands, root: Entity) {
    for (capture, y) in [(true, 30.), (false, 56.)] {
        let track = commands.spawn((panel(13., y, 74., 10.), BackgroundColor(DARK), ChildOf(root))).id();
        let fill = commands.spawn((
            panel(0., 0., 50., 100.), BackgroundColor(BLUE), Pickable::IGNORE, ChildOf(track),
        )).id();
        label(commands, track, if capture { "Capture on" } else { "Capture off" });
        commands.entity(track).insert(Slider { capture, value: 50., fill })
            .observe(capture_slider).observe(slide).observe(release_slider);
        for i in 0..3 {
            let button = commands.spawn((
                panel(13. + 25. * i as f32, y + 11., 24., 10.), BackgroundColor(DARK), ChildOf(root),
            )).observe(|event: On<PointerOver>, mut colors: Query<&mut BackgroundColor>| {
                if let Ok(mut color) = colors.get_mut(event.entity) { color.0 = TEAL; }
            }).observe(|event: On<PointerOut>, mut colors: Query<&mut BackgroundColor>| {
                if let Ok(mut color) = colors.get_mut(event.entity) { color.0 = DARK; }
            }).id();
            label(commands, button, "Hover");
        }
    }
}

fn capture_slider(
    event: On<PointerDragStart>,
    sliders: Query<&Slider>,
    captures: Option<ResMut<PointerCaptureMap>>,
) {
    let Some(mut map) = captures else { return };
    if sliders.get(event.entity).is_ok_and(|s| s.capture) {
        map.capture(event.pointer.id, event.entity, event.hit.clone());
    }
}

fn release_slider(event: On<Remove<Slider>>, captures: Option<ResMut<PointerCaptureMap>>) {
    if let Some(mut map) = captures {
        map.0.retain(|_, (entity, _)| *entity != event.entity);
    }
}

fn slide(event: On<PointerDrag>, mut sliders: Query<(&mut Slider, &ComputedNode)>, mut nodes: Query<&mut Node>) {
    let Ok((mut slider, computed)) = sliders.get_mut(event.entity) else { return };
    let width = computed.size().x * computed.inverse_scale_factor();
    let Ok(mut fill) = nodes.get_mut(slider.fill) else { return };
    if width > 0. {
        slider.value = (slider.value + 100. * event.delta.x / width).clamp(0., 100.);
        fill.width = percent(slider.value);
    }
}

// Render into a viewport widget so the studio camera, the editor UI and the
// scene's render layers are not replaced when a 2D example is opened.
#[derive(Component)]
struct ProjectionView {
    camera: Entity,
    marker: Entity,
    label: Entity,
}

fn ring_image() -> Image {
    let mut pixels = Vec::with_capacity(128 * 128 * 4);
    for y in 0..128 {
        for x in 0..128 {
            let r = Vec2::new(x as f32 - 63.5, y as f32 - 63.5).length();
            pixels.extend([255, 255, 255, if (29.0..63.0).contains(&r) { 255 } else { 0 }]);
        }
    }
    Image::new(
        Extent3d { width: 128, height: 128, depth_or_array_layers: 1 },
        TextureDimension::D2, pixels, TextureFormat::Rgba8UnormSrgb, default(),
    )
}

fn view_2d(world: &mut World, root: Entity, sprites: bool) {
    if world.get_entity(root).is_err() { return; }
    let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else { return };
    let image = images.add(Image::new_target_texture(256, 256, TextureFormat::Bgra8UnormSrgb, None));
    let ring = images.add(ring_image());
    let layer = RenderLayers::layer(29);
    let camera = world.spawn((
        Camera2d, Camera { order: -1, clear_color: ClearColorConfig::Custom(DARK), ..default() },
        RenderTarget::Image(image.into()), layer.clone(), ChildOf(root),
    )).id();
    let mut commands = world.commands();
    let viewport = commands.spawn((
        panel(8., 23., 84., 60.), ViewportNode::new(camera), ChildOf(root),
    )).id();
    let mut spawn_ring = |position: Vec3, size, color| {
        commands.spawn((
            Sprite { image: ring.clone(), color, custom_size: Some(Vec2::splat(size)), ..default() },
            Transform::from_translation(position), layer.clone(), ChildOf(root),
        )).id()
    };
    if sprites {
        let rings = [
            spawn_ring(Vec3::new(-66., 15., 0.), 155., TEAL),
            spawn_ring(Vec3::new(66., 15., 1.), 155., GOLD),
            spawn_ring(Vec3::new(0., -20., 2.), 175., BLUE),
        ];
        for entity in rings { commands.entity(entity).observe(drag_ring); }
    } else {
        // A fixed world-space reference makes camera motion visible even with a stationary pointer.
        let origin = spawn_ring(Vec3::ZERO, 120., TEAL);
        let marker = spawn_ring(Vec3::ZERO, 24., GOLD);
        commands.entity(origin).insert(Pickable::IGNORE);
        commands.entity(marker).insert(Pickable::IGNORE);
        let info = label(&mut commands, root, "Move inside the viewport");
        commands.entity(info).insert(panel(5., 84., 90., 9.));
        commands.entity(viewport).insert(ProjectionView { camera, marker, label: info });
    }
}

fn drag_ring(event: On<PointerDrag>, mut rings: Query<&mut Transform, With<Sprite>>) {
    if let Ok(mut transform) = rings.get_mut(event.entity) {
        transform.translation += Vec3::new(event.delta.x, -event.delta.y, 0.);
    }
}

fn control_2d(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    time: Res<Time>,
    mut views: Query<(&ProjectionView, &ChildOf, &mut Node)>,
    panels: Query<&ComputedNode>,
    mut cameras: Query<(&mut Transform, &mut Projection), With<Camera2d>>,
) {
    use KeyCode::*;
    let Some(keys) = keys else { return };
    if blocked.is_some_and(|b| b.0) { return; }
    let dt = time.delta_secs();
    let axis = |positive, negative| {
        (i32::from(keys.pressed(positive)) - i32::from(keys.pressed(negative))) as f32
    };
    let pan = Vec2::new(axis(ArrowRight, ArrowLeft), axis(ArrowUp, ArrowDown));
    let zoom = i32::from(keys.any_pressed([Minus, Comma]))
        - i32::from(keys.any_pressed([Equal, Period]));
    let movement = Vec2::new(axis(KeyD, KeyA), axis(KeyS, KeyW));
    let resize = Vec2::new(axis(KeyL, KeyJ), axis(KeyK, KeyI));
    let speed = 600. * dt;
    for (view, parent, mut node) in &mut views {
        let Ok((mut transform, mut projection)) = cameras.get_mut(view.camera) else { continue };
        if pan != Vec2::ZERO {
            transform.translation += (pan * speed).extend(0.);
        }
        if zoom != 0 {
            if let Projection::Orthographic(ortho) = &mut *projection {
                ortho.scale = (ortho.scale * 4_f32.powf(zoom as f32 * dt)).clamp(0.01, 100.);
            }
        }
        if movement == Vec2::ZERO && resize == Vec2::ZERO { continue; }
        let Ok(panel) = panels.get(parent.parent()) else { continue };
        let bounds = panel.size();
        if bounds.min_element() <= 0. { continue; }
        // The widget replaces the upstream window viewport. Keep percentage layout
        // responsive to Studio resizes, and leave room for the header and readout.
        let (Val::Percent(x), Val::Percent(y), Val::Percent(w), Val::Percent(h)) =
            (node.left, node.top, node.width, node.height) else { continue };
        let min = Vec2::new(0., 18.);
        let max = Vec2::new(100., 84.);
        let step = 100. * speed / bounds;
        let size = Vec2::new(w, h);
        let pos = (Vec2::new(x, y) + movement * step).clamp(min, max - size);
        let remaining = max - pos;
        let size = (size + resize * step).clamp((2000. / bounds).min(remaining), remaining);
        node.left = percent(pos.x);
        node.top = percent(pos.y);
        node.width = percent(size.x);
        node.height = percent(size.y);
    }
}

fn project_2d(
    views: Query<(&ProjectionView, &PointerLocation)>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut sprites: Query<&mut Transform, With<Sprite>>,
    mut labels: Query<&mut Text>,
) {
    for (view, pointer) in &views {
        let Ok((camera, transform)) = cameras.get(view.camera) else { continue };
        let Some(cursor) = pointer.location.as_ref().map(|location| location.position) else { continue };
        let Ok(point) = camera.viewport_to_world_2d(transform, cursor) else { continue };
        let Ok(screen) = camera.world_to_viewport(transform, point.extend(0.)) else { continue };
        if let Ok(mut marker) = sprites.get_mut(view.marker) {
            marker.translation = point.extend(0.);
        }
        if let Ok(mut label) = labels.get_mut(view.label) {
            label.0 = format!("World ({:.1}, {:.1})   viewport ({:.1}, {:.1})", point.x, point.y, screen.x, screen.y);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{
        camera::{CameraPlugin, RenderTarget, RenderTargetInfo},
        picking::pointer::{Location, PointerAction, PointerId, PointerInput},
        ui::UiPlugin,
        window::{WindowPlugin, WindowRef},
    };

    fn drag_app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            TransformPlugin,
            bevy::input::InputPlugin,
            WindowPlugin::default(),
            ImagePlugin::default(),
            bevy::image::TextureAtlasPlugin,
            bevy::mesh::MeshPlugin,
            CameraPlugin,
            bevy::picking::DefaultPickingPlugins,
            bevy::text::TextPlugin,
            UiPlugin,
        ));
        plugin(&mut app);
        let world = app.world_mut();
        let window = world.query_filtered::<Entity, With<Window>>().single(world).unwrap();
        world.get_mut::<Window>(window).unwrap().resolution.set(1000., 600.);
        let mut camera = Camera::default();
        camera.computed.target_info = Some(RenderTargetInfo {
            physical_size: UVec2::new(1000, 600), scale_factor: 1.,
        });
        world.spawn((Camera2d, camera, RenderTarget::Window(WindowRef::Entity(window))));
        let root = world.spawn((panel(0., 0., 100., 100.), Pickable::IGNORE)).id();
        assert!(spawn("dragdrop_picking", root, &mut world.commands()));
        world.flush();
        let source = world.query_filtered::<Entity, With<DragSource>>().single(world).unwrap();
        app.update();
        app.update();
        (app, window, source)
    }

    fn input(app: &mut App, window: Entity, position: Vec2, action: PointerAction) {
        app.world_mut().write_message(PointerInput::new(
            PointerId::Mouse,
            Location { target: WindowRef::Entity(window).normalize(None).unwrap().into(), position },
            action,
        ));
        app.update();
    }

    fn begin_drag(app: &mut App, window: Entity) {
        let start = Vec2::new(160., 300.);
        input(app, window, start, PointerAction::Move { delta: start });
        input(app, window, start, PointerAction::Press(PointerButton::Primary));
        input(app, window, start + Vec2::X, PointerAction::Move { delta: Vec2::X });
    }

    fn preview(world: &mut World) -> Option<(Entity, Val, Val)> {
        let mut query = world.query_filtered::<(&ChildOf, &Node), With<DropPreview>>();
        let mut visible = query.iter(world).filter(|(_, node)| node.display != Display::None);
        let result = visible.next().map(|(target, node)| (target.parent(), node.left, node.top));
        assert!(visible.next().is_none(), "the previous target retained its preview");
        result
    }

    #[test]
    fn drag_across_both_targets_then_drop_and_click_to_remove() {
        let (mut app, window, source) = drag_app();
        begin_drag(&mut app, window);
        assert_eq!(app.world().get::<BackgroundColor>(source).unwrap().0, TEAL);
        let left = Vec2::new(395., 225.);
        input(&mut app, window, left, PointerAction::Move { delta: left - Vec2::new(161., 300.) });
        let (first, x, y) = preview(app.world_mut()).unwrap();
        assert_eq!((x, y), (percent(25.), percent(25.)));
        let right = Vec2::new(875., 375.);
        input(&mut app, window, right, PointerAction::Move { delta: right - left });
        let (second, x, y) = preview(app.world_mut()).unwrap();
        assert_ne!(first, second);
        assert_eq!((x, y), (percent(75.), percent(75.)));
        let end = Vec2::new(800., 300.);
        input(&mut app, window, end, PointerAction::Move { delta: end - right });
        assert_eq!(preview(app.world_mut()), Some((second, percent(50.), percent(50.))));
        input(&mut app, window, end, PointerAction::Release(PointerButton::Primary));
        let world = app.world_mut();
        assert_eq!(preview(world), None);
        assert_eq!(world.get::<BackgroundColor>(source).unwrap().0, BLUE);
        let (dot, target, node) = world.query_filtered::<(Entity, &ChildOf, &Node), With<Dropped>>()
            .single(world).unwrap();
        assert_eq!(target.parent(), second);
        assert_eq!((node.left, node.top), (percent(50.), percent(50.)));
        input(&mut app, window, end, PointerAction::Press(PointerButton::Primary));
        input(&mut app, window, end, PointerAction::Release(PointerButton::Primary));
        assert!(app.world().get_entity(dot).is_err());
    }

    #[test]
    fn cancelled_drag_clears_preview_and_highlight_without_placing() {
        let (mut app, window, source) = drag_app();
        begin_drag(&mut app, window);
        let target = Vec2::new(470., 300.);
        input(&mut app, window, target, PointerAction::Move { delta: Vec2::new(309., 0.) });
        assert!(preview(app.world_mut()).is_some());
        input(&mut app, window, target, PointerAction::Cancel);
        let world = app.world_mut();
        assert_eq!(preview(world), None);
        assert_eq!(world.get::<BackgroundColor>(source).unwrap().0, BLUE);
        assert_eq!(world.query::<&Dropped>().iter(world).count(), 0);
    }

    #[test]
    fn leaving_both_targets_before_release_discards_the_preview() {
        let (mut app, window, source) = drag_app();
        begin_drag(&mut app, window);
        let target = Vec2::new(470., 300.);
        input(&mut app, window, target, PointerAction::Move { delta: Vec2::new(309., 0.) });
        assert!(preview(app.world_mut()).is_some());
        let outside = Vec2::new(470., 100.);
        input(&mut app, window, outside, PointerAction::Move { delta: outside - target });
        assert_eq!(preview(app.world_mut()), None);
        assert_eq!(app.world().get::<BackgroundColor>(source).unwrap().0, TEAL);
        input(&mut app, window, outside, PointerAction::Release(PointerButton::Primary));
        let world = app.world_mut();
        assert_eq!(world.get::<BackgroundColor>(source).unwrap().0, BLUE);
        assert_eq!(world.query::<&Dropped>().iter(world).count(), 0);
    }

    #[test]
    fn ring_hit_mask_has_an_open_center() {
        let pixels = ring_image().data.unwrap();
        let alpha = |x: usize| pixels[4 * (64 * 128 + x) + 3];
        assert_eq!((alpha(0), alpha(16), alpha(64)), (0, 255, 0));
    }

    #[test]
    fn f3_cycles_only_debug_picking_and_resets_on_reopen() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>().add_systems(Update, cycle_diagnostics);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        let other = world.spawn_empty().id();
        spawn("debug_picking", root, &mut world.commands());
        spawn("mesh_picking", other, &mut world.commands());
        world.flush();
        world.insert_resource(ControlsBlocked(true));
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::F3);
        app.update();
        assert_eq!(app.world().get::<Diagnostics>(root), Some(&Diagnostics::Normal));
        app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
        for expected in [Diagnostics::Noisy, Diagnostics::Disabled, Diagnostics::Normal, Diagnostics::Noisy] {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(KeyCode::F3);
            app.update();
            assert_eq!(app.world().get::<Diagnostics>(root), Some(&expected));
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().clear();
            app.update();
            assert_eq!(app.world().get::<Diagnostics>(root), Some(&expected));
        }
        let world = app.world_mut();
        assert!(world.get::<Diagnostics>(other).is_none());
        world.despawn(root);
        let reopened = world.spawn_empty().id();
        spawn("debug_picking", reopened, &mut world.commands());
        world.flush();
        assert_eq!(world.get::<Diagnostics>(reopened), Some(&Diagnostics::Normal));
    }

    #[test]
    fn viewport_controls_are_local_blockable_and_bounded() {
        use KeyCode::*;
        use bevy::prelude::App;
        let mut app = App::new();
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_millis(100));
        app.insert_resource(time)
            .init_resource::<bevy::picking::pointer::PointerMap>()
            .init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(ControlsBlocked(true))
            .add_systems(Update, control_2d);
        let world = app.world_mut();
        let root = world.spawn((
            Node::default(),
            ComputedNode { size: Vec2::splat(1000.), ..default() },
        )).id();
        let other = world.spawn(Camera2d).id();
        spawn("2d_viewport_to_world", root, &mut world.commands());
        world.flush();
        let (viewport, view) = world.query::<(Entity, &ProjectionView)>().single(world).unwrap();
        let camera = view.camera;
        let state = |app: &App, entity| {
            let world = app.world();
            let Projection::Orthographic(ortho) = world.get::<Projection>(entity).unwrap() else { panic!() };
            (world.get::<Transform>(entity).unwrap().translation, ortho.scale)
        };
        let step = |app: &mut App, pressed: &[KeyCode]| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            for key in pressed { keys.press(*key); }
            app.update();
        };
        let input = [ArrowRight, ArrowUp, Equal, KeyD, KeyJ];
        step(&mut app, &input);
        assert_eq!(state(&app, camera), (Vec3::ZERO, 1.));
        assert_eq!(app.world().get::<Node>(viewport).unwrap().left, percent(8.));
        app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
        step(&mut app, &input);
        let (position, scale) = state(&app, camera);
        assert_eq!(position, Vec3::new(60., 60., 0.));
        assert!((scale - 0.25_f32.powf(0.1)).abs() < 1e-6);
        let node = app.world().get::<Node>(viewport).unwrap();
        assert_eq!(node.left, percent(14.));
        assert_eq!(node.width, percent(78.));
        step(&mut app, &[ArrowLeft, ArrowDown, Minus, KeyW, KeyA, KeyL, KeyK]);
        let (position, scale) = state(&app, camera);
        assert_eq!(position, Vec3::ZERO);
        assert!((scale - 1.).abs() < 1e-6);
        let node = app.world().get::<Node>(viewport).unwrap();
        // Reset returns to the original projection viewport, not the 3D one.
        assert_eq!(node.left, percent(8.));
        assert_eq!(node.width, percent(84.));
        assert_eq!(node.top, percent(18.));
        assert_eq!(node.height, percent(66.));
        step(&mut app, &[Comma]);
        assert!(state(&app, camera).1 > 1.);
        step(&mut app, &[Period]);
        assert!((state(&app, camera).1 - 1.).abs() < 1e-6);
        app.world_mut().despawn(root);
        step(&mut app, &input);
        assert!(app.world().get_entity(camera).is_err());
        assert_eq!(state(&app, other), (Vec3::ZERO, 1.));
    }

    #[test]
    fn headless_spawn_and_recursive_cleanup() {
        let mut app = App::new();
        app.init_resource::<bevy::picking::pointer::PointerMap>();
        plugin(&mut app);
        app.update();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>();
        for (id, surfaces) in [
            ("mesh_picking", 3), ("simple_picking", 1), ("custom_hit_data", 1),
            ("debug_picking", 3), ("mesh_ray_cast", 6), ("3d_viewport_to_world", 1),
            ("2d_viewport_to_world", 0), ("sprite_picking", 0), ("dragdrop_picking", 0),
            ("draggable_slider", 0),
        ] {
            let world = app.world_mut();
            let root = world.spawn((Node::default(), Transform::default())).id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            assert!(world.get::<Children>(root).is_some(), "{id}");
            assert_eq!(world.query::<&Surface>().iter(world).count(), surfaces, "{id}");
            world.despawn(root);
            world.flush();
            assert_eq!(world.query::<&ChildOf>().iter(world).count(), 0, "{id}");
        }
    }
}
