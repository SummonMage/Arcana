//! Each lab owns its state schedules. Dropping its root drops the world, including
//! pending transitions; nothing is registered on the editor's StateTransition.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    app::Main,
    camera::{visibility::RenderLayers, RenderTarget},
    ecs::schedule::ScheduleLabel,
    prelude::*,
    render::render_resource::TextureFormat,
    state::app::StatesPlugin,
    ui_widgets::{Activate, Button},
};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Basic,
    Sub,
    Computed,
    Custom,
    Scoped,
}

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Screen {
    #[default]
    Menu,
    Game,
}

#[derive(SubStates, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[source(Screen = Screen::Game)]
enum Pause {
    #[default]
    Running,
    Paused,
}

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Mode {
    #[default]
    Menu,
    Game {
        paused: bool,
        turbo: bool,
    },
}

impl ComputedStates for Play {
    type SourceStates = Mode;
    // A turbo toggle must not reset the player or recreate the tutorial.
    const ALLOW_SAME_STATE_TRANSITIONS: bool = false;

    fn compute(mode: Mode) -> Option<Self> {
        match mode {
            Mode::Menu => None,
            Mode::Game { paused: true, .. } => Some(Self::Paused),
            Mode::Game { paused: false, .. } => Some(Self::Playing),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Play {
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct InGame;

impl ComputedStates for InGame {
    type SourceStates = Mode;
    const ALLOW_SAME_STATE_TRANSITIONS: bool = false;
    fn compute(mode: Mode) -> Option<Self> {
        matches!(mode, Mode::Game { .. }).then_some(Self)
    }
}

#[derive(States, Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Page {
    #[default]
    A,
    B,
    C(u8),
}

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct ExitGame;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct EnterGame;

#[derive(Resource, Default)]
struct Runs {
    enters: u32,
    exits: u32,
    ordinary: u32,
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Menu,
    Player,
    Paused,
    Tutorial,
    Restart,
    Page(Page, bool),
}

#[derive(Component)]
struct Demo {
    world: World,
    case: Case,
    // Private, state-scoped entity -> rendered child in the host world.
    views: Vec<(Entity, Entity)>,
    activate: bool,
    position: Vec2,
    timer: Timer,
}

#[derive(Component)]
struct Status(Entity);

const LAYER: RenderLayers = RenderLayers::layer(27);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, update);
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let case = match id {
        "states" => Case::Basic,
        "sub_states" => Case::Sub,
        "computed_states" => Case::Computed,
        "custom_transitions" => Case::Custom,
        "state_scoped" => Case::Scoped,
        _ => return false,
    };
    commands.entity(root).insert(Demo::new(case));
    commands.spawn((
        ChildOf(root),
        Status(root),
        Node {
            position_type: PositionType::Absolute,
            top: percent(4),
            left: percent(5),
            ..default()
        },
        Text::default(),
        TextFont::from_font_size(18.),
        Pickable::IGNORE,
    ));
    if case != Case::Scoped {
        commands.queue(move |world: &mut World| {
            if world.get::<Demo>(root).is_none() {
                return;
            }
            let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
                return;
            };
            let target = images.add(Image::new_target_texture(
                800,
                350,
                TextureFormat::Rgba8UnormSrgb,
                None,
            ));
            world.spawn((
                ChildOf(root),
                Camera2d,
                Camera {
                    order: -1,
                    clear_color: ClearColorConfig::Custom(Color::srgb(0.045, 0.085, 0.14)),
                    ..default()
                },
                RenderTarget::Image(target.clone().into()),
                LAYER,
            ));
            world.spawn((
                ChildOf(root),
                Node {
                    position_type: PositionType::Absolute,
                    top: percent(14),
                    left: percent(5),
                    width: percent(90),
                    height: percent(70),
                    ..default()
                },
                ImageNode::new(target),
                Pickable::IGNORE,
            ));
        });
    }
    true
}

fn scoped<S: States + Copy>(app: &mut App, state: S, part: Part) {
    app.add_systems(OnEnter(state), move |mut commands: Commands| {
        commands.spawn((part, DespawnOnExit(state)));
    });
}

fn exit_game(In(event): In<Option<StateTransitionEvent<Screen>>>, world: &mut World) {
    if event.and_then(|e| e.exited) == Some(Screen::Game) {
        world.run_schedule(ExitGame);
    }
}

fn enter_game(In(event): In<Option<StateTransitionEvent<Screen>>>, world: &mut World) {
    if event.and_then(|e| e.entered) == Some(Screen::Game) {
        world.run_schedule(EnterGame);
    }
}

fn custom(app: &mut App) {
    // Like Bevy's custom_transitions, deliberately ignore the identity filter
    // of OnEnter/OnExit, but retain the ordering of their schedule sets.
    app.init_resource::<Runs>()
        .add_systems(
            StateTransition,
            (
                last_transition::<Screen>
                    .pipe(exit_game)
                    .in_set(ExitSchedules::<Screen>::default()),
                last_transition::<Screen>
                    .pipe(enter_game)
                    .in_set(EnterSchedules::<Screen>::default()),
            ),
        )
        .add_systems(OnEnter(Screen::Game), |mut runs: ResMut<Runs>| {
            runs.ordinary += 1;
        })
        .add_systems(
            ExitGame,
            |mut commands: Commands, parts: Query<(Entity, &Part)>, mut runs: ResMut<Runs>| {
                runs.exits += 1;
                for (entity, part) in &parts {
                    if matches!(part, Part::Player | Part::Restart) {
                        commands.entity(entity).despawn();
                    }
                }
            },
        )
        .add_systems(
            EnterGame,
            |mut commands: Commands, mut runs: ResMut<Runs>| {
                runs.enters += 1;
                commands.spawn(Part::Player);
                commands.spawn(Part::Restart);
            },
        );
}

impl Demo {
    fn new(case: Case) -> Self {
        let mut app = App::new();
        app.add_plugins(StatesPlugin);
        match case {
            Case::Scoped => {
                app.init_state::<Page>();
                for page in [Page::A, Page::B, Page::C(1)] {
                    scoped(&mut app, page, Part::Page(page, true));
                    app.add_systems(OnExit(page), move |mut commands: Commands| {
                        commands.spawn((Part::Page(page, false), DespawnOnEnter(page)));
                    });
                }
            }
            Case::Computed => {
                app.init_state::<Mode>()
                    .add_computed_state::<InGame>()
                    .add_computed_state::<Play>();
                scoped(&mut app, Mode::Menu, Part::Menu);
                scoped(&mut app, InGame, Part::Player);
                scoped(&mut app, Play::Playing, Part::Tutorial);
                scoped(&mut app, Play::Paused, Part::Paused);
            }
            _ => {
                app.init_state::<Screen>();
                scoped(&mut app, Screen::Menu, Part::Menu);
                if case == Case::Custom {
                    custom(&mut app);
                } else {
                    scoped(&mut app, Screen::Game, Part::Player);
                }
                if case == Case::Sub {
                    app.add_sub_state::<Pause>();
                    scoped(&mut app, Pause::Paused, Part::Paused);
                }
            }
        }
        app.update();
        Self {
            world: std::mem::take(app.world_mut()),
            case,
            views: Vec::new(),
            activate: false,
            position: Vec2::ZERO,
            timer: Timer::from_seconds(1., TimerMode::Repeating),
        }
    }

    fn state<S: States + Copy>(&self) -> Option<S> {
        self.world.get_resource::<State<S>>().map(|s| *s.get())
    }

    fn set<S: bevy::state::state::FreelyMutableState>(&mut self, value: S) {
        self.world.resource_mut::<NextState<S>>().set(value);
    }

    fn tick(&mut self, keys: &ButtonInput<KeyCode>, delta: Duration) {
        let activate = std::mem::take(&mut self.activate);
        let start = activate || keys.just_pressed(KeyCode::Enter);
        let menu = keys.any_just_pressed([KeyCode::Escape, KeyCode::Backspace]);
        let pause = keys.just_pressed(KeyCode::Space);
        let turbo = keys.just_pressed(KeyCode::KeyT);
        match self.case {
            Case::Scoped => {
                if self.timer.tick(delta).just_finished() {
                    self.set(match self.state::<Page>().unwrap() {
                        Page::A => Page::B,
                        Page::B => Page::C(1),
                        Page::C(_) => Page::A,
                    });
                }
            }
            Case::Computed => match self.state::<Mode>().unwrap() {
                Mode::Menu if start => self.set(Mode::Game {
                    paused: false,
                    turbo: false,
                }),
                Mode::Game { .. } if menu => self.set(Mode::Menu),
                Mode::Game {
                    paused,
                    turbo: fast,
                } if pause || turbo => {
                    self.set(Mode::Game {
                        paused: paused ^ pause,
                        turbo: fast ^ turbo,
                    });
                }
                _ => {}
            },
            _ => match self.state::<Screen>().unwrap() {
                Screen::Menu if start => self.set(Screen::Game),
                Screen::Game if menu => self.set(Screen::Menu),
                Screen::Game if self.case == Case::Sub && pause => {
                    self.set(match self.state::<Pause>().unwrap() {
                        Pause::Running => Pause::Paused,
                        Pause::Paused => Pause::Running,
                    });
                }
                Screen::Game
                    if self.case == Case::Custom && (activate || keys.just_pressed(KeyCode::KeyR)) =>
                {
                    // Emit the identity event but suppress ordinary OnEnter/OnExit.
                    self.world
                        .resource_mut::<NextState<Screen>>()
                        .set_if_different(Screen::Game);
                }
                _ => {}
            },
        }
        self.world.run_schedule(Main);
        self.world.clear_trackers();
        let moving = match self.case {
            Case::Scoped => return,
            Case::Sub => self.state() == Some(Pause::Running),
            Case::Computed => self.state() == Some(Play::Playing),
            _ => self.state() == Some(Screen::Game),
        };
        if self.state() == Some(Screen::Menu)
            || self.state() == Some(Mode::Menu)
            || (self.case == Case::Custom && (activate || keys.just_pressed(KeyCode::KeyR)))
        {
            self.position = Vec2::ZERO;
        }
        if moving {
            let axis = |key| u8::from(keys.pressed(key)) as f32;
            let direction = Vec2::new(
                axis(KeyCode::ArrowRight) - axis(KeyCode::ArrowLeft),
                axis(KeyCode::ArrowUp) - axis(KeyCode::ArrowDown),
            );
            let speed = if matches!(self.state(), Some(Mode::Game { turbo: true, .. })) {
                300.
            } else {
                100.
            };
            let bounds = Vec2::new(360., 135.);
            self.position = (self.position
                + direction.normalize_or_zero() * speed * delta.as_secs_f32())
            .clamp(-bounds, bounds);
        }
    }

    fn status(&self) -> String {
        match self.case {
            Case::Scoped => format!("State: {:?}    •    A → B → C(1)    /    1 second", self.state::<Page>().unwrap()),
            Case::Computed => format!(
                "{:?}    •    InGame: {}    •    Play: {:?}",
                self.state::<Mode>().unwrap(), self.state::<InGame>().is_some(), self.state::<Play>()
            ),
            Case::Sub => format!("{:?}    •    Pause substate: {:?}", self.state::<Screen>().unwrap(), self.state::<Pause>()),
            Case::Custom => {
                let runs = self.world.resource::<Runs>();
                format!("{:?}    •    OnEnter {}    /    Custom enter {}    /    Custom exit {}",
                    self.state::<Screen>().unwrap(), runs.ordinary, runs.enters, runs.exits)
            }
            Case::Basic => format!("Screen: {:?}    •    Arrows move    /    Backspace for menu", self.state::<Screen>().unwrap()),
        }
    }
}

fn view(commands: &mut Commands, root: Entity, part: Part) -> Entity {
    if part == Part::Player {
        return commands.spawn((
            ChildOf(root),
            LAYER,
            Sprite::from_color(Color::srgb(0.16, 0.83, 0.78), Vec2::splat(44.)),
            Transform::default(),
            children![(
                LAYER,
                Sprite::from_color(Color::srgb(0.96, 0.88, 0.49), Vec2::new(20., 9.)),
                Transform::from_xyz(9., 6., 1.),
            )],
        )).id();
    }
    let (text, top, active) = match part {
        Part::Menu => ("Play   [Enter]".into(), 42., true),
        Part::Restart => ("Restart   [R]".into(), 66., true),
        Part::Tutorial => ("Arrows move   /   T turbo   /   Space pauses".into(), 17., false),
        Part::Paused => ("Paused   /   Space to resume".into(), 42., false),
        Part::Page(page, current) => {
            let top = match page {
                Page::A => 21.,
                Page::B => 41.,
                Page::C(_) => 61.,
            };
            let scope = if current { "In state   •   DespawnOnExit" } else { "Outside state   •   DespawnOnEnter" };
            (format!("{page:?}   /   {scope}"), top, current)
        }
        Part::Player => unreachable!(),
    };
    let mut entity = commands.spawn((
        ChildOf(root),
        Node {
            position_type: PositionType::Absolute,
            top: percent(top),
            left: percent(17),
            width: percent(66),
            padding: UiRect::axes(px(12), px(10)),
            justify_content: JustifyContent::Center,
            border_radius: BorderRadius::all(px(8)),
            ..default()
        },
        ZIndex(2),
        BackgroundColor(if active { Color::srgb(0.035, 0.42, 0.42) } else { Color::srgb(0.12, 0.2, 0.29) }),
        children![(Text::new(text), TextFont::from_font_size(19.), Pickable::IGNORE)],
    ));
    if matches!(part, Part::Menu | Part::Restart) {
        entity.insert(Button).observe(
            move |_: On<Activate>, blocked: Option<Res<ControlsBlocked>>, mut demos: Query<&mut Demo>| {
                if !blocked.is_some_and(|b| b.0) {
                    if let Ok(mut demo) = demos.get_mut(root) {
                        demo.activate = true;
                    }
                }
            },
        );
    }
    entity.id()
}

fn update(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    blocked: Option<Res<ControlsBlocked>>,
    mut demos: Query<(Entity, &mut Demo)>,
    mut statuses: Query<(&Status, &mut Text)>,
    mut sprites: Query<&mut Transform, With<Sprite>>,
) {
    for (root, mut demo) in &mut demos {
        let demo = &mut *demo;
        if blocked.as_ref().is_some_and(|b| b.0) {
            demo.activate = false;
        } else {
            demo.tick(&keys, time.delta());
        }
        demo.views.retain(|&(inner, outer)| {
            if demo.world.get::<Part>(inner).is_some() {
                true
            } else {
                commands.entity(outer).despawn();
                false
            }
        });
        for entity in demo.world.iter_entities() {
            let Some(&part) = entity.get::<Part>() else { continue };
            if let Some(&(_, outer)) = demo.views.iter().find(|(inner, _)| *inner == entity.id()) {
                if part == Part::Player {
                    if let Ok(mut transform) = sprites.get_mut(outer) {
                        transform.translation = demo.position.extend(0.);
                    }
                }
            } else {
                demo.views.push((entity.id(), view(&mut commands, root, part)));
            }
        }
        for (status, mut text) in &mut statuses {
            if status.0 == root {
                let value = demo.status();
                if text.0 != value {
                    text.0 = value;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(demo: &mut Demo, keys: &[KeyCode]) {
        let mut input = ButtonInput::default();
        for &key in keys {
            input.press(key);
        }
        demo.tick(&input, Duration::from_millis(100));
    }

    fn part(demo: &Demo, part: Part) -> Option<Entity> {
        let mut matches = demo
            .world
            .iter_entities()
            .filter(|entity| entity.get::<Part>() == Some(&part));
        let first = matches.next().map(|entity| entity.id());
        assert!(matches.next().is_none(), "duplicate {part:?}");
        first
    }

    #[test]
    fn play_pause_and_menu_cleanup_are_local() {
        use KeyCode::{ArrowRight, Backspace, Enter, KeyT, Space};
        for case in [Case::Basic, Case::Sub, Case::Computed] {
            let mut demo = Demo::new(case);
            let menu = part(&demo, Part::Menu).unwrap();
            press(&mut demo, &[Enter, ArrowRight]);
            assert!(demo.world.get::<Part>(menu).is_none());
            let player = part(&demo, Part::Player).unwrap();
            assert!(demo.position.x > 0.);
            if case != Case::Basic {
                let before = demo.position;
                press(&mut demo, &[Space, ArrowRight]);
                assert_eq!(demo.position, before);
                assert!(part(&demo, Part::Paused).is_some());
                assert!(part(&demo, Part::Tutorial).is_none());
                if case == Case::Sub {
                    assert_eq!(demo.state(), Some(Pause::Paused));
                } else {
                    assert_eq!(demo.state(), Some(Play::Paused));
                    assert_eq!(demo.state(), Some(InGame));
                    press(&mut demo, &[Space, KeyT, ArrowRight]);
                    assert!(demo.position.x > 2. * before.x);
                    assert!(part(&demo, Part::Tutorial).is_some());
                    press(&mut demo, &[Space]);
                }
                assert_eq!(part(&demo, Part::Player), Some(player));
            }
            press(&mut demo, &[Backspace]);
            assert!(demo.world.get::<Part>(player).is_none());
            assert_eq!(demo.state::<Pause>(), None);
            assert_eq!(demo.state::<InGame>(), None);
            assert_eq!(demo.state::<Play>(), None);
            assert!(part(&demo, Part::Paused).is_none());
            assert_ne!(part(&demo, Part::Menu).unwrap(), menu);
        }
    }

    #[test]
    fn identity_reruns_only_the_custom_schedules() {
        let mut demo = Demo::new(Case::Custom);
        demo.activate = true;
        press(&mut demo, &[KeyCode::ArrowRight]);
        let player = part(&demo, Part::Player).unwrap();
        press(&mut demo, &[KeyCode::KeyR]);
        let runs = demo.world.resource::<Runs>();
        assert_eq!((runs.ordinary, runs.enters, runs.exits), (1, 2, 1));
        assert_eq!(demo.position, Vec2::ZERO);
        assert_ne!(part(&demo, Part::Player).unwrap(), player);
        press(&mut demo, &[KeyCode::Escape]);
        assert!(part(&demo, Part::Restart).is_none());
    }

    #[test]
    fn scoped_rows_live_until_their_opposite_transition() {
        let mut demo = Demo::new(Case::Scoped);
        for current in [Page::B, Page::C(1), Page::A, Page::B] {
            demo.tick(&ButtonInput::default(), Duration::from_secs(1));
            assert_eq!(demo.state(), Some(current));
            assert!(part(&demo, Part::Page(current, true)).is_some());
            assert!(part(&demo, Part::Page(current, false)).is_none());
            assert!(part(&demo, Part::Page(Page::A, current == Page::A)).is_some());
        }
    }

    #[test]
    fn host_blocks_input_and_drops_every_child_with_the_root() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(ControlsBlocked(true));
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn((Node::default(), Transform::default())).id();
        assert!(spawn("states", root, &mut world.commands()));
        world.flush();
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        let world = app.world_mut();
        assert!(!world.contains_resource::<State<Screen>>());
        assert_eq!(world.get::<Demo>(root).unwrap().state(), Some(Screen::Menu));
        world.insert_resource(ControlsBlocked(false));
        app.update();
        let world = app.world_mut();
        assert_eq!(world.get::<Demo>(root).unwrap().state(), Some(Screen::Game));
        assert!(world.query::<&Sprite>().iter(world).next().is_some());
        world.despawn(root);
        assert!(world.query::<&Sprite>().iter(world).next().is_none());
        assert!(world.query::<&Status>().iter(world).next().is_none());
    }
}
