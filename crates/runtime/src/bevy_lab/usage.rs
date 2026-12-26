use super::cameras::{Fly, Screen};
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{CameraProjection, RenderTarget, visibility::{RenderLayers, VisibilitySystems, VisibleEntities}},
    core_pipeline::Skybox,
    input::keyboard::KeyboardInput,
    prelude::*,
    render::render_resource::TextureFormat,
    ui::RelativeCursorPosition,
};

const INK: Color = Color::srgb_u8(17, 26, 45);
const SLATE: Color = Color::srgb_u8(41, 60, 90);
const TEAL: Color = Color::srgb_u8(22, 119, 116);
const GOLD: Color = Color::srgb_u8(255, 187, 70);
const COLORS: [(&str, Color); 3] = [
    ("Ocean", TEAL),
    ("Ember", Color::srgb_u8(183, 67, 48)),
    ("Iris", Color::srgb_u8(102, 74, 185)),
];
const TRAITS: [(&str, [&str; 3]); 3] = [
    ("Name", ["Ash", "Rowan", "Fern"]),
    ("Origin", ["Forest", "Coast", "Desert"]),
    ("Class", ["Ranger", "Mage", "Bard"]),
];

#[derive(Component)]
enum Form {
    Menu { at: Option<Vec2>, color: usize },
    Search(String),
    Hero { traits: [usize; 3], confirmed: bool },
    Pulse { timer: Option<Timer>, casts: u32 },
    Clipboard(Editor),
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Tile,
    Paint(usize),
    Search,
    Result(usize),
    Cycle(usize),
    Confirm,
    Summary,
    Cast,
    Charge,
    Field(usize),
    Copy,
    Cut,
    Paste,
}

#[derive(Component)]
struct Row {
    action: Action,
    label: Entity,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(PostUpdate, mark_visible.after(VisibilitySystems::CheckVisibility));
    app.add_systems(
        Update,
        (
            (interact, refresh).chain().run_if(any_with_component::<Form>),
            setup_views.run_if(any_with_component::<FrustumDemo>),
            move_blocks.run_if(any_with_component::<Block>),
            snap_observer.run_if(any_with_component::<ObserverCamera>),
        ),
    );
}

fn rect(left: f32, top: f32, width: f32, height: f32) -> Node {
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

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let form = match id {
        "context_menu" => Form::Menu { at: None, color: 0 },
        "fuzzy_search" => Form::Search(String::new()),
        "character_creation" => Form::Hero { traits: [0; 3], confirmed: false },
        "cooldown" => Form::Pulse { timer: None, casts: 0 },
        "clipboard" => Form::Clipboard(Editor::new()),
        "debug_frustum_culling" => {
            commands.entity(root).insert(FrustumDemo);
            return true;
        }
        _ => return false,
    };
    let panel = commands.spawn((
        ChildOf(root),
        rect(9., 17., 82., 76.),
        BackgroundColor(INK),
        RelativeCursorPosition::default(),
    )).id();
    let mut row = |action: Action, node: Node| {
        let item = commands.spawn((
            ChildOf(panel),
            node,
            RelativeCursorPosition::default(),
            BackgroundColor(SLATE),
        )).id();
        let label = commands.spawn((
            ChildOf(item),
            Text::new(""),
            TextFont::from_font_size(17.),
            TextColor(Color::WHITE),
            Pickable::IGNORE,
        )).id();
        commands.entity(item).insert(Row { action, label });
    };
    match &form {
        Form::Menu { .. } => {
            row(Action::Tile, rect(20., 20., 60., 60.));
            for i in 0..COLORS.len() {
                row(Action::Paint(i), rect(0., 0., 29., 12.));
            }
        }
        Form::Search(_) => {
            row(Action::Search, rect(6., 5., 88., 14.));
            for i in 0..6 {
                row(Action::Result(i), rect(6., 23. + i as f32 * 12., 88., 11.));
            }
        }
        Form::Hero { .. } => {
            for i in 0..TRAITS.len() {
                row(Action::Cycle(i), rect(15., 7. + i as f32 * 17., 70., 14.));
            }
            row(Action::Confirm, rect(25., 62., 50., 13.));
            row(Action::Summary, rect(4., 79., 92., 16.));
        }
        Form::Pulse { .. } => {
            row(Action::Cast, rect(15., 30., 70., 23.));
            row(Action::Charge, rect(15., 57., 70., 5.));
            row(Action::Summary, rect(15., 68., 70., 12.));
        }
        Form::Clipboard(_) => {
            row(Action::Field(0), rect(5., 9., 90., 18.));
            row(Action::Field(1), rect(5., 31., 90., 18.));
            for (i, action) in [Action::Copy, Action::Cut, Action::Paste].into_iter().enumerate() {
                row(action, rect(5. + i as f32 * 31., 57., 28., 14.));
            }
            row(Action::Summary, rect(5., 76., 90., 17.));
        }
    }
    commands.entity(panel).insert(form);
    true
}

// Open only on a clipboard gesture. X11 needs the owner to stay alive after set_text.
enum Clipboard {
    Unopened,
    Platform(arboard::Clipboard),
    Local,
}

impl Clipboard {
    fn platform(&mut self) -> Option<&mut arboard::Clipboard> {
        if matches!(self, Self::Unopened) {
            *self = arboard::Clipboard::new()
                .map(Self::Platform)
                .unwrap_or(Self::Local);
        }
        match self {
            Self::Platform(clipboard) => Some(clipboard),
            _ => None,
        }
    }
}

// Selection and caret positions are character offsets, not byte offsets.
struct Editor {
    fields: [Vec<char>; 2],
    active: usize,
    anchor: usize,
    caret: usize,
    clipboard: Clipboard,
    fallback: String,
    status: &'static str,
}

impl Editor {
    fn new() -> Self {
        let source: Vec<_> = "Moonlit garden".chars().collect();
        Self {
            caret: source.len(),
            fields: [source, vec![]],
            active: 0,
            anchor: 0,
            clipboard: Clipboard::Unopened,
            fallback: String::new(),
            status: "Paste reads the system clipboard.",
        }
    }

    fn selection(&self) -> std::ops::Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn replace(&mut self, text: &[char]) {
        let range = self.selection();
        self.caret = range.start + text.len();
        self.anchor = self.caret;
        self.fields[self.active].splice(range, text.iter().copied());
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Field(i) => {
                self.active = i;
                self.anchor = 0;
                self.caret = self.fields[i].len();
            }
            Action::Copy | Action::Cut if self.anchor != self.caret => {
                self.fallback = self.fields[self.active][self.selection()].iter().collect();
                self.status = if self
                    .clipboard
                    .platform()
                    .is_some_and(|clipboard| clipboard.set_text(self.fallback.as_str()).is_ok())
                {
                    "Copied to system clipboard"
                } else {
                    // A failed write must not make the next paste insert stale system text.
                    self.clipboard = Clipboard::Local;
                    "System clipboard unavailable. Copied locally."
                };
                if action == Action::Cut {
                    self.replace(&[]);
                }
            }
            Action::Copy | Action::Cut => self.status = "Select text first",
            Action::Paste => self.paste(),
            _ => {}
        }
    }

    fn paste(&mut self) {
        let (text, status) = match self.clipboard.platform().map(arboard::Clipboard::get_text) {
            Some(Ok(text)) => (text, "Pasted from system clipboard"),
            Some(Err(arboard::Error::ContentNotAvailable)) => {
                self.status = "No text on system clipboard";
                return;
            }
            _ => (self.fallback.clone(), "Pasted from local clipboard"),
        };
        let chars: Vec<_> = text.chars().filter(|c| !c.is_control()).collect();
        if chars.is_empty() {
            self.status = "No text to paste";
            return;
        }
        self.replace(&chars);
        self.status = status;
    }

    fn key(&mut self, key: KeyCode, text: &str, ctrl: bool, shift: bool) {
        if ctrl {
            match key {
                KeyCode::KeyA => self.apply(Action::Field(self.active)),
                KeyCode::KeyC => self.apply(Action::Copy),
                KeyCode::KeyX => self.apply(Action::Cut),
                KeyCode::KeyV => self.apply(Action::Paste),
                _ => {}
            }
            return;
        }
        let len = self.fields[self.active].len();
        match key {
            KeyCode::Tab => self.apply(Action::Field(1 - self.active)),
            KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::Home | KeyCode::End => {
                self.caret = match key {
                    KeyCode::Home => 0,
                    KeyCode::End => len,
                    KeyCode::ArrowLeft => self.caret.saturating_sub(1),
                    _ => (self.caret + 1).min(len),
                };
                if !shift {
                    self.anchor = self.caret;
                }
            }
            KeyCode::Backspace | KeyCode::Delete => {
                if self.anchor == self.caret {
                    self.anchor = if key == KeyCode::Backspace {
                        self.caret.saturating_sub(1)
                    } else {
                        (self.caret + 1).min(len)
                    };
                }
                self.replace(&[]);
            }
            _ if !text.is_empty() => self.replace(&text.chars().collect::<Vec<_>>()),
            _ => {}
        }
    }

    fn display(&self, i: usize) -> String {
        let s = &self.fields[i];
        if self.active != i {
            return s.iter().collect();
        }
        let r = self.selection();
        let part = |chars: &[char]| chars.iter().collect::<String>();
        let marked = if r.is_empty() { "|".to_owned() } else { format!("[{}]", part(&s[r.clone()])) };
        format!("{}{}{}", part(&s[..r.start]), marked, part(&s[r.end..]))
    }
}

// Prefer an early start and a tight span, but allow skipped characters.
fn ranked(query: &str) -> Vec<&'static str> {
    const ITEMS: [&str; 10] = [
        "Apple", "Apricot", "Blackberry", "Blueberry", "Cherry",
        "Cranberry", "Dragon fruit", "Kiwi", "Orange", "Strawberry",
    ];
    let query = query.to_ascii_lowercase();
    let mut results = vec![];
    for name in ITEMS {
        let lower = name.to_ascii_lowercase();
        let mut from = 0;
        let mut cost = 0;
        let matched = query.chars().enumerate().all(|(i, c)| {
            let Some(skip) = lower[from..].find(c) else { return false };
            cost += skip * if i == 0 { 2 } else { 1 };
            from += skip + c.len_utf8();
            true
        });
        if matched {
            results.push((cost, name));
        }
    }
    results.sort_unstable();
    results.into_iter().map(|(_, name)| name).collect()
}

fn pulse(timer: &mut Option<Timer>, casts: &mut u32, delta: std::time::Duration, fire: bool) {
    if timer.as_mut().is_some_and(|t| t.tick(delta).is_finished()) {
        *timer = None;
    }
    if fire && timer.is_none() {
        *timer = Some(Timer::from_seconds(3., TimerMode::Once));
        *casts += 1;
    }
}

fn interact(
    blocked: Option<Res<ControlsBlocked>>,
    time: Option<Res<Time>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut events: Option<MessageReader<KeyboardInput>>,
    mut forms: Query<(Entity, &RelativeCursorPosition, &mut Form)>,
    rows: Query<(&ChildOf, &Row, &RelativeCursorPosition)>,
) {
    if blocked.is_some_and(|b| b.0) {
        if let Some(events) = &mut events {
            events.clear();
        }
        return;
    }
    let pressed = |button| mouse.as_ref().is_some_and(|m| m.just_pressed(button));
    let left = pressed(MouseButton::Left);
    let right = pressed(MouseButton::Right);
    let held = |pair: [KeyCode; 2]| keys.as_ref().is_some_and(|k| k.any_pressed(pair));
    let ctrl = held([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let shortcut = ctrl || held([KeyCode::SuperLeft, KeyCode::SuperRight]);
    let shift = held([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    for (panel, cursor, mut form) in &mut forms {
        if !left && !right && !matches!(&*form, Form::Pulse { .. }) {
            continue;
        }
        let hover = rows.iter()
            .filter(|(parent, _, pos)| parent.parent() == panel && pos.cursor_over())
            .map(|(_, row, _)| row.action)
            .max_by_key(|action| matches!(action, Action::Paint(_)));
        match &mut *form {
            Form::Menu { at, color } => {
                if left || right {
                    if left && at.is_some() {
                        if let Some(Action::Paint(i)) = hover {
                            *color = i;
                        }
                    }
                    *at = if right && hover == Some(Action::Tile) {
                        cursor.normalized.map(|p| (p + Vec2::splat(0.5)) * 100.)
                    } else {
                        None
                    };
                }
            }
            Form::Hero { traits, confirmed } if left => match hover {
                Some(Action::Cycle(i)) => {
                    traits[i] = (traits[i] + 1) % TRAITS[i].1.len();
                    *confirmed = false;
                }
                Some(Action::Confirm) => *confirmed = true,
                _ => {}
            },
            Form::Pulse { timer, casts } => {
                let fire = (left && hover == Some(Action::Cast))
                    || keys.as_ref().is_some_and(|k| k.just_pressed(KeyCode::Space));
                pulse(timer, casts, time.as_ref().map_or(default(), |t| t.delta()), fire);
            }
            Form::Clipboard(edit) if left => {
                if let Some(action) = hover {
                    edit.apply(action);
                }
            }
            _ => {}
        }
    }
    let Some(events) = &mut events else { return };
    for event in events.read().filter(|event| event.state.is_pressed()) {
        let text: String = event.text.as_deref().unwrap_or_default().chars()
            .filter(|c| !c.is_control()).collect();
        for (_, _, mut form) in &mut forms {
            match &mut *form {
                Form::Search(query) if !ctrl => match event.key_code {
                    KeyCode::Escape => query.clear(),
                    KeyCode::Backspace => { query.pop(); }
                    _ => query.push_str(&text),
                },
                Form::Clipboard(edit) if !(shortcut && event.repeat) => {
                    edit.key(event.key_code, &text, shortcut, shift);
                }
                _ => {}
            }
        }
    }
}

fn refresh(
    forms: Query<(Entity, &Form), Changed<Form>>,
    mut rows: Query<(&ChildOf, &Row, &mut Node, &mut BackgroundColor)>,
    mut labels: Query<&mut Text>,
) {
    for (panel, form) in &forms {
        let results = match form {
            Form::Search(q) => ranked(q),
            _ => vec![],
        };
        for (parent, row, mut node, mut bg) in &mut rows {
            if parent.parent() != panel {
                continue;
            }
            let mut tint = SLATE;
            let value = match (form, row.action) {
                (Form::Menu { color, .. }, Action::Tile) => {
                    tint = COLORS[*color].1;
                    format!("{}   /   Right-click", COLORS[*color].0)
                }
                (Form::Menu { at, .. }, Action::Paint(i)) => {
                    node.display = if at.is_some() { Display::Flex } else { Display::None };
                    if let Some(at) = at {
                        node.left = percent(at.x.min(71.));
                        node.top = percent(at.y.min(64.) + i as f32 * 12.);
                    }
                    tint = COLORS[i].1;
                    COLORS[i].0.to_owned()
                }
                (Form::Search(q), Action::Search) => {
                    tint = TEAL;
                    format!("Search:  {q}|")
                }
                (Form::Search(_), Action::Result(i)) => {
                    if results.is_empty() && i == 0 {
                        "No matches".to_owned()
                    } else if let Some(name) = results.get(i) {
                        format!("{}    {name}", i + 1)
                    } else {
                        tint = INK;
                        String::new()
                    }
                }
                (Form::Hero { traits, .. }, Action::Cycle(i)) => {
                    format!("{}:   {}    >", TRAITS[i].0, TRAITS[i].1[traits[i]])
                }
                (Form::Hero { .. }, Action::Confirm) => {
                    tint = TEAL;
                    "Confirm".to_owned()
                }
                (Form::Hero { traits: [n, o, c], confirmed }, Action::Summary) => {
                    tint = INK;
                    format!("{}: {} the {} from the {}", if *confirmed { "Created" } else { "Preview" },
                        TRAITS[0].1[*n], TRAITS[2].1[*c], TRAITS[1].1[*o])
                }
                (Form::Pulse { timer, .. }, Action::Cast) => {
                    if let Some(t) = timer {
                        format!("Recharging   {:.1} s", t.remaining_secs())
                    } else {
                        tint = TEAL;
                        "Pulse   /   Ready".to_owned()
                    }
                }
                (Form::Pulse { timer, .. }, Action::Charge) => {
                    node.width = percent(70. * timer.as_ref().map_or(1., Timer::fraction));
                    tint = GOLD;
                    String::new()
                }
                (Form::Pulse { casts, .. }, Action::Summary) => format!("Pulses fired: {casts}"),
                (Form::Clipboard(edit), Action::Field(i)) => {
                    if i == edit.active {
                        tint = TEAL;
                    }
                    format!("{}:   {}", ["Source", "Destination"][i], edit.display(i))
                }
                (Form::Clipboard(_), Action::Copy) => "Copy  Ctrl+C".to_owned(),
                (Form::Clipboard(_), Action::Cut) => "Cut  Ctrl+X".to_owned(),
                (Form::Clipboard(_), Action::Paste) => "Paste  Ctrl+V".to_owned(),
                (Form::Clipboard(edit), Action::Summary) => {
                    tint = INK;
                    edit.status.to_owned()
                }
                _ => continue,
            };
            if bg.0 != tint {
                bg.0 = tint;
            }
            if let Ok(mut text) = labels.get_mut(row.label) {
                if text.0 != value {
                    text.0 = value;
                }
            }
        }
    }
}

#[derive(Component)]
struct FrustumDemo;

#[derive(Component)]
struct Block(f32);

#[derive(Component)]
struct CullColors {
    camera: Entity,
    inside: Handle<StandardMaterial>,
    outside: Handle<StandardMaterial>,
}

#[derive(Component)]
struct ObserverCamera(Transform);

fn snap_observer(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut observers: Query<(&ObserverCamera, &mut Fly, &mut Transform)>,
) {
    let Some(keys) = keys.filter(|_| !blocked.is_some_and(|b| b.0)) else { return };
    for (observer, mut controller, mut transform) in &mut observers {
        *transform = if keys.just_pressed(KeyCode::Digit1) {
            observer.0
        } else if keys.just_pressed(KeyCode::Digit2) {
            Transform::from_xyz(0., 19., 1.).looking_at(Vec3::new(0., 0., 1.), Vec3::NEG_Z)
        } else {
            continue;
        };
        controller.stop();
    }
}

fn mark_visible(
    cameras: Query<&VisibleEntities>,
    mut blocks: Query<(Entity, &CullColors, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    for (entity, block, mut material) in &mut blocks {
        let Ok(visible) = cameras.get(block.camera) else { continue };
        let inside = visible.iter(std::any::TypeId::of::<Mesh3d>()).any(|id| *id == entity);
        let tint = if inside { &block.inside } else { &block.outside };
        if material.0 != *tint {
            material.0 = tint.clone();
        }
    }
}

const BLOCKS: usize = 28;
const EDGES: usize = 29;

fn setup_views(
    mut commands: Commands,
    roots: Query<Entity, With<FrustumDemo>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials)
    else {
        return;
    };
    for root in &roots {
        commands.entity(root).remove::<FrustumDemo>();
        // Both cameras see the same meshes. Only the observer sees the
        // projection edges; the tested camera uses Bevy's ordinary culling.
        let lens = PerspectiveProjection { far: 12., ..default() };
        let corners = lens.get_frustum_corners(-lens.near, -lens.far);
        let observer = Transform::from_xyz(8., 15., 7.)
            .looking_at(Vec3::new(0., 0., -7.), Vec3::Y);
        let camera = commands.spawn_empty().id();
        for (left, transform, layers, projection) in [
            (1., observer, RenderLayers::layer(BLOCKS).with(EDGES), PerspectiveProjection::default()),
            (51., Transform::default(), RenderLayers::layer(BLOCKS), lens),
        ] {
            let target = images.add(Image::new_target_texture(
                512, 512, TextureFormat::Rgba8UnormSrgb, None,
            ));
            let screen = commands.spawn((
                ChildOf(root),
                rect(left, 18., 48., 77.),
                ImageNode::new(target.clone()),
            )).id();
            let view = if layers.intersects(&RenderLayers::layer(EDGES)) {
                commands.entity(screen).insert((Screen, RelativeCursorPosition::default()));
                let status = commands.spawn((ChildOf(root), Text::new(""), Visibility::Hidden)).id();
                commands.spawn((ObserverCamera(transform), Fly::new(screen, status))).id()
            } else {
                camera
            };
            commands.entity(view).insert((
                ChildOf(root),
                Camera3d::default(),
                Camera {
                    order: -20,
                    clear_color: ClearColorConfig::Custom(INK),
                    ..default()
                },
                RenderTarget::Image(target.into()),
                Skybox::default(),
                Projection::Perspective(projection),
                layers,
                transform,
            ));
        }
        let cube = meshes.add(Cuboid::default());
        let mut material = |base_color| {
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color,
                unlit: true,
                ..default()
            }))
        };
        let wire = material(GOLD);
        for i in 0..4 {
            let j = (i + 1) % 4;
            for (start, end) in [(i, j), (i + 4, j + 4), (i, i + 4)] {
                let a = Vec3::from(corners[start]);
                let b = Vec3::from(corners[end]);
                commands.spawn((
                    ChildOf(root),
                    RenderLayers::layer(EDGES),
                    Mesh3d(cube.clone()),
                    wire.clone(),
                    Transform::from_translation((a + b) * 0.5)
                        .with_scale(Vec3::new(0.05, 0.05, a.distance(b)))
                        .with_rotation(Quat::from_rotation_arc(Vec3::Z, (b - a).normalize())),
                ));
            }
        }
        let inside = material(Color::srgb(0.15, 0.95, 0.35)).0;
        let outside = material(Color::srgb(0.98, 0.2, 0.15)).0;
        let shapes = [
            cube,
            meshes.add(Sphere::new(0.7)),
            meshes.add(Cylinder::new(0.55, 1.4)),
            meshes.add(Capsule3d::new(0.42, 0.8)),
            meshes.add(Torus::new(0.35, 0.72)),
        ];
        for (i, mesh) in shapes.into_iter().enumerate() {
            commands.spawn((
                ChildOf(root),
                Block(i as f32 * std::f32::consts::TAU / 5.),
                CullColors { camera, inside: inside.clone(), outside: outside.clone() },
                RenderLayers::layer(BLOCKS),
                Mesh3d(mesh),
                MeshMaterial3d(outside.clone()),
                Transform::default(),
            ));
        }
    }
}

fn move_blocks(
    time: Option<Res<Time>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut blocks: Query<(&mut Block, &mut Transform)>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let Some(time) = time else { return };
    for (mut phase, mut transform) in &mut blocks {
        phase.0 += time.delta_secs() * 0.7;
        transform.translation = Vec3::new(phase.0.sin() * 6., 0., phase.0.cos() * 5. - 7.);
        transform.rotation = Quat::from_rotation_y(phase.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn culling_uses_the_test_camera_not_the_observer_and_snaps_respect_focus() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(ControlsBlocked(true))
            .add_systems(Update, (mark_visible, snap_observer));
        let world = app.world_mut();
        let start = Transform::from_xyz(8., 15., 7.);
        let camera = world.spawn(VisibleEntities::default()).id();
        let observer = world.spawn((
            VisibleEntities::default(), ObserverCamera(start), start,
            Fly::new(Entity::PLACEHOLDER, Entity::PLACEHOLDER),
        )).id();
        let mut assets = Assets::<StandardMaterial>::default();
        let inside = assets.add(Color::WHITE);
        let outside = assets.add(Color::BLACK);
        let subject = world.spawn((
            CullColors { camera, inside: inside.clone(), outside: outside.clone() },
            MeshMaterial3d(inside.clone()),
        )).id();
        let class = std::any::TypeId::of::<Mesh3d>();
        world.get_mut::<VisibleEntities>(observer).unwrap().push(subject, class);
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Digit2);
        app.update();
        let world = app.world_mut();
        assert_eq!(world.get::<MeshMaterial3d<StandardMaterial>>(subject).unwrap().0, outside);
        assert_eq!(*world.get::<Transform>(observer).unwrap(), start);
        world.get_mut::<VisibleEntities>(camera).unwrap().push(subject, class);
        world.resource_mut::<ControlsBlocked>().0 = false;
        app.update();
        let world = app.world_mut();
        assert_eq!(world.get::<MeshMaterial3d<StandardMaterial>>(subject).unwrap().0, inside);
        assert_eq!(world.get::<Transform>(observer).unwrap().translation.y, 19.);
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Digit1);
        app.update();
        assert_eq!(*app.world().get::<Transform>(observer).unwrap(), start);
    }

    #[test]
    fn search_accepts_gaps_but_preserves_letter_order() {
        assert_eq!(ranked("bKy"), ["Blackberry"]);
        assert_eq!(ranked("ber")[0], "Blueberry");
        assert!(ranked("ykb").is_empty());
    }

    #[test]
    fn cooldown_ignores_early_repeats() {
        use std::time::Duration;
        let (mut timer, mut count) = (None, 0);
        pulse(&mut timer, &mut count, Duration::ZERO, true);
        pulse(&mut timer, &mut count, Duration::from_secs(2), true);
        assert_eq!(count, 1);
        pulse(&mut timer, &mut count, Duration::from_secs(1), true);
        assert_eq!(count, 2);
    }

    #[test]
    fn selection_and_empty_copy_or_cut_do_not_open_the_clipboard() {
        let mut editor = Editor::new();
        editor.key(KeyCode::KeyA, "", true, false);
        assert_eq!(editor.display(0), "[Moonlit garden]");
        editor.key(KeyCode::KeyA, "åbc", false, false);
        editor.apply(Action::Copy);
        editor.apply(Action::Cut);
        assert!(matches!(editor.clipboard, Clipboard::Unopened));
        assert!(editor.fallback.is_empty());
        assert_eq!(editor.fields[0], ['å', 'b', 'c']);
    }

    #[test]
    fn local_fallback_round_trips_a_reversed_unicode_selection() {
        let mut editor = Editor::new();
        editor.clipboard = Clipboard::Local;
        editor.apply(Action::Paste);
        assert_eq!(editor.display(0), "[Moonlit garden]");
        editor.key(KeyCode::KeyA, "aβ🌙", false, false);
        editor.key(KeyCode::ArrowLeft, "", false, true);
        editor.key(KeyCode::KeyC, "", true, false);
        assert_eq!(editor.fallback, "🌙");
        assert_eq!(editor.display(0), "aβ[🌙]");
        editor.key(KeyCode::ArrowLeft, "", false, true);
        editor.apply(Action::Cut);
        assert_eq!(editor.fields[0], ['a']);
        editor.apply(Action::Field(1));
        editor.key(KeyCode::KeyV, "", true, false);
        assert_eq!(editor.fields[1], ['β', '🌙']);
        assert!(Editor::new().fallback.is_empty());
    }

    #[test]
    fn clipboard_panel_never_previews_text_or_pastes_a_blocked_click() {
        let mut app = App::new();
        plugin(&mut app);
        app.insert_resource(ControlsBlocked(true));
        let mut mouse = ButtonInput::default();
        mouse.press(MouseButton::Left);
        app.insert_resource(mouse);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(spawn("clipboard", root, &mut world.commands()));
        world.flush();
        for mut form in world.query::<&mut Form>().iter_mut(world) {
            if let Form::Clipboard(editor) = &mut *form {
                editor.clipboard = Clipboard::Local;
                editor.fallback = "private text".into();
            }
        }
        for (row, mut pos) in world.query::<(&Row, &mut RelativeCursorPosition)>().iter_mut(world) {
            pos.cursor_over = row.action == Action::Paste;
        }
        for expected in [0, 1] {
            app.update();
            let world = app.world_mut();
            // After the explicit paste only the destination field may show the text.
            let visible = world.query::<&Text>().iter(world)
                .filter(|label| label.0.contains("private text"))
                .count();
            assert_eq!(visible, expected);
            world.resource_mut::<ControlsBlocked>().0 = false;
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "writes the system clipboard; use env -u WAYLAND_DISPLAY xvfb-run -a"]
    fn clipboard_x11_round_trip() {
        use std::{env, process::Command};

        assert!(env::var_os("DISPLAY").is_some());
        assert!(env::var_os("WAYLAND_DISPLAY").is_none());
        let mut editor = Editor::new();
        // arboard shares one X11 owner within a process. A separate process must
        // be able to request the selection after the initiating gesture returns.
        const PEER: &str = "ARCANA_TEST_X11_EXPECTED";
        if let Ok(expected) = env::var(PEER) {
            editor.apply(Action::Field(1));
            editor.apply(Action::Paste);
            assert_eq!(editor.fields[1].iter().collect::<String>(), expected);
            return;
        }
        let check_peer = |expected: &str| {
            let result = Command::new(env::current_exe().unwrap())
                .args(["--ignored", "clipboard_x11_round_trip"])
                .env(PEER, expected)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
        };

        editor.key(KeyCode::KeyA, "aβ🌙", false, false);
        editor.key(KeyCode::ArrowLeft, "", false, true);
        editor.apply(Action::Copy);
        check_peer("🌙");
        editor.key(KeyCode::ArrowLeft, "", false, true);
        editor.key(KeyCode::KeyX, "", true, false);
        check_peer("β🌙");
        assert_eq!(editor.fields[0], ['a']);
        editor.apply(Action::Field(1));
        editor.key(KeyCode::KeyV, "", true, false);
        assert_eq!(editor.fields[1], ['β', '🌙']);
    }

    #[test]
    fn forms_are_scoped_and_ignore_blocked_clicks() {
        let mut app = App::new();
        plugin(&mut app);
        app.insert_resource(ControlsBlocked(true));
        let mut mouse = ButtonInput::default();
        mouse.press(MouseButton::Left);
        app.insert_resource(mouse);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        for id in ["character_creation", "context_menu", "clipboard", "cooldown", "fuzzy_search", "debug_frustum_culling"] {
            assert!(spawn(id, root, &mut world.commands()));
        }
        assert!(!spawn("other", root, &mut world.commands()));
        world.flush();
        for (row, mut pos) in world.query::<(&Row, &mut RelativeCursorPosition)>().iter_mut(world) {
            pos.cursor_over = row.action == Action::Cycle(0);
        }
        for expected in [0, 1] {
            app.update();
            let world = app.world_mut();
            let first = world.query::<&Form>().iter(world).find_map(|form| match form {
                Form::Hero { traits, .. } => Some(traits[0]),
                _ => None,
            });
            assert_eq!(first, Some(expected));
            world.resource_mut::<ControlsBlocked>().0 = false;
        }
        let world = app.world_mut();
        world.despawn(root);
        assert_eq!(world.query::<&Row>().iter(world).count(), 0);
        assert_eq!(world.query::<&Form>().iter(world).count(), 0);
    }
}
