//! Replace only the registered label writer. The scene owns the clock and UI.
use bevy::{
    ecs::system::SystemId,
    input_focus::{FocusCause, InputFocus},
    prelude::*,
    text::{EditableText, TextCursorStyle},
    ui_widgets::TextInput,
};

const INITIAL: &str = "Hello, Bevy!";
const ACCENT: Color = Color::srgb(0.33, 0.88, 0.81);

#[derive(Component)]
struct Slot {
    active: SystemId<In<u64>>,
    source: String,
    label: Entity,
    status: Entity,
    tick: u64,
    swaps: u64,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, update.run_if(any_with_component::<Slot>));
}

// The only special syntax is a literal {tick} placeholder. Neither system
// reads the editor: each registration captures its own immutable label logic.
fn register(commands: &mut Commands, label: Entity, source: String) -> SystemId<In<u64>> {
    if source.contains("{tick}") {
        commands.register_system(move |In(tick): In<u64>, mut labels: Query<&mut Text>| {
            if let Ok(mut text) = labels.get_mut(label) {
                text.0 = source.replace("{tick}", &tick.to_string());
            }
        })
    } else {
        commands.register_system(move |_: In<u64>, mut labels: Query<&mut Text>| {
            if let Ok(mut text) = labels.get_mut(label) {
                if text.0 != source {
                    text.0.clone_from(&source);
                }
            }
        })
    }
}

fn update(
    mut commands: Commands,
    mut slots: Query<(Ref<EditableText>, &mut Slot)>,
    mut labels: Query<&mut Text>,
) {
    for (edit, mut slot) in &mut slots {
        if edit.is_changed() && !edit.is_composing() {
            let source = edit.value().to_string();
            if source != slot.source {
                let next = register(&mut commands, slot.label, source.clone());
                commands.unregister_system(slot.active);
                slot.active = next;
                slot.source = source;
                slot.swaps += 1;
            }
        }
        slot.tick += 1;
        commands.run_system_with(slot.active, slot.tick);
        if let Ok(mut status) = labels.get_mut(slot.status) {
            status.0 = format!("Scene tick: {}    /    System swaps: {}", slot.tick, slot.swaps);
        }
    }
}

fn cleanup(
    on: On<Remove<Slot>>,
    slots: Query<&Slot>,
    mut commands: Commands,
    focus: Option<ResMut<InputFocus>>,
) {
    if let Ok(slot) = slots.get(on.entity) {
        commands.unregister_system(slot.active);
    }
    if let Some(mut focus) = focus.filter(|focus| focus.get() == Some(on.entity)) {
        focus.clear();
    }
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "hotpatching_systems" {
        return false;
    }
    let panel = commands.spawn((
        ChildOf(root),
        Node {
            width: percent(90), max_width: px(620), margin: auto().all(),
            padding: px(18).all(), row_gap: px(12),
            flex_direction: FlexDirection::Column, ..default()
        },
        BackgroundColor(Color::srgb(0.055, 0.08, 0.14)),
    )).id();
    commands.spawn((
        ChildOf(panel),
        Text::new("Edit the label below. Insert {tick} to display the scene clock."),
    ));
    let mut edit = EditableText::new(INITIAL);
    edit.max_characters = Some(64);
    let field = commands.spawn((
        ChildOf(panel),
        TextInput,
        edit,
        TextLayout::no_wrap(),
        TextFont { font_size: FontSize::Px(22.), ..default() },
        TextCursorStyle::default(),
        Node {
            width: percent(100), padding: px(9).all(), border: px(2).all(),
            overflow: Overflow::clip(), ..default()
        },
        BorderColor::all(ACCENT),
        BackgroundColor(Color::srgb(0.025, 0.04, 0.085)),
    )).id();
    let label = commands.spawn((
        ChildOf(panel),
        Text::new(INITIAL),
        TextFont { font_size: FontSize::Px(28.), ..default() },
        TextColor(ACCENT),
    )).id();
    let status = commands.spawn((ChildOf(panel), Text::default())).id();
    commands.spawn((ChildOf(panel), Text::new("Live ECS replacement, not binary hotpatching.")));
    let active = register(commands, label, INITIAL.into());
    commands.entity(field).insert(Slot {
        active, source: INITIAL.into(), label, status, tick: 0, swaps: 0,
    }).observe(cleanup);
    commands.queue(move |world: &mut World| {
        if let Some(mut focus) = world.get_resource_mut::<InputFocus>() {
            focus.set(field, FocusCause::Auto);
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(app: &mut App) -> (Entity, Entity) {
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("hotpatching_systems", root, &mut world.commands()));
        world.flush();
        (root, world.resource::<InputFocus>().get().unwrap())
    }

    #[test]
    fn edits_replace_only_the_writer_and_preserve_the_clock() {
        let mut app = App::new();
        app.init_resource::<InputFocus>();
        plugin(&mut app);
        let (root, field) = scene(&mut app);
        let other = app.world_mut().spawn(ChildOf(root)).id();
        app.update();
        let slot = app.world().get::<Slot>(field).unwrap();
        let (first, label, status) = (slot.active, slot.label, slot.status);
        app.world_mut().entity_mut(field).insert(EditableText::new("Frame {tick}"));
        app.update();
        let slot = app.world().get::<Slot>(field).unwrap();
        let second = slot.active;
        assert_ne!(first, second);
        assert!(app.world().get_entity(first.entity()).is_err());
        assert_eq!(app.world().get::<Text>(label).unwrap().0, "Frame 2");
        app.world_mut().entity_mut(field).insert(EditableText::new("Frame {tick}"));
        app.update();
        assert_eq!(app.world().get::<Slot>(field).unwrap().active, second);
        assert_eq!(app.world().get::<Text>(label).unwrap().0, "Frame 3");
        app.world_mut().entity_mut(field).insert(EditableText::new("After"));
        app.update();
        assert!(app.world().get_entity(second.entity()).is_err());
        assert_eq!(app.world().get::<Text>(label).unwrap().0, "After");
        assert_eq!(app.world().get::<Text>(status).unwrap().0, "Scene tick: 4    /    System swaps: 2");
        assert!(app.world().get_entity(other).is_ok());
    }

    #[test]
    fn teardown_unregisters_only_its_own_writer_and_releases_focus() {
        let mut app = App::new();
        app.init_resource::<InputFocus>();
        plugin(&mut app);
        let (root, field) = scene(&mut app);
        let (other, focused) = scene(&mut app);
        let first = app.world().get::<Slot>(field).unwrap().active;
        let second = app.world().get::<Slot>(focused).unwrap().active;
        app.world_mut().despawn(root);
        app.update();
        assert!(app.world().get_entity(first.entity()).is_err());
        assert_eq!(app.world().get::<Slot>(focused).unwrap().tick, 1);
        assert_eq!(app.world().resource::<InputFocus>().get(), Some(focused));
        app.world_mut().despawn(other);
        app.update();
        assert!(app.world().get_entity(second.entity()).is_err());
        assert_eq!(app.world().resource::<InputFocus>().get(), None);
    }
}
