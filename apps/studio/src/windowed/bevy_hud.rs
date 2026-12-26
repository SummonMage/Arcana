//! Scene-authored HUD, rendered by the viewport camera rather than the editor UI camera.

use super::Editor;
use arcana_project::bevy_hud::{Align, Anchor, Hud, Item, KIND};
use arcana_studio::{input::camera::SceneCameraEntity, session::StudioSession};
use bevy::{prelude::*, ui::FocusPolicy};

#[derive(Component)]
pub(super) struct HudRoot;

pub(super) fn sync(
    mut commands: Commands,
    session: Res<StudioSession>,
    editor: Res<Editor>,
    cameras: Query<Entity, With<SceneCameraEntity>>,
    roots: Query<Entity, With<HudRoot>>,
    mut shown: Local<Option<(Entity, u64)>>,
) {
    // replace_project advances the revision even if the two scenes had the same revision.
    let key = cameras
        .single()
        .ok()
        .filter(|_| !editor.modeling.open)
        .map(|camera| (camera, session.revision()));
    if *shown == key {
        return;
    }
    *shown = key;
    for root in &roots {
        commands.entity(root).despawn();
    }
    let Some((camera, _)) = key else {
        return;
    };
    let Some(hud) = session
        .scene()
        .into_iter()
        .flat_map(|scene| &scene.entities)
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
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_project::EntityId;
    use arcana_studio::{edit_history::EditSource, proposals::component};
    use serde_json::json;

    fn project(label: &str) -> StudioSession {
        let scene = serde_json::from_value(json!({
            "name": "demo",
            "entities": [{"id":"hud","components":[{"kind":KIND,"data":{"items":[
                {"text":label,"anchor":"bottom_right","offset":[12,20],"progress":{"value":0.25}}
            ]}}]}]
        }))
        .unwrap();
        StudioSession::from_scene(&scene).unwrap()
    }

    #[test]
    fn bevy_hud_follows_project_and_modeling_without_intercepting_input() {
        let mut app = App::new();
        app.init_resource::<Editor>()
            .insert_resource(project("First"))
            .add_systems(Update, sync);
        let camera = app.world_mut().spawn(SceneCameraEntity).id();
        app.update();
        let world = app.world_mut();
        let mut roots = world.query_filtered::<(Entity, &UiTargetCamera, &Node), With<HudRoot>>();
        let (first, target, node) = roots.single(world).unwrap();
        assert_eq!(target.0, camera);
        assert_eq!(node.overflow, Overflow::clip());
        let mut nodes = world.query::<(&Node, Option<&Pickable>, Option<&FocusPolicy>)>();
        assert!(nodes
            .iter(world)
            .any(|(node, ..)| node.width == percent(25)));
        for (_, pickable, focus) in nodes.iter(world) {
            let pickable = pickable.unwrap();
            assert!(!pickable.should_block_lower && !pickable.is_hoverable);
            assert_eq!(focus, Some(&FocusPolicy::Pass));
        }
        app.update();
        assert_eq!(roots.single(app.world()).unwrap().0, first);
        app.world_mut()
            .resource_mut::<StudioSession>()
            .replace_project(project("Second"));
        app.update();
        let world = app.world_mut();
        assert!(!world.entities().contains(first));
        assert_eq!(world.query::<&Text>().single(world).unwrap().0, "Second");
        world.resource_mut::<Editor>().modeling.open = true;
        app.update();
        assert!(nodes.iter(app.world()).next().is_none());
        app.world_mut().resource_mut::<Editor>().modeling.open = false;
        app.update();
        assert!(roots.single(app.world()).is_ok());
        let mut session = app.world_mut().resource_mut::<StudioSession>();
        let change = ChangeProposal::new(
            "edit",
            session.revision(),
            vec![Change::SetComponent {
                entity: EntityId("hud".into()),
                component: component(KIND, json!({"items":[{"text":"Edited"}]})),
            }],
        );
        session.apply(change, EditSource::Generated).unwrap();
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<&Text>().single(world).unwrap().0, "Edited");
        world
            .resource_mut::<StudioSession>()
            .set_scene("empty")
            .unwrap();
        app.update();
        assert!(nodes.iter(app.world()).next().is_none());
    }
}
