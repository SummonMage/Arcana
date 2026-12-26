//! Passive scene-authored HUD, scoped to the host's game viewport.

use arcana_project::bevy_hud::{Align, Anchor, Hud, Item, KIND};
use arcana_project::{LoadedProject, Scene};
use bevy::{ecs::system::SystemParam, prelude::*, ui::FocusPolicy};

/// Marker for the scene HUD only; unrelated UI is never cleared on a scene change.
#[derive(Component)]
pub struct HudRoot;

/// Use the existing player camera without changing the default UI camera or spawning one.
pub fn install_player(app: &mut App) {
    app.add_systems(Update, sync_player);
}

fn sync_player(project: Res<LoadedProject>, hud: HudSync<Camera3d>) {
    hud.sync(Some(&project.scene), project.last_changed().get().into());
}

/// Tracks the selected camera and scene revision to avoid rebuilding static UI every frame.
#[derive(SystemParam)]
pub struct HudSync<'w, 's, Marker: Component> {
    commands: Commands<'w, 's>,
    cameras: Query<'w, 's, Entity, With<Marker>>,
    roots: Query<'w, 's, Entity, With<HudRoot>>,
    shown: Local<'s, Option<(Entity, u64)>>,
}

impl<Marker: Component> HudSync<'_, '_, Marker> {
    /// Pass `None` when the scene is hidden.
    pub fn sync(mut self, scene: Option<&Scene>, revision: u64) {
        // A live example can add auxiliary cameras. Keep the host chosen before
        // those cameras were created, until the viewport itself is replaced.
        let target = scene.and_then(|_| {
            self.shown
                .map(|(camera, _)| camera)
                .filter(|camera| self.cameras.contains(*camera))
                .or_else(|| self.cameras.single().ok())
        });
        let key = target.map(|camera| (camera, revision));
        if *self.shown == key {
            return;
        }
        *self.shown = key;
        for root in &self.roots {
            self.commands.entity(root).despawn();
        }
        if let (Some(camera), Some(scene)) = (target, scene) {
            crate::bevy_lab::spawn(&mut self.commands, camera, scene);
            spawn(&mut self.commands, camera, scene);
        }
    }
}

fn spawn(commands: &mut Commands, camera: Entity, scene: &Scene) {
    let Some(hud) = scene
        .entities
        .iter()
        .flat_map(|entity| &entity.components)
        .find(|component| component.kind == KIND)
        .and_then(|component| Hud::from_data(&component.data))
    else {
        return;
    };

    // Targeting the camera gives layout its actual viewport dimensions, including
    // DPI and dock changes. Clip even deliberately off-screen item offsets.
    commands
        .spawn((
            HudRoot,
            UiTargetCamera(camera),
            passive(Node {
                width: percent(100),
                height: percent(100),
                overflow: Overflow::clip(),
                ..default()
            }),
        ))
        .with_children(|root| {
            for item in hud.items {
                spawn_item(root, item);
            }
        });
}

fn passive(node: Node) -> impl Bundle {
    (node, Pickable::IGNORE, FocusPolicy::Pass)
}

fn rgba([r, g, b, a]: [f32; 4]) -> Color {
    Color::srgba(r, g, b, a)
}

fn spawn_item(root: &mut ChildSpawnerCommands, item: Item) {
    use Anchor::*;
    let [x, y] = item.offset;
    let (justify_content, x) = match item.anchor {
        TopLeft | CenterLeft | BottomLeft => (JustifyContent::Start, x),
        TopCenter | Center | BottomCenter => (JustifyContent::Center, x),
        TopRight | CenterRight | BottomRight => (JustifyContent::End, -x),
    };
    let (align_items, y) = match item.anchor {
        TopLeft | TopCenter | TopRight => (AlignItems::Start, y),
        CenterLeft | Center | CenterRight => (AlignItems::Center, y),
        BottomLeft | BottomCenter | BottomRight => (AlignItems::End, -y),
    };
    root.spawn(passive(Node {
        position_type: PositionType::Absolute,
        width: percent(100),
        height: percent(100),
        justify_content,
        align_items,
        ..default()
    }))
    .with_children(|anchor| {
        anchor
            .spawn((
                passive(Node {
                    width: px(item.width),
                    max_width: percent(100),
                    min_height: px(item.min_height),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::Center,
                    padding: UiRect::all(px(item.padding)),
                    row_gap: px(6),
                    border_radius: BorderRadius::all(px(item.radius)),
                    ..default()
                }),
                UiTransform::from_translation(Val2::px(x, y)),
                BackgroundColor(rgba(item.background)),
            ))
            .with_children(|panel| {
                if !item.text.is_empty() {
                    let mut font = TextFont::from_font_size(item.font_size);
                    if item.bold {
                        font = font.with_font_weight(FontWeight::BOLD);
                    }
                    panel.spawn((
                        passive(Node {
                            width: percent(100),
                            ..default()
                        }),
                        Text::new(item.text),
                        font,
                        TextColor(rgba(item.color)),
                        TextLayout::justify(match item.align {
                            Align::Left => Justify::Left,
                            Align::Center => Justify::Center,
                            Align::Right => Justify::Right,
                        }),
                    ));
                }
                if let Some(bar) = item.progress {
                    panel
                        .spawn((
                            passive(Node {
                                height: px(bar.height),
                                width: percent(100),
                                ..default()
                            }),
                            BackgroundColor(rgba(bar.track)),
                        ))
                        .with_child((
                            passive(Node {
                                width: percent(100.0 * bar.value),
                                height: percent(100),
                                ..default()
                            }),
                            BackgroundColor(rgba(bar.fill)),
                        ));
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn player_hud_tracks_game_camera_without_replacing_other_ui() {
        let mut app = App::new();
        app.insert_resource(LoadedProject {
            scene: serde_json::from_value(json!({
                "name":"demo", "entities":[{"id":"hud","components":[{"kind":KIND,"data":{
                    "items":[{"text":"HP","anchor":"bottom_right","progress":{"value":0.25}}]
                }}]}]
            }))
            .unwrap(),
            ..default()
        });
        install_player(&mut app);
        let overlay = app.world_mut().spawn(Camera2d).id();
        let ui = app
            .world_mut()
            .spawn((Node::default(), UiTargetCamera(overlay)))
            .id();
        let mut roots = app
            .world_mut()
            .query_filtered::<(Entity, &UiTargetCamera), With<HudRoot>>();
        app.update();
        assert!(roots.iter(app.world()).next().is_none());
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        app.update();
        let (first, target) = roots.single(app.world()).unwrap();
        assert_eq!(target.0, camera);
        let mut labels = app.world_mut().query::<&Text>();
        assert_eq!(labels.single(app.world()).unwrap().0, "HP");
        app.update();
        assert_eq!(roots.single(app.world()).unwrap().0, first);
        app.world_mut().despawn(camera);
        let next = app.world_mut().spawn(Camera3d::default()).id();
        app.update();
        let (_, target) = roots.single(app.world()).unwrap();
        assert_eq!(target.0, next);
        assert!(!app.world().entities().contains(first));
        app.insert_resource(LoadedProject::default());
        app.update();
        assert!(roots.iter(app.world()).next().is_none());
        assert!(labels.iter(app.world()).next().is_none());
        assert_eq!(app.world().get::<UiTargetCamera>(ui).unwrap().0, overlay);
    }
}
