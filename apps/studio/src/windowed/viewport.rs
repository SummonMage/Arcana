//! Scene markers and camera navigation. Studio IDs remain the source of truth.

use std::collections::HashMap;

use arcana_project::{
    ContentModel, PlayerController, PlayerCustomization, PlayerVisual, SkyEnvironment,
    WalkablePlatform,
};
use arcana_runtime::player_visual::spawn_player_visual;
use arcana_runtime::scene::{parse_transform, BoxMesh};
use arcana_runtime::walking::WalkingCameraMouse;
use arcana_studio::input::camera::{
    resolve_spawn_follow, FollowCandidate, SceneCamera, SceneCameraEntity, SceneCameraInput,
    SpawnCameraAction, SpawnFollow,
};
use arcana_studio::input::{InputEvent, InputRouter};
use bevy::camera::Viewport;
use bevy::window::PrimaryWindow;

use super::viewport_navigation::{self as navigation, Command, Modifiers, Navigation};
use super::*;
use bevy::{ecs::system::SystemParam, ui::RelativeCursorPosition};

/// A viewport UI surface that consumes pointer input even where it has no buttons.
#[derive(Component)]
pub(super) struct PointerOverlay;

#[derive(SystemParam)]
pub(super) struct PointerOverlays<'w, 's> {
    surfaces: Query<
        'w,
        's,
        (
            &'static RelativeCursorPosition,
            &'static Visibility,
            &'static InheritedVisibility,
        ),
        With<PointerOverlay>,
    >,
}

impl PointerOverlays<'_, '_> {
    pub(super) fn mouse_over(&self) -> bool {
        self.surfaces.iter().any(|(cursor, visible, inherited)| {
            *visible != Visibility::Hidden && inherited.get() && cursor.cursor_over()
        })
    }
}

const MARKER_SIZE: f32 = 0.8;

#[derive(Component)]
pub(super) struct SceneMarker;

#[derive(Component)]
pub(super) struct SpawnMarker {
    pose: Transform,
    active: bool,
}

#[derive(Resource)]
pub(super) struct Markers {
    mesh: Handle<Mesh>,
    default_material: Handle<StandardMaterial>,
    selected_material: Handle<StandardMaterial>,
    platform_material: Handle<StandardMaterial>,
    selected_platform_material: Handle<StandardMaterial>,
    player_material: Handle<StandardMaterial>,
    selected_player_material: Handle<StandardMaterial>,
    preview_player: Entity,
    entities: HashMap<EntityId, Entity>,
    revision: Option<u64>,
    selected: Option<EntityId>,
}

pub(super) fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    session: Res<StudioSession>,
    mut camera: ResMut<SceneCamera>,
    style: Res<chat::Style>,
    mut nav: ResMut<Navigation>,
) {
    let (base, selected, _) = style.scene_colors();
    let mesh = meshes.add(Cuboid::from_size(Vec3::ONE));
    let player_material = materials.add(Color::srgb(1.0, 0.41, 0.13));
    let preview_player = commands
        .spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(player_material.clone()),
            Transform::default(),
            Visibility::Hidden,
        ))
        .id();
    commands.insert_resource(Markers {
        mesh,
        default_material: materials.add(base),
        selected_material: materials.add(selected),
        platform_material: materials.add(Color::srgb(0.27, 0.34, 0.42)),
        selected_platform_material: materials.add(Color::srgb(0.34, 0.53, 0.67)),
        player_material,
        selected_player_material: materials.add(Color::srgb(1.0, 0.68, 0.22)),
        preview_player,
        entities: HashMap::new(),
        revision: None,
        selected: None,
    });
    let (min, max) = scene_bounds(&session).unwrap_or_default();
    let center = (min + max) * 0.5;
    let distance = ((max - min).length() * 0.5).max(2.0) * 3.0;
    let offset = Vec3::new(0.8, 0.65, 1.0).normalize() * distance;
    camera.frame_at((center + offset).to_array(), center.to_array());
    nav.set_frame(camera.pose(), center);
}

fn scene_bounds(session: &StudioSession) -> Option<(Vec3, Vec3)> {
    let mut bounds: Option<(Vec3, Vec3)> = None;
    for entity in session
        .scene()
        .into_iter()
        .flat_map(|scene| &scene.entities)
        .filter(|entity| has_viewport_geometry(entity))
    {
        let pose = marker_pose(entity);
        let half = marker_half_extents(&pose);
        let (low, high) = (pose.translation - half, pose.translation + half);
        bounds = Some(bounds.map_or((low, high), |(min, max)| (min.min(low), max.max(high))));
    }
    bounds
}

pub(super) fn resize(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<
        (&mut Camera, Has<model_preview::PreviewCamera>),
        Or<(With<SceneCameraEntity>, With<model_preview::PreviewCamera>)>,
    >,
    layout: Res<DockLayout>,
    editor: Res<Editor>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let width = window.physical_width();
    let height = window.physical_height();
    let physical = |logical: f32| (logical * window.scale_factor()).round() as u32;
    let top = physical(TITLE_HEIGHT);
    for (mut camera, modeling) in &mut cameras {
        let (left, right) = layout.widths(window.width(), modeling).viewport_edges();
        let left = physical(left);
        let size = UVec2::new(
            width.saturating_sub(left).saturating_sub(physical(right)),
            height.saturating_sub(top),
        );
        let active = modeling == editor.modeling.open && size.x > 0 && size.y > 0;
        if camera.is_active != active {
            camera.is_active = active;
        }
        if active {
            let position = UVec2::new(left, top);
            if !camera.viewport.as_ref().is_some_and(|viewport| {
                viewport.physical_position == position && viewport.physical_size == size
            }) {
                camera.viewport = Some(Viewport {
                    physical_position: position,
                    physical_size: size,
                    ..default()
                });
            }
        }
    }
}

pub(super) fn in_viewport(window: &Window, layout: &DockLayout) -> Option<Vec2> {
    window
        .cursor_position()
        .filter(|&point| viewport_contains(point, window, layout))
}

fn viewport_contains(point: Vec2, window: &Window, layout: &DockLayout) -> bool {
    let (left, right) = layout.widths(window.width(), false).viewport_edges();
    point.x >= left
        && point.x < window.width() - right
        && point.y >= TITLE_HEIGHT
        && point.y < window.height()
}

pub(super) fn route_focus(
    windows: Query<&Window, With<PrimaryWindow>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut mouse: WalkingCameraMouse,
    mut editor: ResMut<Editor>,
    session: Res<StudioSession>,
    settings: Res<super::settings::SettingsView>,
    file_menu: Res<super::project_lifecycle::FileMenu>,
    prefs: Res<super::preferences::InteractionPreferences>,
    layout: Res<DockLayout>,
    mut live: ResMut<live::LiveWalk>,
    overlays: PointerOverlays,
    mut router: ResMut<InputRouter>,
    mut camera_input: ResMut<SceneCameraInput>,
    mut camera: ResMut<SceneCamera>,
    mut nav: ResMut<Navigation>,
    (buttons, scroll, mut keyboard): (
        Res<ButtonInput<MouseButton>>,
        Res<bevy::input::mouse::AccumulatedMouseScroll>,
        MessageReader<KeyboardInput>,
    ),
) {
    let input = &prefs.input;
    camera_input.set_if_neq(SceneCameraInput {
        forward: input.forward,
        backward: input.backward,
        left: input.left,
        right: input.right,
        external_pointer: true,
    });
    if live.needs_sync(&session) {
        live.sync(&session);
    }

    let window = windows.single().ok();
    let modifiers = Modifiers::read(&keys);
    let pointer_enabled = !editor.modeling.open
        && !settings.is_open()
        && !file_menu.active()
        && layout.drag.is_none()
        && window.is_some_and(|window| window.focused);
    let enabled = pointer_enabled && !editor.chat().chat_focus;
    let was_walking = live.is_walking();
    if enabled && live.has_scene() {
        if keys.just_pressed(input.restart) {
            live.request_restart();
        } else if keys.just_pressed(input.switch_camera)
            && modifiers.live_camera_switch(prefs.navigation, input.switch_camera, was_walking)
        {
            live.toggle_camera();
        }
    }
    let walking = live.is_walking();
    let over_ui = overlays.mouse_over();
    let on_scene =
        |point| !over_ui && window.is_some_and(|window| viewport_contains(point, window, &layout));
    let edit_enabled = pointer_enabled && !walking && walking == was_walking;
    let (viewport_height, hovering) = window.map_or((1.0, false), |window| {
        (
            window.height() - TITLE_HEIGHT,
            window.cursor_position().is_some_and(on_scene),
        )
    });
    nav.update_drag(
        edit_enabled,
        hovering,
        prefs.navigation,
        &buttons,
        modifiers,
    );
    let drag = nav.drag;
    if drag.is_some() {
        editor.chat_mut().chat_focus = false;
    }
    let pointer = mouse.sample(
        (walking && pointer_enabled && walking == was_walking) || edit_enabled,
        if walking {
            input.orbit
        } else {
            drag.map_or(MouseButton::Other(255), |(button, _)| button)
        },
        prefs.capture_mouse,
        walking && prefs.wheel_zoom,
        on_scene,
    );
    router.apply(InputEvent::FocusChanged { focused: false });
    router.apply(InputEvent::ChatFocusChanged {
        focused: editor.chat().chat_focus,
    });
    if walking {
        live.set_pointer(pointer);
    } else if edit_enabled {
        let mut pose = camera.pose();
        let (pan, wheel) = if hovering {
            navigation::wheel_binding(prefs.navigation, modifiers, scroll.unit, scroll.delta)
        } else {
            (None, 0.0)
        };
        nav.move_pointer(
            &mut pose,
            drag.map(|(_, drag)| drag),
            pointer.look,
            wheel,
            viewport_height,
        );
        if let Some(pan) = pan {
            nav.apply(&mut pose, pan);
        }
        if pose != camera.pose() {
            camera.set_free_pose(pose);
        }
    }
    for event in keyboard.read() {
        if !edit_enabled || editor.chat().chat_focus || !hovering || !event.state.is_pressed() {
            continue;
        }
        let Some(command) = navigation::key_binding(prefs.navigation, event.key_code, modifiers)
        else {
            continue;
        };
        if event.repeat && !command.repeats() {
            continue;
        }
        match command {
            Command::FrameSelected => editor.camera_request = Some(CameraRequest::Frame),
            Command::FrameAll => editor.camera_request = Some(CameraRequest::FrameAll),
            _ => {
                let mut pose = camera.pose();
                nav.apply(&mut pose, command);
                if pose != camera.pose() {
                    camera.set_free_pose(pose);
                }
            }
        }
    }
}

pub(super) fn pick(
    windows: Query<&Window, With<PrimaryWindow>>,
    mouse: Res<ButtonInput<MouseButton>>,
    cameras: Query<(&Camera, &GlobalTransform), With<SceneCameraEntity>>,
    native: Query<(&super::LiveSubject, &Transform), With<super::bevy_mesh::AuthoredMesh>>,
    mut editor: ResMut<Editor>,
    session: Res<StudioSession>,
    settings: Res<super::settings::SettingsView>,
    nav: Res<Navigation>,
    layout: Res<DockLayout>,
    live: Res<live::LiveWalk>,
    overlays: PointerOverlays,
) {
    if editor.modeling.open
        || settings.is_open()
        || live.is_walking()
        || layout.drag.is_some()
        || overlays.mouse_over()
        || !mouse.just_pressed(MouseButton::Left)
        || nav.consumed_left
        || nav.drag.is_some()
    {
        return;
    }
    let (Ok(window), Ok((camera, transform))) = (windows.single(), cameras.single()) else {
        return;
    };
    let Some(cursor) = in_viewport(window, &layout) else {
        return;
    };
    let Some(rect) = camera.logical_viewport_rect() else {
        return;
    };
    let Ok(ray) = camera.viewport_to_world(transform, cursor - rect.min) else {
        return;
    };
    editor.chat_mut().chat_focus = false;
    editor.selected = session
        .scene()
        .into_iter()
        .flat_map(|scene| &scene.entities)
        .filter(|entity| needs_marker(entity))
        .filter_map(|entity| {
            let distance = marker_hit(ray, &marker_pose(entity))?;
            Some((distance, entity.id.clone()))
        })
        .chain(native.iter().filter_map(|(subject, pose)| {
            // Pick the displayed pose, not the origin of an orbiting mesh.
            Some((marker_hit(ray, pose)?, subject.0.clone()))
        }))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id);
}

/// Transform the common unit cube, preserving the sizes and positions of the
/// specialized platform and player visuals and the legacy fallback marker.
fn marker_pose(entity: &SceneEntity) -> Transform {
    if let Some(platform) = WalkablePlatform::from_entity(entity) {
        return Transform::from_translation(Vec3::from_array(platform.center()))
            .with_scale(Vec3::from_array(platform.dimensions()));
    }
    if let Some(player) = PlayerController::from_entity(entity) {
        return Transform::from_translation(Vec3::from_array(player.center()))
            .with_scale(Vec3::splat(player.size));
    }
    let mut pose = entity
        .components
        .iter()
        .rev()
        .filter(|component| component.kind == "Transform")
        .find_map(|component| parse_transform(&component.data))
        .unwrap_or_default();
    if !native_mesh(entity) && BoxMesh::from_entity(entity).is_none() {
        pose.scale *= MARKER_SIZE;
    }
    pose
}

fn native_mesh(entity: &SceneEntity) -> bool {
    entity
        .components
        .iter()
        .any(|c| c.kind == arcana_project::bevy_mesh::KIND)
}

fn needs_marker(entity: &SceneEntity) -> bool {
    !native_mesh(entity) && has_viewport_geometry(entity)
}

fn has_viewport_geometry(entity: &SceneEntity) -> bool {
    use arcana_project::{bevy_camera, bevy_hud, bevy_light, bevy_motion};

    if native_mesh(entity) {
        return true;
    }
    // A scene-wide effect should not create a cube or affect camera bounds.
    let effect = |kind: &str| {
        matches!(
            kind,
            bevy_light::KIND
                | bevy_camera::KIND
                | bevy_hud::KIND
                | arcana_project::bevy_gizmo::KIND
                | arcana_project::bevy_sprite::KIND
                | arcana_project::bevy_flat::KIND
        )
    };
    if entity.components.iter().any(|c| effect(&c.kind))
        && entity
            .components
            .iter()
            .all(|c| effect(&c.kind) || matches!(c.kind.as_str(), "Transform" | bevy_motion::KIND))
    {
        return false;
    }
    !entity
        .components
        .iter()
        .any(|component| component.kind == SkyEnvironment::KIND)
        || WalkablePlatform::from_entity(entity).is_some()
        || PlayerController::from_entity(entity).is_some()
        || BoxMesh::from_entity(entity).is_some()
}

fn marker_half_extents(pose: &Transform) -> Vec3 {
    let half = pose.scale * 0.5;
    (pose.rotation * Vec3::X).abs() * half.x
        + (pose.rotation * Vec3::Y).abs() * half.y
        + (pose.rotation * Vec3::Z).abs() * half.z
}

fn marker_hit(ray: Ray3d, pose: &Transform) -> Option<f32> {
    let inverse_rotation = pose.rotation.inverse();
    let origin = inverse_rotation * (ray.origin - pose.translation);
    let direction = inverse_rotation * *ray.direction;
    let half = pose.scale * 0.5;
    let (mut near, mut far) = (0.0_f32, f32::INFINITY);
    for axis in 0..3 {
        let (origin, direction, half) = (origin[axis], direction[axis], half[axis]);
        if direction.abs() < f32::EPSILON {
            if origin.abs() > half {
                return None;
            }
        } else {
            let a = (-half - origin) / direction;
            let b = (half - origin) / direction;
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return None;
            }
        }
    }
    Some(near)
}

pub(super) fn sync_scene(
    mut commands: Commands,
    mut markers: ResMut<Markers>,
    session: Res<StudioSession>,
    mut editor: ResMut<Editor>,
    mut targeting: ResMut<SpawnTargeting>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut transforms: Query<
        (&mut Transform, &mut MeshMaterial3d<StandardMaterial>),
        With<SceneMarker>,
    >,
) {
    if markers.revision == Some(session.revision()) && markers.selected == editor.selected {
        return;
    }
    let entities = session.scene().map_or(&[][..], |scene| &scene.entities);
    if editor.selected.is_some() && selected_entity(&session, &editor).is_none() {
        editor.selected = None;
    }
    markers.entities.retain(|id, bevy_id| {
        if entities
            .iter()
            .any(|entity| entity.id == *id && needs_marker(entity))
        {
            true
        } else {
            targeting.remove_target(&id.0);
            commands.entity(*bevy_id).despawn();
            false
        }
    });
    let active_spawn = entities
        .iter()
        .find(|entity| PlayerController::from_entity(entity).is_some())
        .map(|entity| &entity.id);
    for entity in entities.iter().filter(|entity| needs_marker(entity)) {
        let platform = WalkablePlatform::from_entity(entity).is_some();
        let controller = PlayerController::from_entity(entity).filter(|_| !platform);
        let player = controller.is_some();
        let appearance = controller.and_then(|_| {
            PlayerCustomization::from_entity(entity)
                .map(|settings| settings.presets[settings.default_index()].visual.clone())
                .or_else(|| PlayerVisual::from_entity(entity))
        });
        let selected = Some(&entity.id) == editor.selected.as_ref();
        let material = MeshMaterial3d(
            match (platform, player, selected) {
                (true, _, false) => &markers.platform_material,
                (true, _, true) => &markers.selected_platform_material,
                (_, true, false) => &markers.player_material,
                (_, true, true) => &markers.selected_player_material,
                (_, _, true) => &markers.selected_material,
                (_, _, false) => &markers.default_material,
            }
            .clone(),
        );
        let pose = marker_pose(entity);
        if let Some(controller) = controller {
            if markers.revision != Some(session.revision())
                || !markers.entities.contains_key(&entity.id)
            {
                if let Some(previous) = markers.entities.remove(&entity.id) {
                    commands.entity(previous).despawn();
                }
                let visual_pose = Transform::from_translation(pose.translation);
                let id = commands
                    .spawn((
                        SceneMarker,
                        visual_pose,
                        Visibility::Inherited,
                        SpawnMarker {
                            pose: visual_pose,
                            active: active_spawn == Some(&entity.id),
                        },
                    ))
                    .with_children(|parent| {
                        spawn_player_visual(
                            parent,
                            &mut meshes,
                            &mut materials,
                            controller,
                            appearance.as_ref(),
                        );
                    })
                    .id();
                markers.entities.insert(entity.id.clone(), id);
            }
            continue;
        }
        if let Some(bevy_id) = markers.entities.get(&entity.id) {
            if let Ok((mut transform, mut existing_material)) = transforms.get_mut(*bevy_id) {
                *transform = pose;
                *existing_material = material;
            } else if markers.revision != Some(session.revision()) {
                commands.entity(*bevy_id).despawn();
                let bevy_id = commands
                    .spawn((
                        SceneMarker,
                        super::LiveSubject(entity.id.clone()),
                        Mesh3d(markers.mesh.clone()),
                        material,
                        pose,
                    ))
                    .id();
                markers.entities.insert(entity.id.clone(), bevy_id);
            }
        } else {
            let bevy_id = commands
                .spawn((
                    SceneMarker,
                    super::LiveSubject(entity.id.clone()),
                    Mesh3d(markers.mesh.clone()),
                    material,
                    pose,
                ))
                .id();
            markers.entities.insert(entity.id.clone(), bevy_id);
        }
        let mut marker = commands.entity(markers.entities[&entity.id]);
        if player {
            marker.insert(SpawnMarker {
                pose,
                active: active_spawn == Some(&entity.id),
            });
        } else {
            marker.remove::<SpawnMarker>();
            // A standalone content model is rendered by content_tools. Its
            // fallback cube would obscure the mesh; picking uses marker_pose.
            marker.insert(
                if !platform
                    && BoxMesh::from_entity(entity).is_none()
                    && ContentModel::from_entity(entity).is_some()
                {
                    Visibility::Hidden
                } else {
                    Visibility::Inherited
                },
            );
        }
    }
    markers.revision = Some(session.revision());
    markers.selected = editor.selected.clone();
}

pub(super) fn show_spawn_markers(
    live: Res<live::LiveWalk>,
    session: Res<StudioSession>,
    editor: Res<Editor>,
    markers: Res<Markers>,
    mut visuals: Query<(&mut Transform, &mut Visibility, Option<&SpawnMarker>)>,
) {
    let walking = live.is_walking();
    let runtime_pose = live.player_pose().filter(|_| walking);
    let scene = editor
        .pending
        .as_ref()
        .filter(|pending| pending.proposal.base_revision == session.revision())
        .map(|pending| &pending.candidate)
        .or_else(|| session.scene());
    let mut has_spawn = false;
    let player_draft = super::content_tools::live_draft(&editor, &session)
        .is_some_and(|draft| draft.placement == super::model_review::Placement::Player);
    for (id, &entity) in &markers.entities {
        if let Ok((mut transform, mut visibility, Some(spawn))) = visuals.get_mut(entity) {
            has_spawn |= spawn.active;
            let modeled = (spawn.active && player_draft)
                || scene
                    .and_then(|scene| scene.entities.iter().find(|entity| &entity.id == id))
                    .is_some_and(|entity| {
                        arcana_project::ContentModel::from_entity(entity).is_some()
                    });
            if walking {
                let pose = runtime_pose.filter(|_| spawn.active);
                if let Some(pose) = pose {
                    transform.set_if_neq(pose.with_scale(Vec3::ONE));
                }
                visibility.set_if_neq(if pose.is_some() && !modeled {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                });
            } else {
                transform.set_if_neq(spawn.pose);
                visibility.set_if_neq(if modeled {
                    Visibility::Hidden
                } else {
                    Visibility::Inherited
                });
            }
        }
    }
    if let Ok((mut transform, mut visibility, _)) = visuals.get_mut(markers.preview_player) {
        if let Some(pose) = runtime_pose.filter(|_| !has_spawn) {
            transform.set_if_neq(pose);
            visibility.set_if_neq(Visibility::Inherited);
        } else {
            visibility.set_if_neq(Visibility::Hidden);
        }
    }
}

pub(super) fn camera_requests(
    mut editor: ResMut<Editor>,
    session: Res<StudioSession>,
    mut camera: ResMut<SceneCamera>,
    mut targeting: ResMut<SpawnTargeting>,
    markers: Res<Markers>,
    mut live: ResMut<live::LiveWalk>,
    terrain: Res<terrain_tools::TerrainRender>,
    mut nav: ResMut<Navigation>,
) {
    let Some(request) = editor.camera_request.take() else {
        return;
    };
    let mut frame = |camera: &mut SceneCamera, center, radius: f32| {
        let mut pose = camera.pose();
        nav.frame(&mut pose, center, radius.max(2.0) * 3.0);
        camera.set_free_pose(pose);
    };
    match request {
        CameraRequest::Frame => {
            if let Some(entity) = selected_entity(&session, &editor) {
                live.enter_edit_camera();
                let pose = marker_pose(entity);
                frame(
                    &mut camera,
                    pose.translation,
                    (pose.scale * 0.5).length().max(2.0),
                );
                targeting.set_camera(entity.id.0.clone());
            } else if let Some((center, radius)) = terrain.bounds() {
                live.enter_edit_camera();
                frame(&mut camera, center, radius);
                targeting.release();
            }
        }
        CameraRequest::FrameAll => {
            let mut bounds = scene_bounds(&session);
            if let Some((center, radius)) = terrain.bounds() {
                let (min, max) = (center - Vec3::splat(radius), center + Vec3::splat(radius));
                bounds = Some(bounds.map_or((min, max), |(a, b)| (a.min(min), b.max(max))));
            }
            if let Some((min, max)) = bounds {
                live.enter_edit_camera();
                let center = (min + max) * 0.5;
                frame(&mut camera, center, (max - min).length() * 0.5);
                targeting.release();
            }
        }
        CameraRequest::Follow => {
            if let Some(entity) = selected_entity(&session, &editor) {
                if let Some(bevy_id) = markers.entities.get(&entity.id) {
                    live.enter_edit_camera();
                    camera.enter_follow(bevy_id.to_bits());
                    targeting.clear_camera();
                    targeting.set_target(entity.id.0.clone());
                }
            }
        }
        CameraRequest::Release => {
            live.enter_edit_camera();
            camera.enter_free_roam();
            targeting.release();
        }
        CameraRequest::Spawn(ids) => {
            if live.is_walking() {
                return;
            }
            let candidates: Vec<_> = session
                .scene()
                .into_iter()
                .flat_map(|scene| &scene.entities)
                .filter(|entity| ids.contains(&entity.id))
                .map(|entity| FollowCandidate {
                    id: &entity.id,
                    designated_player: entity
                        .components
                        .iter()
                        .any(|component| component.kind == "Player"),
                })
                .collect();
            if let SpawnCameraAction::Follow(id) =
                resolve_spawn_follow(&candidates, SpawnFollow::Default)
            {
                if let Some(bevy_id) = markers.entities.get(id) {
                    camera.enter_follow(bevy_id.to_bits());
                    targeting.set_target(id.0.clone());
                    editor.selected = Some(id.clone());
                }
            }
        }
    }
}

pub(super) fn preview_edits(mut gizmos: Gizmos, session: Res<StudioSession>, editor: Res<Editor>) {
    let (Some(scene), Some(pending)) = (session.scene(), &editor.pending) else {
        return;
    };
    if pending.proposal.base_revision != session.revision() {
        return;
    }
    for entity in &pending.candidate.entities {
        if has_viewport_geometry(entity) && !scene.entities.iter().any(|old| old == entity) {
            gizmos.cube(marker_pose(entity), Color::srgb(0.25, 1.0, 0.65));
        }
    }
    for entity in &scene.entities {
        if has_viewport_geometry(entity)
            && !pending
                .candidate
                .entities
                .iter()
                .any(|next| next.id == entity.id)
        {
            gizmos.cube(marker_pose(entity), Color::srgb(1.0, 0.26, 0.34));
        }
    }
}

pub(super) fn grid(
    mut gizmos: Gizmos,
    mut model_grid: Gizmos<model_preview::PreviewGrid>,
    editor: Res<Editor>,
    style: Res<chat::Style>,
    live: Res<live::LiveWalk>,
    session: Res<StudioSession>,
) {
    if editor.modeling.open {
        ground_grid(&mut model_grid, &style, -0.002);
        return;
    }
    if let Some(pose) = live.player_pose().filter(|_| live.is_walking()) {
        let mut has_platform = false;
        for platform in session
            .scene()
            .into_iter()
            .flat_map(|scene| &scene.entities)
            .filter_map(WalkablePlatform::from_entity)
        {
            has_platform = true;
            platform_grid(&mut gizmos, platform, pose.translation);
        }
        if has_platform {
            return;
        }
    }
    ground_grid(&mut gizmos, &style, -0.41);
}

fn ground_grid<G: bevy::gizmos::config::GizmoConfigGroup>(
    gizmos: &mut Gizmos<G>,
    style: &chat::Style,
    y: f32,
) {
    let (primary, accent, grid) = style.scene_colors();
    for i in -20..=20 {
        let line = i as f32;
        gizmos.line(
            Vec3::new(-20.0, y, line),
            Vec3::new(20.0, y, line),
            if i == 0 { accent } else { grid },
        );
        gizmos.line(
            Vec3::new(line, y, -20.0),
            Vec3::new(line, y, 20.0),
            if i == 0 { primary } else { grid },
        );
    }
}

fn platform_grid(gizmos: &mut Gizmos, platform: WalkablePlatform, player: Vec3) {
    // Keep a bounded patch around the player, but anchor lines to the platform
    // so the ground reference stays put as the camera follows the player.
    let center = Vec3::from_array(platform.top);
    let half = Vec2::from_array(platform.size) * 0.5;
    let local = Vec2::new(player.x - center.x, player.z - center.z).floor();
    let min = (-half).max(local - Vec2::splat(12.0));
    let max = half.min(local + Vec2::splat(12.0));
    if min.x >= max.x || min.y >= max.y {
        return;
    }
    let y = center.y + 0.006;
    let color = Color::srgb(0.37, 0.44, 0.50);
    for i in (min.x.ceil() as i32)..=(max.x.floor() as i32) {
        let x = center.x + i as f32;
        gizmos.line(
            Vec3::new(x, y, center.z + min.y),
            Vec3::new(x, y, center.z + max.y),
            color,
        );
    }
    for i in (min.y.ceil() as i32)..=(max.y.floor() as i32) {
        let z = center.z + i as f32;
        gizmos.line(
            Vec3::new(center.x + min.x, y, z),
            Vec3::new(center.x + max.x, y, z),
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::Component as SceneComponent;
    use serde_json::json;

    #[test]
    fn scene_picking_excludes_resized_panels_and_their_dividers() {
        let window = Window {
            resolution: (1400, 900).into(),
            ..default()
        };
        let mut layout = DockLayout {
            scene_tree_open: true,
            inspector_open: true,
            ..default()
        };
        for side in [DockSide::Rail, DockSide::Tree, DockSide::Inspector] {
            let sizes = layout.widths(window.width(), false);
            let width = sizes.width(side);
            layout.drag = Some((side, 500.0, width));
            layout.resize(532.0, &sizes);
            let delta = if side == DockSide::Inspector {
                -32.0
            } else {
                32.0
            };
            assert_eq!(
                layout.widths(window.width(), false).width(side),
                width + delta
            );
        }
        layout.drag = None;
        let left = layout.rail + layout.tree + 2.0 * DIVIDER_WIDTH;
        let right = window.width() - layout.inspector - DIVIDER_WIDTH;
        let hit = |x| viewport_contains(Vec2::new(x, 200.0), &window, &layout);
        assert!(!hit(left - 1.0));
        assert!(hit(left));
        assert!(hit(right - 1.0));
        assert!(!hit(right));
    }

    #[test]
    fn model_docks_ignore_scene_visibility_and_preserve_viewport_when_dragged() {
        let mut layout = DockLayout {
            scene_tree_open: true,
            inspector_open: false,
            ..default()
        };
        let window = 1200.0;
        assert_eq!(layout.widths(window, false).viewport_edges().1, 0.0);
        let model = layout.widths(window, true);
        assert_eq!(
            model.viewport_edges(),
            (
                layout.rail + DIVIDER_WIDTH,
                layout.inspector + DIVIDER_WIDTH
            )
        );
        layout.drag = Some((DockSide::Rail, 0.0, model.rail));
        layout.resize(50.0, &model);
        let model = layout.widths(window, true);
        assert_eq!(model.rail, modeling::RAIL_WIDTH + 50.0);
        layout.drag = Some((DockSide::ModelInspector, 900.0, layout.inspector));
        layout.resize(-500.0, &model);
        for width in [window, 700.0, 320.0] {
            let (left, right) = layout.widths(width, true).viewport_edges();
            assert_eq!(width - left - right, 220.0);
        }
        assert_eq!(layout.widths(window, true).rail, model.rail);
    }

    #[test]
    fn box_mesh_uses_its_authored_pose_for_rendering_picking_and_framing() {
        let entity = SceneEntity {
            id: EntityId("cube".to_owned()),
            prefab: None,
            components: vec![
                SceneComponent {
                    kind: BoxMesh::KIND.to_owned(),
                    data: json!({}),
                },
                SceneComponent {
                    kind: "Transform".to_owned(),
                    data: json!({
                        "translation": [2, 0, 0],
                        "rotation": [0, 0, 1, 1],
                        "scale": [4, 1, 1],
                    }),
                },
            ],
        };
        let pose = marker_pose(&entity);
        assert_eq!(pose.translation, Vec3::new(2.0, 0.0, 0.0));
        assert_eq!(pose.scale, Vec3::new(4.0, 1.0, 1.0));
        assert!(marker_half_extents(&pose).abs_diff_eq(Vec3::new(0.5, 2.0, 0.5), 1e-6));

        let hit = Ray3d::new(Vec3::new(2.0, 1.5, 4.0), Dir3::NEG_Z);
        let miss = Ray3d::new(Vec3::new(3.5, 0.0, 4.0), Dir3::NEG_Z);
        assert_eq!(marker_hit(hit, &pose), Some(3.5));
        assert_eq!(marker_hit(miss, &pose), None);
    }

    #[test]
    fn native_mesh_contributes_full_bounds_but_never_gets_a_duplicate_marker() {
        let mut entity = SceneEntity {
            id: EntityId("subject".to_owned()),
            prefab: None,
            components: vec![
                SceneComponent {
                    kind: "Transform".into(),
                    data: json!({"translation":[2,0,0],"scale":[4,2,2]}),
                },
                SceneComponent {
                    kind: "BevyLight".into(),
                    data: json!({"kind":"point"}),
                },
            ],
        };
        assert!(!needs_marker(&entity));
        assert!(!has_viewport_geometry(&entity));
        entity.components.push(SceneComponent {
            kind: "BevyMesh".into(),
            data: json!({"shape":"cuboid"}),
        });
        assert!(has_viewport_geometry(&entity));
        assert!(!needs_marker(&entity));
        assert_eq!(
            marker_half_extents(&marker_pose(&entity)),
            Vec3::new(2., 1., 1.)
        );
    }

    #[test]
    fn legacy_entity_keeps_its_marker_size_and_uses_bare_translation() {
        let entity = SceneEntity {
            id: EntityId("legacy".to_owned()),
            prefab: None,
            components: vec![SceneComponent {
                kind: "Transform".to_owned(),
                data: json!([1, 2, 3]),
            }],
        };
        let pose = marker_pose(&entity);
        assert_eq!(pose.translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(pose.rotation, Quat::IDENTITY);
        assert_eq!(pose.scale, Vec3::splat(MARKER_SIZE));
    }
}
