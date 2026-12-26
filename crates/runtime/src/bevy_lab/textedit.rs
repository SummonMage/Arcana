//! Native text widgets and a pickable, offscreen UI viewport.
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    input::{keyboard::{Key, KeyboardInput}, mouse::MouseScrollUnit},
    input_focus::{FocusCause, FocusedInput, InputFocus},
    picking::{backend::{ray::RayMap, HitData, PointerHits}, PickingSystems},
    prelude::*,
    render::render_resource::TextureFormat,
    text::{EditableText, EditableTextFilter, FontSource, LineBreak, TextCursorStyle, TextEdit, TextEditChange, TextLayoutInfo},
    ui::widget::ViewportNode,
    ui_widgets::{Activate, Button, TextInput},
    window::Ime,
};

const INK: Color = Color::srgb(0.86, 0.92, 1.);
const ACCENT: Color = Color::srgb(0.33, 0.88, 0.81);
const EDGE: Color = Color::srgb(0.29, 0.38, 0.53);

#[derive(Component)]
struct Field {
    next: Entity,
    prev: Entity,
    output: Entity,
}

#[derive(Component)]
struct Composition;

#[derive(Component)]
struct ViewCamera(Entity);

pub(super) fn plugin(app: &mut App) {
    // DefaultPlugins already includes TextInput and its native IME bridge.
    app.add_systems(Update, field_borders.run_if(any_with_component::<Field>))
        .add_systems(Update, ime_status.run_if(any_with_component::<Composition>))
        .add_systems(
            PreUpdate,
            viewport_hits.in_set(PickingSystems::Backend).run_if(any_with_component::<ViewCamera>),
        );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let hint = match id {
        "text_input" => "Tab to switch fields   /   Enter to submit",
        "multiple_text_inputs" => "Alignment   /   Tab or Shift+Tab to change rows",
        "editable_text_filter" => "Hexadecimal   /   0–9 and A–F only, up to 8 digits",
        "ime_support" => "Compose with your system IME   /   Ctrl+Enter to submit",
        "multiline_text_input" => "Enter for a new line   /   Scroll with the wheel",
        "virtual_keyboard" => "Select text or place the caret, then tap a key",
        "viewport_node" => {
            commands.queue(move |world: &mut World| viewport(world, root));
            return true;
        }
        _ => return false,
    };

    let panel = commands.spawn((
        ChildOf(root),
        Node {
            width: percent(90), max_width: px(620), margin: auto().all(),
            padding: px(18).all(), row_gap: px(10),
            flex_direction: FlexDirection::Column, ..default()
        },
        BackgroundColor(Color::srgb(0.055, 0.08, 0.14)),
    )).id();
    label(commands, panel, hint);
    let count = match id {
        "text_input" => 2,
        "multiple_text_inputs" => 3,
        _ => 1,
    };
    let mut fields = Vec::new();
    for i in 0..count {
        let multiline = id == "multiline_text_input";
        let aligned = id == "multiple_text_inputs";
        let mut edit = EditableText {
            allow_newlines: multiline || id == "ime_support",
            visible_lines: Some(if multiline { 7. } else if id == "ime_support" { 3. } else { 1. }),
            ..default()
        };
        if id == "editable_text_filter" {
            edit.max_characters = Some(8);
        }
        if multiline {
            edit.queue_edit(TextEdit::Insert(
                "A notebook\n\nPlace the cursor on any line.\nPress Enter to add another.\n\nLong sentences wrap to the next line as you type.\n\nSelect, cut or paste across line breaks.\nScroll back up to the title.".into(),
            ));
        }
        let mut layout = if multiline {
            TextLayout::linebreak(LineBreak::WordOrCharacter)
        } else {
            TextLayout::no_wrap()
        };
        if aligned {
            layout.justify = [Justify::Left, Justify::Center, Justify::Right][i];
        }
        let font = if id == "ime_support" {
            FontSource::sans_serif()
        } else {
            default()
        };
        let field = commands.spawn((
            ChildOf(panel),
            TextInput,
            edit,
            layout,
            TextFont { font, font_size: FontSize::Px(22.), ..default() },
            TextColor(INK),
            TextCursorStyle::default(),
            Node {
                width: percent(100), padding: px(9).all(), border: px(2).all(),
                overflow: Overflow::clip(), ..default()
            },
            BorderColor::all(EDGE),
            BackgroundColor(Color::srgb(0.025, 0.04, 0.085)),
        )).id();
        let output = label(commands, panel, match id {
            "multiple_text_inputs" => ["Left", "Center", "Right"][i],
            "text_input" => "Not submitted",
            "ime_support" => "Waiting for IME events",
            "editable_text_filter" => "0 / 8",
            _ => "",
        });
        if id == "ime_support" {
            commands.entity(output).insert(TextFont {
                font: FontSource::sans_serif(),
                font_size: FontSize::Px(16.),
                ..default()
            });
        }
        let mut entity = commands.entity(field);
        match id {
            "editable_text_filter" => {
                entity.insert(EditableTextFilter::new(|c| c.is_ascii_hexdigit()))
                    .observe(live_output);
            }
            "multiple_text_inputs" => { entity.observe(live_output); }
            "multiline_text_input" => { entity.observe(scroll_lines); }
            "ime_support" => { entity.insert(Composition); }
            "virtual_keyboard" => keyboard(commands, panel, field),
            _ => {}
        }
        fields.push((field, output));
    }
    for (i, &(field, output)) in fields.iter().enumerate() {
        let submit = id == "text_input";
        let ime = id == "ime_support";
        commands.entity(field).insert(Field {
            next: fields[(i + 1) % count].0,
            prev: fields[(i + count - 1) % count].0,
            output,
        }).observe(move |mut on: On<FocusedInput<KeyboardInput>>,
                         keys: Res<ButtonInput<KeyCode>>,
                         mut focus: ResMut<InputFocus>,
                         mut inputs: Query<(&Field, &mut EditableText)>,
                         mut outputs: Query<&mut Text>| {
            if !on.input.state.is_pressed() { return; }
            let Ok((links, mut edit)) = inputs.get_mut(on.focused_entity) else { return };
            if edit.is_composing() { return; }
            match on.input.logical_key {
                Key::Tab if links.next != on.focused_entity => {
                    let reverse = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
                    focus.set(if reverse { links.prev } else { links.next }, FocusCause::Navigated);
                    on.propagate(false);
                }
                Key::Enter if !on.input.repeat && (submit || (ime && keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]))) => {
                    if let Ok(mut output) = outputs.get_mut(links.output) {
                        output.0 = edit.value().to_string();
                        edit.clear();
                    }
                    on.propagate(false);
                }
                _ => {}
            }
        }).observe(clear_focus);
    }
    let first = fields[0].0;
    commands.queue(move |world: &mut World| {
        if let Some(mut focus) = world.get_resource_mut::<InputFocus>() {
            focus.set(first, FocusCause::Auto);
        }
    });
    true
}

fn label(commands: &mut Commands, parent: Entity, text: &str) -> Entity {
    commands.spawn((
        ChildOf(parent),
        Text::new(text),
        TextFont { font_size: FontSize::Px(16.), ..default() },
        TextColor(INK),
        Node { max_height: px(48), overflow: Overflow::clip(), ..default() },
        Pickable::IGNORE,
    )).id()
}

fn clear_focus(on: On<Remove<Field>>, focus: Option<ResMut<InputFocus>>) {
    if let Some(mut focus) = focus.filter(|focus| focus.get() == Some(on.entity)) {
        focus.clear();
    }
}

fn field_borders(focus: Res<InputFocus>, mut fields: Query<(Entity, &mut BorderColor), With<Field>>) {
    for (entity, mut border) in &mut fields {
        border.set_if_neq(BorderColor::all(if focus.get() == Some(entity) { ACCENT } else { EDGE }));
    }
}

fn live_output(
    on: On<TextEditChange>,
    fields: Query<(&Field, &EditableText)>,
    mut outputs: Query<&mut Text>,
) {
    let Ok((field, edit)) = fields.get(on.event_target()) else { return };
    let Ok(mut output) = outputs.get_mut(field.output) else { return };
    let value = edit.value().to_string();
    output.0 = if let Some(max) = edit.max_characters {
        format!("{} / {max}", value.chars().count())
    } else {
        format!("Live value: {value}")
    };
}

fn ime_status(
    mut events: MessageReader<Ime>,
    focus: Res<InputFocus>,
    fields: Query<&Field, With<Composition>>,
    mut outputs: Query<&mut Text>,
) {
    for event in events.read() {
        let Some(field) = focus.get().and_then(|e| fields.get(e).ok()) else { continue };
        let Ok(mut output) = outputs.get_mut(field.output) else { continue };
        output.0 = match event {
            Ime::Preedit { value, cursor, .. } => format!("Preedit: {value}   /   Cursor: {cursor:?}"),
            Ime::Commit { value, .. } => format!("Committed: {value}"),
            Ime::Enabled { .. } => "IME enabled".into(),
            Ime::Disabled { .. } => "IME disabled".into(),
        };
    }
}

fn scroll_lines(mut on: On<PointerScroll>, mut inputs: Query<(&mut EditableText, &TextLayoutInfo)>) {
    let Ok((mut edit, layout)) = inputs.get_mut(on.entity) else { return };
    let scale = match on.unit {
        MouseScrollUnit::Line => 28.,
        MouseScrollUnit::Pixel => 1.,
    };
    let max = (layout.size.y - edit.viewport.size.y).max(0.);
    edit.viewport.offset.y = (edit.viewport.offset.y - on.y * scale).clamp(0., max);
    on.propagate(false);
}

fn keyboard(commands: &mut Commands, panel: Entity, field: Entity) {
    for row in ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm", " ⌫"] {
        let parent = commands.spawn((
            ChildOf(panel),
            Node { justify_content: JustifyContent::Center, column_gap: px(4), ..default() },
        )).id();
        for key in row.chars() {
            let button = commands.spawn((
                ChildOf(parent),
                Button,
                Node {
                    width: percent(if key == ' ' { 55 } else { 9 }),
                    height: px(36), justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center, ..default()
                },
                BackgroundColor(Color::srgb(0.15, 0.25, 0.38)),
            )).observe(move |_: On<Activate>, mut fields: Query<&mut EditableText>, mut focus: ResMut<InputFocus>| {
                let Ok(mut edit) = fields.get_mut(field) else { return };
                focus.set(field, FocusCause::Pressed);
                edit.queue_edit(if key == '⌫' {
                    TextEdit::Backspace
                } else {
                    TextEdit::Insert(key.to_string().into())
                });
            }).id();
            let caption = match key {
                ' ' => "Space".into(),
                '⌫' => "<-".into(),
                _ => key.to_string(),
            };
            label(commands, button, &caption);
        }
    }
}

fn viewport(world: &mut World, root: Entity) {
    let target = world.resource_mut::<Assets<Image>>().add(
        Image::new_target_texture(512, 384, TextureFormat::Rgba8UnormSrgb, None),
    );
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color: ACCENT, perceptual_roughness: 0.3, ..default()
    });
    let layer = RenderLayers::layer(27);
    let cube = world.spawn((
        ChildOf(root), Mesh3d(mesh), MeshMaterial3d(material), layer.clone(),
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, 0.4, 0.6, 0.)),
    )).observe(|on: On<PointerDrag>, mut transforms: Query<&mut Transform>| {
        if on.button != PointerButton::Primary { return; }
        if let Ok(mut transform) = transforms.get_mut(on.entity) {
            transform.rotate_y(on.delta.x * 0.02);
            transform.rotate_x(on.delta.y * 0.02);
        }
    }).id();
    world.spawn((
        ChildOf(root), layer.clone(),
        PointLight { intensity: 200_000., ..default() },
        Transform::from_xyz(2., 3., 4.),
    ));
    let camera = world.spawn((
        ChildOf(root), ViewCamera(cube), Camera3d::default(),
        Camera {
            order: -1,
            clear_color: ClearColorConfig::Custom(Color::srgb(0.055, 0.08, 0.14)),
            ..default()
        },
        RenderTarget::Image(target.into()), layer, Transform::from_xyz(0., 0., 2.6),
    )).id();
    world.spawn((
        ChildOf(root), ViewportNode::new(camera),
        Node {
            position_type: PositionType::Absolute, left: percent(20), top: percent(20),
            width: percent(60), height: percent(60), border: px(2).all(), ..default()
        },
        BorderColor::all(ACCENT),
    )).observe(|on: On<PointerDrag>, mut nodes: Query<&mut UiTransform>| {
        if on.button != PointerButton::Secondary { return; }
        if let Ok(mut node) = nodes.get_mut(on.entity) {
            node.translation = node.translation.try_add(Val2::px(on.delta.x, on.delta.y)).unwrap_or_default();
        }
    });
}

// Forward only the viewport's own rays; a global MeshPickingPlugin would also pick editor meshes.
fn viewport_hits(
    rays: Res<RayMap>,
    cameras: Query<(&ViewCamera, &Camera)>,
    mut cast: MeshRayCast,
    mut hits: MessageWriter<PointerHits>,
) {
    for (id, ray) in rays.iter() {
        let Ok((view, camera)) = cameras.get(id.camera) else { continue };
        let filter = |entity| entity == view.0;
        let settings = MeshRayCastSettings::default().with_filter(&filter);
        if let Some((entity, hit)) = cast.cast_ray(*ray, &settings).first() {
            let data = HitData::new(id.camera, hit.distance, Some(hit.point), Some(hit.normal));
            hits.write(PointerHits::new(id.pointer, vec![(*entity, data)], camera.order as f32));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_scoped_and_virtual_keys_queue_native_edits() {
        let mut world = World::new();
        world.init_resource::<InputFocus>();
        for (id, count) in [
            ("ime_support", 1),
            ("text_input", 2),
            ("editable_text_filter", 1),
            ("multiline_text_input", 1),
            ("multiple_text_inputs", 3),
            ("virtual_keyboard", 1),
        ] {
            let root = world.spawn(Node::default()).id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            assert_eq!(world.query::<&TextInput>().iter(&world).count(), count);
            let first = world.resource::<InputFocus>().get().unwrap();
            let edit = world.get::<EditableText>(first).unwrap();
            assert_eq!(edit.allow_newlines, matches!(id, "multiline_text_input" | "ime_support"));
            if id == "editable_text_filter" {
                assert_eq!(edit.max_characters, Some(8));
                assert!(world.get::<EditableTextFilter>(first).is_some());
            }
            if id == "virtual_keyboard" {
                let key = world.query_filtered::<Entity, With<Button>>().iter(&world).next().unwrap();
                world.trigger(Activate { entity: key });
                assert_eq!(world.get::<EditableText>(first).unwrap().pending_edits.len(), 1);
            }
            world.despawn(root);
            world.flush();
            assert_eq!(world.resource::<InputFocus>().get(), None);
            assert_eq!(world.query::<&ChildOf>().iter(&world).count(), 0);
        }
    }

    #[test]
    fn viewport_camera_and_cube_are_removed_with_root() {
        let mut world = World::new();
        world.init_resource::<bevy::picking::pointer::PointerMap>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        let root = world.spawn((Node::default(), Transform::default())).id();
        assert!(spawn("viewport_node", root, &mut world.commands()));
        world.flush();
        let camera = world.query::<&ViewportNode>().single(&world).unwrap().camera.unwrap();
        let cube = world.get::<ViewCamera>(camera).unwrap().0;
        assert!(world.get::<Mesh3d>(cube).is_some());
        assert!(matches!(world.get::<RenderTarget>(camera), Some(RenderTarget::Image(_))));
        world.despawn(root);
        world.flush();
        assert!(world.get_entity(camera).is_err());
        assert!(world.get_entity(cube).is_err());
    }
}
