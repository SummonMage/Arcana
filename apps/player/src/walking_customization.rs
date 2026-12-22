use arcana::runtime::player_visual::spawn_player_visual;
use arcana_project::{PlayerController, PlayerCustomization};
use bevy::prelude::*;

#[derive(Resource)]
pub(super) struct ActiveCustomization {
    choices: Vec<(Entity, String)>,
    selected: usize,
    hud: Entity,
}

fn hud_text(label: &str, choice_count: usize) -> String {
    if choice_count > 1 {
        format!("Appearance: {label}\n[ previous    ] next")
    } else {
        format!("Appearance: {label}")
    }
}

pub(super) fn setup(
    commands: &mut Commands,
    owner: Entity,
    player: PlayerController,
    customization: &PlayerCustomization,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let selected = customization.default_index();
    let mut choices = Vec::with_capacity(customization.presets.len());
    commands.entity(owner).with_children(|children| {
        for (index, preset) in customization.presets.iter().enumerate() {
            let visibility = if index == selected {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            // Build once; repeated cycling should not allocate meshes or change controller state.
            let entity = children
                .spawn((Transform::IDENTITY, visibility))
                .with_children(|parts| {
                    spawn_player_visual(parts, meshes, materials, player, Some(&preset.visual));
                })
                .id();
            choices.push((entity, preset.label.clone()));
        }
    });
    let hud = commands
        .spawn((
            Text::new(hud_text(&choices[selected].1, choices.len())),
            TextFont::from_font_size(19.0),
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(12.0),
                left: Val::Px(12.0),
                padding: UiRect::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.90)),
        ))
        .id();
    commands.insert_resource(ActiveCustomization {
        choices,
        selected,
        hud,
    });
}

pub(super) fn cycle(
    keys: Res<ButtonInput<KeyCode>>,
    customization: Option<ResMut<ActiveCustomization>>,
    mut visibility: Query<&mut Visibility>,
    mut text: Query<&mut Text>,
) {
    let Some(mut customization) = customization else {
        return;
    };
    let count = customization.choices.len();
    let previous = customization.selected;
    let next = match (
        keys.just_pressed(KeyCode::BracketLeft),
        keys.just_pressed(KeyCode::BracketRight),
    ) {
        (true, false) => (previous + count - 1) % count,
        (false, true) => (previous + 1) % count,
        _ => return,
    };
    if next == previous {
        return;
    }
    let old_entity = customization.choices[previous].0;
    let (new_entity, label) = &customization.choices[next];
    if let Ok([mut old, mut new]) = visibility.get_many_mut([old_entity, *new_entity]) {
        *old = Visibility::Hidden;
        *new = Visibility::Inherited;
        if let Ok(mut text) = text.get_mut(customization.hud) {
            text.0 = hud_text(label, count);
        }
        customization.selected = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walking;
    use bevy::camera::visibility::VisibilityPlugin;
    use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
    use bevy::transform::TransformPlugin;

    #[test]
    fn authored_presets_cycle_on_the_same_walking_player() {
        let scene = serde_json::from_value(serde_json::json!({
            "name":"Appearance test",
            "entities":[{"id":"player", "components":[
                {"kind":"PlayerController", "data":{"spawn":[0,0,0], "size":2, "speed":5}},
                {"kind":"PlayerVisual", "data":{"mode":"preset", "preset":"explorer"}},
                {"kind":"PlayerCustomization", "data":{
                    "default_preset":"robot",
                    "presets":[
                        {"id":"cube", "label":"Cube", "visual":{"mode":"preset", "preset":"cube"}},
                        {"id":"robot", "label":"Robot", "visual":{"mode":"preset", "preset":"robot"}}
                    ]
                }}
            ]}]
        }))
        .unwrap();
        assert!(arcana_project::validate_scene(&scene).is_valid());
        let mut app = App::new();
        app.add_plugins((TransformPlugin, VisibilityPlugin))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Startup, walking::setup)
            .add_systems(Update, cycle);
        arcana::runtime::spawn_scene(app.world_mut(), &scene);
        app.update();

        let world = app.world_mut();
        let owner = world
            .query_filtered::<Entity, With<arcana::runtime::ControlledCube>>()
            .single(world)
            .unwrap();
        let owner_transform = *world.get::<Transform>(owner).unwrap();
        let groups: Vec<Entity> = world.get::<Children>(owner).unwrap().to_vec();
        assert_eq!(groups.len(), 2);
        let meshes = world.resource::<Assets<Mesh>>().len();
        let materials = world.resource::<Assets<StandardMaterial>>().len();
        let check = |world: &World, selected: usize, label: &str| {
            let state = world.resource::<ActiveCustomization>();
            assert_eq!(state.selected, selected);
            assert_eq!(*world.get::<Transform>(owner).unwrap(), owner_transform);
            assert_eq!(world.get::<Children>(owner).unwrap().as_ref(), groups);
            assert_eq!(world.resource::<Assets<Mesh>>().len(), meshes);
            assert_eq!(
                world.resource::<Assets<StandardMaterial>>().len(),
                materials
            );
            assert!(world.get::<Text>(state.hud).unwrap().0.contains(label));
            for (index, group) in groups.iter().enumerate() {
                let parts = world.get::<Children>(*group).unwrap();
                assert_eq!(parts.len(), if index == 0 { 1 } else { 10 });
                for part in parts {
                    assert!(world.get::<Mesh3d>(*part).is_some());
                    assert_eq!(
                        world.get::<InheritedVisibility>(*part).unwrap().get(),
                        index == selected
                    );
                }
            }
        };
        check(app.world(), 1, "Robot");
        for (key, selected, label) in [
            (KeyCode::BracketRight, 0, "Cube"),
            (KeyCode::BracketLeft, 1, "Robot"),
        ] {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(key);
            app.update();
            check(app.world(), selected, label);
        }
    }
}
