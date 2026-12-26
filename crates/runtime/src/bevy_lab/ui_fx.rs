//! UI textures, custom materials and camera-backed surfaces. Generate the small
//! pixel-art sheets locally so playback doesn't depend on the examples' assets.
use bevy::{
    asset::uuid_handle,
    camera::{visibility::RenderLayers, RenderTarget},
    image::ImageSampler,
    picking::hover::Hovered,
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat},
    shader::{Shader, ShaderRef},
    ui::{
        widget::{NodeImageMode, ViewportNode},
        Pressed,
    },
    ui_widgets::Button,
};

use crate::bevy_controls::ControlsBlocked;

pub(super) fn plugin(app: &mut App) {
    if app.world().contains_resource::<AssetServer>() {
        app.add_plugins(UiMaterialPlugin::<Gauge>::default());
    }
    app.add_systems(Update, (advance, style_buttons, animate, swap_targets));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    match id {
        "ui_texture_atlas" => commands.queue(move |world: &mut World| sheet(world, root, Sheet::Sprite)),
        "ui_texture_slice" => commands.queue(move |world: &mut World| sheet(world, root, Sheet::Button)),
        "ui_texture_slice_flip_and_tile" => {
            commands.queue(move |world: &mut World| sheet(world, root, Sheet::Flip))
        }
        "ui_texture_atlas_slice" => {
            commands.queue(move |world: &mut World| sheet(world, root, Sheet::Atlas))
        }
        "ui_material" => commands.queue(move |world: &mut World| gauge(world, root)),
        "ui_target_camera" => commands.queue(move |world: &mut World| split(world, root)),
        "render_ui_to_texture" => commands.queue(move |world: &mut World| cube(world, root)),
        _ => return false,
    }
    true
}

fn panel(left: f32, top: f32, width: f32, height: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: percent(left),
        top: percent(top),
        width: percent(width),
        height: percent(height),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    }
}

fn label(world: &mut World, parent: Entity, text: &str, size: f32) {
    world.spawn((
        Text::new(text),
        TextFont::from_font_size(size),
        Pickable::IGNORE,
        ChildOf(parent),
    ));
}

#[derive(Clone, Copy, PartialEq)]
enum Sheet {
    Sprite,
    Button,
    Flip,
    Atlas,
}

const TILE: u32 = 32;
const FRAMES: usize = 7;

fn pixels(mode: Sheet, count: u32) -> Image {
    let width = TILE * count;
    let mut data = Vec::with_capacity((width * TILE * 4) as usize);
    for y in 0..TILE {
        for column in 0..width {
            let (x, frame) = (column % TILE, column / TILE);
            let color = if mode == Sheet::Sprite {
                // A little jelly with a bouncing silhouette and blinking eyes.
                let dy = y as i32 - [18, 15, 12, 11, 12, 15, 18][frame as usize];
                let dx = x as i32 - 16;
                if dx * dx + dy * dy > 110 {
                    [0, 0, 0, 0]
                } else if (dx.abs() == 4 && (-2..=0).contains(&dy) && frame != 6)
                    || (dy == 3 && dx.abs() <= 2)
                {
                    [17, 24, 57, 255]
                } else if dy > 5 {
                    [17, 158, 197, 255]
                } else {
                    [83, 240, 213, 255]
                }
            } else {
                let edge = x.min(y).min(31 - x).min(31 - y);
                if x < 7 && y < 7 {
                    [255, 196, 72, 255]
                } else if edge < 2 {
                    [110, 207, 249, 255]
                } else if edge < 7 && (x + y) % 8 < 3 {
                    [127, 111, 226, 255]
                } else {
                    [[30, 53, 103, 255], [38, 95, 85, 255], [117, 45, 99, 255]][frame as usize]
                }
            };
            data.extend(color);
        }
    }
    let mut image = Image::new(
        Extent3d { width, height: TILE, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

#[derive(Component)]
struct Frame;

#[derive(Component)]
struct SliceButton;

fn sheet(world: &mut World, root: Entity, mode: Sheet) {
    if world.get_entity(root).is_err() {
        return;
    }
    let count = match mode {
        Sheet::Sprite => FRAMES as u32,
        Sheet::Atlas => 3,
        _ => 1,
    };
    let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else { return };
    let image = images.add(pixels(mode, count));
    let layout = if count > 1 {
        let Some(mut layouts) = world.get_resource_mut::<Assets<TextureAtlasLayout>>() else { return };
        Some(layouts.add(TextureAtlasLayout::from_grid(UVec2::splat(TILE), count, 1, None, None)))
    } else {
        None
    };
    if mode == Sheet::Sprite {
        let panel = world.spawn((panel(10., 24., 80., 54.), ChildOf(root))).id();
        world.spawn((
            Node { height: percent(100), aspect_ratio: Some(1.), ..default() },
            ImageNode::from_atlas_image(image, TextureAtlas::from(layout.unwrap())),
            Frame,
            ChildOf(panel),
        )).observe(|click: On<PointerClick>, mut sprites: Query<&mut ImageNode, With<Frame>>| {
            if let Ok(mut sprite) = sprites.get_mut(click.entity) {
                next_frame(&mut sprite);
            }
        });
        return;
    }
    let flip = mode == Sheet::Flip;
    for i in 0..if flip { 8 } else { 3 } {
        let tiled = flip && i >= 4;
        let scale = if tiled {
            SliceScaleMode::Tile { stretch_value: 1. }
        } else {
            SliceScaleMode::Stretch
        };
        let node = if flip {
            panel(5. + 23. * (i % 4) as f32, if tiled { 53. } else { 24. }, 21., 21.)
        } else {
            let width = 28. + i as f32 * 15.;
            panel(50. - width / 2., 22. + 19. * i as f32, width, 14.)
        };
        let button = world.spawn((
            node,
            ImageNode {
                image: image.clone(),
                texture_atlas: layout.clone().map(|layout| TextureAtlas { layout, index: i }),
                flip_x: flip && i & 1 != 0,
                flip_y: flip && i & 2 != 0,
                image_mode: NodeImageMode::Sliced(TextureSlicer {
                    border: BorderRect::all(8.),
                    center_scale_mode: scale,
                    sides_scale_mode: scale,
                    max_corner_scale: 2.,
                }),
                ..default()
            },
            ChildOf(root),
        )).id();
        if flip {
            let axes = ["–", "X", "Y", "XY"][i % 4];
            let scale = if tiled { "Tile" } else { "Stretch" };
            label(world, button, &format!("{scale} {axes}"), 16.);
        } else {
            world.entity_mut(button).insert((Button, Hovered::default(), SliceButton));
            label(world, button, "Button", 19.);
        }
    }
}

fn next_frame(sprite: &mut ImageNode) {
    if let Some(atlas) = &mut sprite.texture_atlas {
        atlas.index = (atlas.index + 1) % FRAMES;
    }
}

fn space(keys: Option<Res<ButtonInput<KeyCode>>>, blocked: Option<Res<ControlsBlocked>>) -> bool {
    !blocked.is_some_and(|b| b.0) && keys.is_some_and(|k| k.just_pressed(KeyCode::Space))
}

fn advance(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut sprites: Query<&mut ImageNode, With<Frame>>,
) {
    if space(keys, blocked) {
        for mut sprite in &mut sprites {
            next_frame(&mut sprite);
        }
    }
}

fn style_buttons(
    mut buttons: Query<(&Hovered, Has<Pressed>, &mut ImageNode, &Children), With<SliceButton>>,
    mut labels: Query<&mut Text>,
) {
    for (hovered, pressed, mut image, children) in &mut buttons {
        let (text, tint) = match (hovered.get(), pressed) {
            (false, false) => ("Button", Color::WHITE),
            (true, false) => ("Hover", Color::srgb(1., 0.8, 0.45)),
            (_, true) => ("Press", Color::srgb(1., 0.55, 0.25)),
        };
        if image.color == tint {
            continue;
        }
        image.color = tint;
        if let Ok(mut label) = labels.get_mut(children[0]) {
            **label = text.to_owned();
        }
    }
}

const SHADER: Handle<Shader> = uuid_handle!("f32238ec-975f-4e85-b664-b410826e6da1");

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
struct Gauge {
    #[uniform(0)]
    color_fill: Vec4,
}

impl UiMaterial for Gauge {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }
}

const FRAGMENT: &str = r#"
@group(1) @binding(0) var<uniform> color_fill: vec4<f32>;
@fragment
fn fragment(@location(0) uv: vec2<f32>, @location(1) borders: vec4<f32>,
            @location(2) radii_x: vec4<f32>, @location(3) radii_y: vec4<f32>,
            @location(4) @interpolate(flat) size: vec2<f32>) -> @location(0) vec4<f32> {
    let edge = min(uv, 1.0 - uv) * size;
    let tint = color_fill.rgb;
    if min(edge.x, edge.y) < 6.0 {
        return vec4<f32>(mix(tint, vec3<f32>(1.0), 0.5), 1.0);
    }
    let fill = tint * (0.45 + 0.55 * (1.0 - uv.y));
    return vec4<f32>(select(vec3<f32>(0.025, 0.045, 0.09), fill, uv.x < color_fill.a), 1.0);
}
"#;

fn gauge(world: &mut World, root: Entity) {
    if world.get_entity(root).is_err() {
        return;
    }
    let Some(mut shaders) = world.get_resource_mut::<Assets<Shader>>() else { return };
    if !shaders.contains(SHADER.id()) {
        shaders.insert(SHADER.id(), Shader::from_wgsl(FRAGMENT, "lab_gauge.wgsl")).unwrap();
    }
    let Some(mut materials) = world.get_resource_mut::<Assets<Gauge>>() else { return };
    let material = materials.add(Gauge { color_fill: Vec4::ONE });
    world.spawn((panel(18., 40., 64., 20.), MaterialNode(material), ChildOf(root)));
}

fn animate(
    time: Option<Res<Time>>,
    materials: Option<ResMut<Assets<Gauge>>>,
    gauges: Query<&MaterialNode<Gauge>>,
    mut bars: Query<&mut Node, With<LiveBar>>,
) {
    let Some(time) = time else { return };
    let t = time.elapsed_secs();
    for mut node in &mut bars {
        node.width = percent(42. + 34. * (t * 2.).sin());
    }
    let Some(mut materials) = materials else { return };
    for handle in &gauges {
        if let Some(mut gauge) = materials.get_mut(handle) {
            let mut fill = Color::hsl(t * 60. % 360., 0.85, 0.55).to_linear().to_vec4();
            fill.w = (t % 4. - 2.).abs() / 2.;
            gauge.color_fill = fill;
        }
    }
}

// UiTargetCamera is only read on hierarchy roots. Own these separate UI trees
// via a linked relationship on the lab's child camera, not another ChildOf.
#[derive(Component)]
#[relationship(relationship_target = Canvases)]
struct CanvasOf(Entity);

#[derive(Component)]
#[relationship_target(relationship = CanvasOf, linked_spawn)]
struct Canvases(Vec<Entity>);

#[derive(Component)]
struct Pair(Entity, Entity);

fn target(world: &mut World, root: Entity, order: isize, color: Color, camera: impl Bundle) -> (Entity, Handle<Image>) {
    let image = world.resource_mut::<Assets<Image>>().add(Image::new_target_texture(
        512, 512, TextureFormat::Bgra8UnormSrgb, None,
    ));
    let camera = world.spawn((
        camera,
        Camera { order, clear_color: ClearColorConfig::Custom(color), ..default() },
        RenderTarget::Image(image.clone().into()),
        RenderLayers::none(),
        ChildOf(root),
    )).id();
    (camera, image)
}

fn split(world: &mut World, root: Entity) {
    if world.get_entity(root).is_err() || !world.contains_resource::<Assets<Image>>() {
        return;
    }
    let (left, _) = target(world, root, -2, Color::srgb(0.35, 0.08, 0.17), Camera2d);
    let (right, _) = target(world, root, -1, Color::srgb(0.04, 0.13, 0.36), Camera2d);
    for (camera, x, text, color) in [
        (left, 5., "UI A", Color::srgb(0.88, 0.21, 0.31)),
        (right, 51., "UI B", Color::srgb(0.14, 0.45, 0.94)),
    ] {
        world.spawn((panel(x, 24., 44., 52.), ViewportNode::new(camera), ChildOf(root)));
        let canvas = world.spawn((
            panel(15., 25., 70., 50.),
            BackgroundColor(color),
            UiTargetCamera(camera),
            Pair(left, right),
            CanvasOf(camera),
        )).id();
        label(world, canvas, text, 34.);
    }
}

fn swap_targets(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut targets: Query<(&Pair, &mut UiTargetCamera)>,
) {
    if space(keys, blocked) {
        for (pair, mut camera) in &mut targets {
            camera.0 = if camera.0 == pair.0 { pair.1 } else { pair.0 };
        }
    }
}

fn cube(world: &mut World, root: Entity) {
    if world.get_entity(root).is_err()
        || !world.contains_resource::<Assets<Image>>()
        || !world.contains_resource::<Assets<Mesh>>()
        || !world.contains_resource::<Assets<StandardMaterial>>()
    {
        return;
    }
    let (camera, texture) = target(world, root, -2, Color::srgb(0.07, 0.12, 0.26), Camera2d);
    let canvas = world.spawn((
        panel(0., 0., 100., 100.),
        UiTargetCamera(camera),
        CanvasOf(camera),
    )).id();
    label(world, canvas, "Live UI", 86.);
    world.spawn((
        panel(12., 68., 76., 9.),
        BackgroundColor(Color::srgb(0.25, 0.86, 0.82)),
        ChildOf(canvas),
        LiveBar,
    ));

    let (view, _) = target(world, root, -1, Color::srgb(0.025, 0.04, 0.085), Camera3d::default());
    let layer = RenderLayers::layer(28);
    world.entity_mut(view).insert((
        Transform::from_xyz(0., 0., 5.).looking_at(Vec3::ZERO, Vec3::Y),
        layer.clone(),
    ));
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::from_size(Vec3::splat(2.)));
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color_texture: Some(texture),
        unlit: true,
        ..default()
    });
    let object = world.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, 0.35, -0.55, 0.)),
        layer,
        ChildOf(root),
    )).id();
    world.spawn((panel(10., 20., 80., 62.), ViewportNode::new(view), ChildOf(root)))
        .observe(move |drag: On<PointerDrag>, mut objects: Query<&mut Transform>| {
            if let Ok(mut object) = objects.get_mut(object) {
                object.rotate_y(drag.delta.x * 0.012);
                object.rotate_x(drag.delta.y * 0.012);
            }
        });
}

#[derive(Component)]
struct LiveBar;

#[cfg(test)]
mod tests {
    use super::*;

    fn lab(id: &str) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<bevy::picking::pointer::PointerMap>();
        plugin(&mut app);
        let world = app.world_mut();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<TextureAtlasLayout>>();
        world.init_resource::<Assets<Shader>>();
        world.init_resource::<Assets<Gauge>>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<ButtonInput<KeyCode>>();
        let root = world.spawn((Node::default(), Transform::default())).id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        (app, root)
    }

    #[test]
    fn camera_switch_and_linked_canvases_are_scoped_to_the_lab() {
        for id in ["ui_target_camera", "render_ui_to_texture"] {
            let (mut app, root) = lab(id);
            let world = app.world_mut();
            let mut targets = world.query::<(Entity, &UiTargetCamera)>();
            let initial: Vec<_> = targets.iter(world).map(|(e, t)| (e, t.0)).collect();
            assert_eq!(initial.len(), if id == "ui_target_camera" { 2 } else { 1 });
            world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Space);
            app.update();
            let world = app.world_mut();
            for &(canvas, camera) in &initial {
                assert_eq!(world.get::<ChildOf>(camera).unwrap().parent(), root);
                assert_eq!(
                    world.get::<UiTargetCamera>(canvas).unwrap().0 != camera,
                    id == "ui_target_camera"
                );
            }
            world.despawn(root);
            world.flush();
            assert_eq!(targets.iter(world).count(), 0);
            assert_eq!(world.query::<&Camera>().iter(world).count(), 0);
            assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 0);
        }
    }

    #[test]
    fn sprite_wraps_and_atlas_slices_reference_different_cells() {
        let (mut app, _) = lab("ui_texture_atlas");
        let world = app.world_mut();
        let mut images = world.query::<&mut ImageNode>();
        let mut sprite = images.single_mut(world).unwrap();
        for frame in 1..=FRAMES {
            next_frame(&mut sprite);
            assert_eq!(sprite.texture_atlas.as_ref().unwrap().index, frame % FRAMES);
        }

        for (id, count) in [
            ("ui_texture_slice", 3),
            ("ui_texture_atlas_slice", 3),
            ("ui_texture_slice_flip_and_tile", 8),
        ] {
            let (mut app, _) = lab(id);
            let world = app.world_mut();
            let mut images = world.query::<&ImageNode>();
            assert_eq!(images.iter(world).count(), count);
            let mut indices = Vec::new();
            for image in images.iter(world) {
                assert!(matches!(image.image_mode, NodeImageMode::Sliced(_)));
                if let Some(atlas) = &image.texture_atlas {
                    indices.push(atlas.index);
                }
            }
            indices.sort_unstable();
            if id == "ui_texture_atlas_slice" {
                assert_eq!(indices, [0, 1, 2]);
            } else {
                assert!(indices.is_empty());
            }
        }
    }

    #[test]
    fn material_node_uses_embedded_shader_and_animated_uniform() {
        let (mut app, _) = lab("ui_material");
        app.init_resource::<Time>();
        app.update();
        let world = app.world_mut();
        assert!(world.resource::<Assets<Shader>>().contains(SHADER.id()));
        let mut gauges = world.query::<&MaterialNode<Gauge>>();
        let node = gauges.single(world).unwrap();
        let gauge = world.resource::<Assets<Gauge>>().get(node).unwrap();
        assert_ne!(gauge.color_fill, Vec4::ONE);
    }
}
