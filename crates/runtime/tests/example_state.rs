//! Headless Bevy State and Scene examples: exercise schedules, asset loading and BSN in an App.
use arcana_runtime::HeadlessPlugin;
use bevy::{
    prelude::*,
    state::app::StatesPlugin,
    ui_widgets::{Activate, ActivateOnPress, Button},
};
use std::time::Duration;

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin {
        ticks: 0,
        timestep: Duration::from_millis(100),
    });
    app
}

fn single<T: Component>(app: &mut App) -> Entity {
    let world = app.world_mut();
    world
        .query_filtered::<Entity, With<T>>()
        .single(world)
        .unwrap()
}

#[derive(States, Debug, Clone, Copy, Default, Eq, PartialEq, Hash)]
enum AppState {
    #[default]
    Menu,
    InGame,
}

fn start(_: On<Activate>, mut next: ResMut<NextState<AppState>>) {
    next.set(AppState::InGame);
}

fn menu_app() -> App {
    let mut app = app();
    app.add_plugins(StatesPlugin)
        .init_state::<AppState>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(OnEnter(AppState::Menu), |mut commands: Commands| {
            commands
                .spawn((Button, ActivateOnPress, children![Text::new("Play")]))
                .observe(start);
        })
        .add_systems(
            OnExit(AppState::Menu),
            |mut commands: Commands, button: Single<Entity, With<Button>>| {
                commands.entity(*button).despawn();
            },
        );
    app
}

fn setup_game(mut commands: Commands) {
    commands.spawn(Sprite::default());
}

fn movement(
    time: Res<Time>,
    input: Res<ButtonInput<KeyCode>>,
    mut players: Query<&mut Transform, With<Sprite>>,
) {
    let mut direction = Vec3::ZERO;
    for (key, axis) in [
        (KeyCode::ArrowLeft, Vec3::NEG_X),
        (KeyCode::ArrowRight, Vec3::X),
        (KeyCode::ArrowDown, Vec3::NEG_Y),
        (KeyCode::ArrowUp, Vec3::Y),
    ] {
        if input.pressed(key) {
            direction += axis;
        }
    }
    for mut transform in &mut players {
        transform.translation += direction.normalize_or_zero() * 100.0 * time.delta_secs();
    }
}

fn change_color(time: Res<Time>, mut sprites: Query<&mut Sprite>) {
    for mut sprite in &mut sprites {
        sprite.color = LinearRgba {
            blue: ops::sin(time.elapsed_secs() * 0.5) + 2.0,
            ..LinearRgba::from(sprite.color)
        }
        .into();
    }
}

fn enter_game(app: &mut App) -> Entity {
    app.update();
    let entity = single::<Button>(app);
    let label = single::<Text>(app);
    app.world_mut().trigger(Activate { entity });
    assert_eq!(
        *app.world().resource::<State<AppState>>().get(),
        AppState::Menu
    );
    app.update();
    assert!(app.world().get_entity(entity).is_err());
    assert!(app.world().get_entity(label).is_err());
    single::<Sprite>(app)
}

#[test]
fn states() {
    let mut app = menu_app();
    app.add_systems(OnEnter(AppState::InGame), setup_game)
        .add_systems(
            Update,
            (movement, change_color).run_if(in_state(AppState::InGame)),
        );
    let player = enter_game(&mut app);
    let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    input.press(KeyCode::ArrowRight);
    input.press(KeyCode::ArrowUp);
    app.update();
    let pos = app.world().get::<Transform>(player).unwrap().translation;
    assert!((pos - Vec3::new(1., 1., 0.).normalize() * 10.).length() < 1e-5);
    let color = app.world().get::<Sprite>(player).unwrap().color;
    app.update();
    assert_ne!(app.world().get::<Sprite>(player).unwrap().color, color);
}

#[derive(SubStates, Debug, Clone, Copy, Default, Eq, PartialEq, Hash)]
#[source(AppState = AppState::InGame)]
enum IsPaused {
    #[default]
    Running,
    Paused,
}

fn toggle_pause(
    input: Res<ButtonInput<KeyCode>>,
    current: Res<State<IsPaused>>,
    mut next: ResMut<NextState<IsPaused>>,
) {
    if input.just_pressed(KeyCode::Space) {
        next.set(match current.get() {
            IsPaused::Paused => IsPaused::Running,
            IsPaused::Running => IsPaused::Paused,
        });
    }
}

fn press_space(app: &mut App) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Space);
    app.update();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset(KeyCode::Space);
    app.update();
}

#[test]
fn sub_states() {
    let mut app = menu_app();
    app.add_sub_state::<IsPaused>()
        .add_systems(OnEnter(AppState::InGame), setup_game)
        .add_systems(OnEnter(IsPaused::Paused), |mut commands: Commands| {
            commands.spawn((Text::new("Paused"), DespawnOnExit(IsPaused::Paused)));
        })
        .add_systems(
            Update,
            (
                (movement, change_color).run_if(in_state(IsPaused::Running)),
                toggle_pause.run_if(in_state(AppState::InGame)),
            ),
        );
    app.update();
    assert!(!app.world().contains_resource::<State<IsPaused>>());
    let player = enter_game(&mut app);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::ArrowRight);
    press_space(&mut app);
    let overlay = single::<Text>(&mut app);
    let paused = app.world().get::<Transform>(player).unwrap().translation;
    let color = app.world().get::<Sprite>(player).unwrap().color;
    app.update();
    assert_eq!(
        app.world().get::<Transform>(player).unwrap().translation,
        paused
    );
    assert_eq!(app.world().get::<Sprite>(player).unwrap().color, color);
    press_space(&mut app);
    assert!(app.world().get_entity(overlay).is_err());
    assert!(app.world().get::<Transform>(player).unwrap().translation.x > paused.x);
    app.world_mut()
        .resource_mut::<NextState<AppState>>()
        .set(AppState::Menu);
    app.update();
    assert!(!app.world().contains_resource::<State<IsPaused>>());
}

mod computed {
    use super::*;

    #[derive(States, Debug, Clone, Copy, Default, Eq, PartialEq, Hash)]
    enum AppState {
        #[default]
        Menu,
        InGame {
            paused: bool,
            turbo: bool,
        },
    }

    #[derive(States, Debug, Clone, Copy, Default, Eq, PartialEq, Hash)]
    enum TutorialState {
        #[default]
        Active,
        Inactive,
    }

    #[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
    struct InGame;

    impl ComputedStates for InGame {
        type SourceStates = AppState;
        const ALLOW_SAME_STATE_TRANSITIONS: bool = false;

        fn compute(state: AppState) -> Option<Self> {
            matches!(state, AppState::InGame { .. }).then_some(Self)
        }
    }

    #[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
    struct TurboMode;

    impl ComputedStates for TurboMode {
        type SourceStates = AppState;
        const ALLOW_SAME_STATE_TRANSITIONS: bool = false;

        fn compute(state: AppState) -> Option<Self> {
            matches!(state, AppState::InGame { turbo: true, .. }).then_some(Self)
        }
    }

    #[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
    enum IsPaused {
        Paused,
        NotPaused,
    }

    impl ComputedStates for IsPaused {
        type SourceStates = AppState;
        const ALLOW_SAME_STATE_TRANSITIONS: bool = false;

        fn compute(state: AppState) -> Option<Self> {
            match state {
                AppState::InGame { paused: true, .. } => Some(Self::Paused),
                AppState::InGame { paused: false, .. } => Some(Self::NotPaused),
                AppState::Menu => None,
            }
        }
    }

    #[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
    enum Tutorial {
        Menu,
        MovementInstructions { turbo: bool },
        Pause,
    }

    impl ComputedStates for Tutorial {
        type SourceStates = (TutorialState, Option<IsPaused>, Option<TurboMode>);
        const ALLOW_SAME_STATE_TRANSITIONS: bool = false;

        fn compute((tutorial, pause, turbo): Self::SourceStates) -> Option<Self> {
            match (tutorial, pause) {
                (TutorialState::Inactive, _) => None,
                (_, None) => Some(Self::Menu),
                (_, Some(IsPaused::Paused)) => Some(Self::Pause),
                (_, Some(IsPaused::NotPaused)) => Some(Self::MovementInstructions {
                    turbo: turbo.is_some(),
                }),
            }
        }
    }

    fn transition(app: &mut App, next: AppState, expected: Tutorial) {
        app.world_mut()
            .resource_mut::<NextState<AppState>>()
            .set(next);
        app.update();
        assert_eq!(app.world().resource::<State<Tutorial>>().get(), &expected);
    }

    #[test]
    fn computed_states() {
        let mut app = app();
        app.add_plugins(StatesPlugin)
            .init_state::<AppState>()
            .init_state::<TutorialState>()
            .add_computed_state::<InGame>()
            .add_computed_state::<IsPaused>()
            .add_computed_state::<TurboMode>()
            .add_computed_state::<Tutorial>()
            .add_systems(OnEnter(InGame), |mut commands: Commands| {
                commands.spawn((Sprite::default(), DespawnOnExit(InGame)));
            });
        app.update();
        assert_eq!(
            app.world().resource::<State<Tutorial>>().get(),
            &Tutorial::Menu
        );
        let game = |paused, turbo| AppState::InGame { paused, turbo };
        transition(
            &mut app,
            game(false, false),
            Tutorial::MovementInstructions { turbo: false },
        );
        let player = single::<Sprite>(&mut app);
        transition(
            &mut app,
            game(false, true),
            Tutorial::MovementInstructions { turbo: true },
        );
        transition(&mut app, game(true, true), Tutorial::Pause);
        assert!(app.world().contains_resource::<State<TurboMode>>());
        transition(&mut app, game(true, false), Tutorial::Pause);
        assert!(!app.world().contains_resource::<State<TurboMode>>());
        assert_eq!(single::<Sprite>(&mut app), player);
        transition(&mut app, AppState::Menu, Tutorial::Menu);
        assert!(app.world().get_entity(player).is_err());
        app.world_mut()
            .resource_mut::<NextState<TutorialState>>()
            .set(TutorialState::Inactive);
        app.update();
        assert!(!app.world().contains_resource::<State<Tutorial>>());
    }
}

mod custom {
    use super::*;
    use bevy::ecs::schedule::ScheduleLabel;
    use std::marker::PhantomData;

    #[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
    struct OnReenter<S: States>(S);

    #[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
    struct OnReexit<S: States>(S);

    #[derive(Default)]
    struct IdentityTransitionsPlugin<S: States>(PhantomData<S>);

    impl<S: States> Plugin for IdentityTransitionsPlugin<S> {
        fn build(&self, app: &mut App) {
            app.add_systems(
                StateTransition,
                (
                    last_transition::<S>
                        .pipe(run_reenter::<S>)
                        .in_set(EnterSchedules::<S>::default()),
                    last_transition::<S>
                        .pipe(run_reexit::<S>)
                        .in_set(ExitSchedules::<S>::default()),
                ),
            );
        }
    }

    fn run_reenter<S: States>(transition: In<Option<StateTransitionEvent<S>>>, world: &mut World) {
        if let Some(entered) = transition.0.and_then(|t| t.entered) {
            let _ = world.try_run_schedule(OnReenter(entered));
        }
    }

    fn run_reexit<S: States>(transition: In<Option<StateTransitionEvent<S>>>, world: &mut World) {
        if let Some(exited) = transition.0.and_then(|t| t.exited) {
            let _ = world.try_run_schedule(OnReexit(exited));
        }
    }

    #[test]
    fn custom_transitions() {
        let mut app = menu_app();
        app.add_plugins(IdentityTransitionsPlugin::<AppState>::default())
            .add_systems(
                OnReenter(AppState::InGame),
                (setup_game, |mut commands: Commands| {
                    commands
                        .spawn((Button, children![Text::new("Restart Game")]))
                        .observe(start);
                }),
            )
            .add_systems(
                OnReexit(AppState::InGame),
                |mut commands: Commands, player: Single<Entity, With<Sprite>>| {
                    commands.entity(*player).despawn();
                },
            );
        let player = enter_game(&mut app);
        let entity = single::<Button>(&mut app);
        app.world_mut().trigger(Activate { entity });
        app.update();
        assert!(app.world().get_entity(player).is_err());
        assert_ne!(single::<Sprite>(&mut app), player);
        // As upstream, teardown_game removes only the sprite; setup_game adds another button.
        let world = app.world_mut();
        assert_eq!(world.query::<&Button>().iter(world).count(), 2);
    }
}

mod scene {
    use super::*;
    use bevy::{
        asset::io::{
            memory::{Dir, MemoryAssetReader},
            AssetSourceBuilder,
        },
        camera::NormalizedRenderTarget,
        ecs::template::EntityTemplate,
        picking::{
            backend::HitData,
            pointer::{Location, PointerId},
        },
        scene::{Ready, ScenePlugin},
        world_serialization::WorldSerializationPlugin,
    };
    use std::{path::Path, time::Instant};

    #[derive(Component, Reflect, Default)]
    #[reflect(Component)]
    struct ComponentA {
        x: f32,
        y: f32,
    }

    #[derive(Component, Reflect)]
    #[reflect(Component)]
    struct ComponentB {
        value: String,
        #[reflect(skip_serializing)]
        time_since_startup: Duration,
    }

    impl FromWorld for ComponentB {
        fn from_world(world: &mut World) -> Self {
            Self {
                time_since_startup: world.resource::<Time>().elapsed(),
                value: "Default Value".into(),
            }
        }
    }

    #[derive(Resource, Reflect, Default)]
    #[reflect(Resource)]
    struct ResourceA {
        score: u32,
    }

    #[test]
    fn world_serialization() {
        let dir = Dir::default();
        let root = dir.clone();
        let mut app = app();
        app.register_asset_source(
            "scenes",
            AssetSourceBuilder::new(move || Box::new(MemoryAssetReader { root: root.clone() })),
        )
        .add_plugins((AssetPlugin::default(), WorldSerializationPlugin))
        .register_type::<ComponentA>()
        .register_type::<ComponentB>()
        .register_type::<ResourceA>()
        .register_type::<Name>()
        .register_type::<Transform>();
        app.update();
        app.update();
        let mut source = World::new();
        let mut b = ComponentB::from_world(app.world_mut());
        b.value = "hello".into();
        assert!(!b.time_since_startup.is_zero());
        source.spawn((
            b,
            ComponentA { x: 1., y: 2. },
            Transform::IDENTITY,
            Name::new("joe"),
        ));
        source.spawn(ComponentA { x: 3., y: 4. });
        source.insert_resource(ResourceA { score: 1 });
        let registry = app.world().resource::<AppTypeRegistry>().read();
        let dynamic = DynamicWorld::from_world_with(&source, &registry);
        let ron = dynamic.serialize(&registry).unwrap();
        drop(registry);
        assert!(!ron.contains("time_since_startup"));
        dir.insert_asset_text(Path::new("scene.scn.ron"), &ron);
        let handle = app
            .world()
            .resource::<AssetServer>()
            .load("scenes://scene.scn.ron");
        let root = app
            .world_mut()
            .spawn(DynamicWorldRoot(handle.clone()))
            .id();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !app.world().contains_resource::<ResourceA>() {
            app.update();
            let state = app
                .world()
                .resource::<AssetServer>()
                .load_state(handle.id());
            assert!(!state.is_failed() && Instant::now() < deadline, "{state:?}");
            std::thread::yield_now();
        }
        assert_eq!(app.world().resource::<ResourceA>().score, 1);
        let joe = single::<ComponentB>(&mut app);
        let world = app.world_mut();
        assert_eq!(world.get::<Name>(joe).unwrap().as_str(), "joe");
        assert_eq!(world.get::<Transform>(joe), Some(&Transform::IDENTITY));
        let b = world.get::<ComponentB>(joe).unwrap();
        assert_eq!(b.value, "hello");
        // skip_serializing defaults the omitted field on load, not via FromWorld.
        assert_eq!(b.time_since_startup, Duration::ZERO);
        let mut coords = world
            .query::<(&ComponentA, &ChildOf)>()
            .iter(world)
            .map(|(a, parent)| {
                assert_eq!(parent.parent(), root);
                (a.x, a.y)
            })
            .collect::<Vec<_>>();
        coords.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(coords, [(1., 2.), (3., 4.)]);
    }

    #[derive(FromTemplate, Component)]
    struct RootUi(Entity);

    #[derive(Resource, Default)]
    struct Observed {
        ready: Option<Entity>,
        roots: Vec<Entity>,
        presses: Vec<&'static str>,
    }

    fn button(label: &str, root: EntityTemplate) -> impl Scene {
        bsn! {
            Button
            RootUi(root)
            Node {
                width: px(150),
                height: px(65),
                border: px(5),
                border_radius: BorderRadius::MAX,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
            }
            BorderColor::from(Color::BLACK)
            BackgroundColor(Color::srgb(0.15, 0.15, 0.15))
            Children [
                Text(label)
                TextFont { font_size: px(33.0) }
                TextColor(Color::srgb(0.9, 0.9, 0.9))
                TextShadow
            ]
            on(|event: On<PointerPress>, roots: Query<&RootUi>, mut observed: ResMut<Observed>| {
                observed.roots.push(roots.get(event.entity).unwrap().0);
            })
        }
    }

    fn ui() -> impl Scene {
        bsn! {
            #RootUI
            Node {
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: px(5),
            }
            Children [
                @button("Ok", #RootUI)
                on(|_: On<PointerPress>, mut observed: ResMut<Observed>| observed.presses.push("Ok"))
                --
                @button("Cancel", #RootUI)
                on(|_: On<PointerPress>, mut observed: ResMut<Observed>| observed.presses.push("Cancel"))
                BackgroundColor(Color::srgb(0.4, 0.15, 0.15))
            ]
            on(|event: On<Ready>, mut observed: ResMut<Observed>| {
                observed.ready = Some(event.entity);
            })
        }
    }

    fn scene() -> impl SceneList {
        bsn_list! {
            Camera2d
            --
            @ui()
        }
    }

    #[test]
    fn bsn() {
        let mut app = app();
        app.add_plugins((AssetPlugin::default(), ScenePlugin))
            .init_resource::<Observed>()
            .add_systems(Startup, scene.spawn());
        app.update();
        let camera = single::<Camera2d>(&mut app);
        let root = app.world().resource::<Observed>().ready.unwrap();
        let world = app.world_mut();
        let [ok, cancel] = world.get::<Children>(root).unwrap()[..] else {
            panic!("expected exactly two buttons");
        };
        for (entity, label, red) in [(ok, "Ok", 0.15), (cancel, "Cancel", 0.4)] {
            assert!(world.get::<Button>(entity).is_some());
            let text = world.get::<Children>(entity).unwrap()[0];
            assert_eq!(world.get::<Text>(text).unwrap().0, label);
            assert_eq!(
                world.get::<BackgroundColor>(entity).unwrap().0,
                Color::srgb(red, 0.15, 0.15)
            );
            world.trigger(PointerPress {
                entity,
                pointer: Pointer::new(
                    PointerId::Mouse,
                    Location {
                        target: NormalizedRenderTarget::None {
                            width: 800,
                            height: 600,
                        },
                        position: Vec2::ZERO,
                    },
                ),
                button: PointerButton::Primary,
                hit: HitData::new(camera, 0., None, None),
                count: 1,
            });
        }
        assert_eq!(world.resource::<Observed>().presses, ["Ok", "Cancel"]);
        assert_eq!(world.resource::<Observed>().roots, [root, root]);
    }
}
