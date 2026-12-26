//! Exercise the real optional GhostNode hierarchy without enabling it in the player.
use bevy::{
    camera::{CameraPlugin, RenderTargetInfo},
    image::TextureAtlasPlugin,
    input::InputPlugin,
    input_focus::{InputDispatchPlugin, InputFocus, InputFocusPlugin},
    mesh::MeshPlugin,
    picking::{
        pointer::{Location, PointerAction, PointerId, PointerInput},
        DefaultPickingPlugins,
    },
    prelude::*,
    text::TextPlugin,
    ui::UiPlugin,
    window::{PrimaryWindow, WindowPlugin},
};
use bevy_ui::experimental::GhostNode;

#[test]
fn layout_and_focus() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        WindowPlugin::default(),
        AssetPlugin::default(),
        InputPlugin,
        InputDispatchPlugin,
        InputFocusPlugin,
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        CameraPlugin,
        TextPlugin,
        UiPlugin,
        DefaultPickingPlugins,
    ));
    let world = app.world_mut();
    let window = world.query_filtered::<Entity, With<PrimaryWindow>>().single(world).unwrap();
    let target = bevy::camera::RenderTarget::default().normalize(Some(window)).unwrap();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(960, 640),
        scale_factor: 1.,
    });
    world.spawn((camera, Camera2d));
    let root = world.spawn(Node {
        width: px(300.), height: px(60.), column_gap: px(10.), ..default()
    }).id();
    let outer = world.spawn((GhostNode, ChildOf(root))).id();
    let inner = world.spawn((GhostNode, ChildOf(outer))).id();
    let buttons = [inner, outer, root].map(|parent| {
        world.spawn((
            Node { width: px(90.), height: px(60.), ..default() },
            BackgroundColor(Color::WHITE),
            ChildOf(parent),
        )).observe(|event: On<PointerClick>, mut focus: ResMut<InputFocus>| {
            focus.set(event.entity, bevy::input_focus::FocusCause::Pressed);
        }).id()
    });
    for _ in 0..3 {
        app.update();
    }
    for (i, button) in buttons.into_iter().enumerate() {
        let center = Vec2::new(45. + i as f32 * 100., 30.);
        let transform = app.world().get::<UiGlobalTransform>(button).unwrap();
        assert_eq!(transform.affine().translation, center);
        for action in [
            PointerAction::Move { delta: Vec2::ZERO },
            PointerAction::Press(PointerButton::Primary),
            PointerAction::Release(PointerButton::Primary),
        ] {
            app.world_mut().write_message(PointerInput {
                pointer_id: PointerId::Mouse,
                location: Location { target: target.clone(), position: center },
                action,
            });
            app.update();
        }
        assert_eq!(app.world().resource::<InputFocus>().get(), Some(button));
    }
    for ghost in [outer, inner] {
        assert!(app.world().get::<ComputedNode>(ghost).is_none());
    }
}
