//! Bevy 0.20 has TabList but not the upstream DockTree. Store the split
//! hierarchy on the sample panel, with one real TabList per leaf.
use super::*;
use crate::bevy_controls::ControlsBlocked;
use bevy::ui::RelativeCursorPosition;

enum Pane {
    Group { titles: Vec<&'static str>, active: usize },
    Split { axis: usize, ratio: f32, children: [usize; 2] },
}

fn group(titles: &[&'static str]) -> Pane {
    Pane::Group { titles: titles.to_vec(), active: 0 }
}

#[derive(Component)]
pub(super) struct Dock {
    panes: Vec<Pane>,
    last: usize,
    rebuild: bool,
}

impl Default for Dock {
    fn default() -> Self {
        use Pane::Split;
        Self {
            panes: vec![
                Split { axis: 0, ratio: 0.25, children: [1, 2] },
                Split { axis: 1, ratio: 0.5, children: [3, 4] },
                Split { axis: 0, ratio: 0.7, children: [5, 6] },
                group(&["Scene", "Layers"]), group(&["Assets"]),
                group(&["Viewport"]), group(&["Inspector"]),
            ],
            last: 3,
            rebuild: true,
        }
    }
}

impl Dock {
    fn first(&self, id: usize) -> usize {
        match self.panes[id] {
            Pane::Group { .. } => id,
            Pane::Split { children, .. } => self.first(children[0]),
        }
    }

    fn take(&mut self, id: usize, index: Option<usize>) -> Option<&'static str> {
        let Pane::Group { titles, active } = &mut self.panes[id] else { return None };
        let index = index.unwrap_or(*active);
        if index >= titles.len() { return None; }
        let title = titles.remove(index);
        *active = active.saturating_sub(usize::from(index < *active)).min(titles.len().saturating_sub(1));
        Some(title)
    }

    fn place(&mut self, id: usize, title: &'static str, pos: Vec2) {
        let axis = usize::from(pos.y.abs() > pos.x.abs());
        if pos[axis].abs() > 0.28 {
            let n = self.panes.len();
            let children = if pos[axis] < 0. { [n + 1, n] } else { [n, n + 1] };
            let old = std::mem::replace(&mut self.panes[id], Pane::Split { axis, ratio: 0.5, children });
            self.panes.extend([old, group(&[title])]);
            self.last = n + 1;
        } else if let Pane::Group { titles, active } = &mut self.panes[id] {
            *active = titles.len();
            titles.push(title);
            self.last = id;
        }
        self.rebuild = true;
    }

    // Repack after closing or moving a tab. Empty siblings surrender their
    // space to the surviving pane. Remap focus with the node indices.
    fn compact(&mut self) {
        fn copy(dock: &mut Dock, id: usize, out: &mut Vec<Pane>, last: &mut Option<usize>) -> Option<usize> {
            let pane = match std::mem::replace(&mut dock.panes[id], group(&[])) {
                Pane::Group { titles, .. } if titles.is_empty() => return None,
                Pane::Split { axis, ratio, children: [a, b] } => {
                    let a = copy(dock, a, out, last);
                    let b = copy(dock, b, out, last);
                    match (a, b) {
                        (Some(a), Some(b)) => Pane::Split { axis, ratio, children: [a, b] },
                        _ => return a.or(b),
                    }
                }
                leaf => leaf,
            };
            let i = out.len();
            if id == dock.last { *last = Some(i); }
            out.push(pane);
            Some(i)
        }
        let mut out = Vec::new();
        let mut last = None;
        copy(self, 0, &mut out, &mut last);
        if out.is_empty() { out.push(group(&[])); }
        // Children precede their parent in `out`; reverse to keep the root at 0.
        let end = out.len() - 1;
        out.reverse();
        for pane in &mut out {
            if let Pane::Split { children, .. } = pane {
                *children = children.map(|i| end - i);
            }
        }
        self.panes = out;
        self.last = last.map_or_else(|| self.first(0), |id| end - id);
        self.rebuild = true;
    }
}

#[derive(Component)]
pub(super) struct Group { owner: Entity, id: usize }

pub(super) fn spawn(c: &mut Commands, owner: Entity) {
    let dock = Dock { rebuild: false, ..default() };
    draw(c, owner, owner, &dock, 0, 1.);
    c.entity(owner).insert(dock);
}

fn draw(c: &mut Commands, owner: Entity, parent: Entity, dock: &Dock, id: usize, grow: f32) -> Entity {
    let node = Node {
        flex_basis: px(0), flex_grow: grow, min_width: px(0), min_height: px(0),
        overflow: Overflow::clip(),
        flex_direction: if matches!(dock.panes[id], Pane::Split { axis: 0, .. }) {
            FlexDirection::Row
        } else {
            FlexDirection::Column
        },
        ..default()
    };
    let pane = c.spawn((ChildOf(parent), node)).id();
    match dock.panes[id] {
        Pane::Group { ref titles, active } => {
            c.entity(pane).insert((
                Group { owner, id }, RelativeCursorPosition::default(),
                BackgroundColor(Color::srgb(0.09, 0.15, 0.21)),
            )).observe(drop_tab).observe(select_group);
            tabs(c, pane, titles, true, active);
        }
        Pane::Split { axis, ratio, children } => {
            let left = draw(c, owner, pane, dock, children[0], ratio);
            let handle = c.spawn((
                ChildOf(pane), Node { flex_basis: px(8), flex_shrink: 0., ..default() },
                BackgroundColor(Color::srgb(0.35, 0.48, 0.56)),
            )).id();
            let right = draw(c, owner, pane, dock, children[1], 1. - ratio);
            c.entity(handle).observe(move |on: On<PointerDrag>, sizes: Query<&ComputedNode>,
                mut nodes: Query<&mut Node>, mut docks: Query<&mut Dock>, blocked: Option<Res<ControlsBlocked>>| {
                if blocked.is_some_and(|b| b.0) { return; }
                let (Ok(size), Ok(mut dock), Ok([mut a, mut b])) =
                    (sizes.get(pane), docks.get_mut(owner), nodes.get_many_mut([left, right])) else { return };
                if dock.rebuild { return; }
                let Pane::Split { ratio, .. } = &mut dock.panes[id] else { return };
                let extent = size.size()[axis] * size.inverse_scale_factor() - 8.;
                if extent > 0. {
                    *ratio = (*ratio + on.delta[axis] / extent).clamp(0.1, 0.9);
                    a.flex_grow = *ratio;
                    b.flex_grow = 1. - *ratio;
                }
            });
        }
    }
    pane
}

fn select_group(on: On<PointerClick>, groups: Query<&Group>, mut docks: Query<&mut Dock>,
    blocked: Option<Res<ControlsBlocked>>) {
    if blocked.is_some_and(|b| b.0) { return; }
    let Ok(group) = groups.get(on.entity) else { return };
    if let Ok(mut dock) = docks.get_mut(group.owner) {
        if !dock.rebuild { dock.last = group.id; }
    }
}

fn drop_tab(
    on: On<PointerDragDrop>, groups: Query<(&Group, &RelativeCursorPosition)>,
    pages: Query<&ChildOf, With<Page>>, lists: Query<(&ChildOf, &Children), With<Pages>>,
    mut docks: Query<&mut Dock>, blocked: Option<Res<ControlsBlocked>>,
) {
    if blocked.is_some_and(|b| b.0) { return; }
    let Ok(list) = pages.get(on.dropped) else { return };
    let Ok((parent, children)) = lists.get(list.parent()) else { return };
    let (Ok((from, _)), Ok((to, pos))) = (groups.get(parent.parent()), groups.get(on.entity)) else { return };
    if from.owner != to.owner { return; }
    let Some(index) = children.iter().position(|id| id == on.dropped) else { return };
    let Ok(mut dock) = docks.get_mut(to.owner) else { return };
    let pos = pos.normalized.unwrap_or_default();
    if dock.rebuild || (from.id == to.id && (children.len() == 1 || pos.abs().max_element() <= 0.28)) { return; }
    if let Some(title) = dock.take(from.id, Some(index)) {
        dock.place(to.id, title, pos);
        dock.compact();
    }
}

pub(super) fn update(
    mut c: Commands, mut docks: Query<(Entity, &mut Dock)>, keys: Option<Res<ButtonInput<KeyCode>>>,
    groups: Query<&Group>, selected: Query<(&ChildOf, &Children, &widgets::SelectedTab), Changed<widgets::SelectedTab>>,
    blocked: Option<Res<ControlsBlocked>>,
) {
    if docks.is_empty() { return; }
    for (parent, children, active) in &selected {
        let Ok(group) = groups.get(parent.parent()) else { continue };
        let Ok((_, mut dock)) = docks.get_mut(group.owner) else { continue };
        if dock.rebuild { continue; }
        if let Pane::Group { active: index, .. } = &mut dock.panes[group.id] {
            if let Some(i) = children.iter().position(|id| Some(id) == active.0) {
                *index = i;
            }
        }
    }
    let keys = keys.filter(|_| !blocked.is_some_and(|b| b.0));
    for (owner, mut dock) in &mut docks {
        if let Some(keys) = &keys {
            let first = dock.first(0);
            if keys.just_pressed(KeyCode::KeyN) {
                let last = dock.last;
                dock.place(last, "Note", Vec2::ZERO);
            } else if keys.just_pressed(KeyCode::KeyS) {
                let center = dock.panes.iter().position(|pane| {
                    matches!(pane, Pane::Group { titles, .. } if titles.contains(&"Viewport"))
                }).unwrap_or(first);
                dock.place(center, "Preview", Vec2::X);
                dock.compact();
            } else if keys.just_pressed(KeyCode::KeyW) {
                dock.take(first, None);
                dock.compact();
            } else if keys.just_pressed(KeyCode::KeyR) {
                *dock = Dock::default();
            }
        }
        if dock.rebuild {
            c.entity(owner).despawn_children();
            draw(&mut c, owner, owner, &dock, 0, 1.);
            dock.rebuild = false;
        }
    }
}

#[test]
fn edge_drop_reflows_target_and_prunes_empty_groups() {
    let mut dock = Dock::default();
    let moved = dock.take(4, None).unwrap();
    dock.place(5, moved, Vec2::new(0., -0.45));
    dock.compact();
    assert_eq!(dock.panes.len(), 7);
    let Pane::Split { axis: 0, children, .. } = dock.panes[0] else { panic!() };
    assert!(matches!(dock.panes[children[0]], Pane::Group { .. }));
    let Pane::Split { children, .. } = dock.panes[children[1]] else { panic!() };
    let Pane::Split { axis: 1, ratio, children } = dock.panes[children[0]] else { panic!() };
    assert_eq!(ratio, 0.5);
    assert_eq!(dock.last, children[0]);
    assert_eq!(dock.take(children[0], None), Some("Assets"));
    assert_eq!(dock.take(children[1], None), Some("Viewport"));
}

#[test]
fn keyboard_rebuilds_real_lists_without_orphans_and_honors_focus() {
    let mut app = App::new();
    app.init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(ControlsBlocked(true))
        .add_systems(Update, update);
    let panel = app.world_mut().spawn(Node::default()).id();
    spawn(&mut app.world_mut().commands(), panel);
    app.world_mut().flush();
    let count = |world: &mut World| {
        let tabs = world.query::<&Page>().iter(world).count();
        let groups = world.query::<&Group>().iter(world).count();
        (tabs, groups)
    };
    for (key, expected) in [
        (KeyCode::KeyN, (5, 4)),
        (KeyCode::KeyN, (6, 4)),
        (KeyCode::KeyS, (7, 5)),
        (KeyCode::KeyW, (6, 5)),
        (KeyCode::KeyR, (5, 4)),
    ] {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(key);
        app.update();
        assert_eq!(count(app.world_mut()), expected);
        app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
    }
    app.world_mut().despawn(panel);
    assert_eq!(count(app.world_mut()), (0, 0));
}
