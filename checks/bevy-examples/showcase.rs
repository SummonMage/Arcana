//! Direct behavior checks of the local Bevy showcase source, built by
//! compare-showcase.sh. The imported items are not copied into projects.
#![cfg(test)]
#![allow(dead_code)]

use bevy::prelude::*;
use std::time::Duration;

fn tick(app: &mut App, millis: u64) {
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(millis));
    app.update();
}

mod mines {
    use super::*;
    use rand::seq::SliceRandom;
    use std::ops::Range;
    include!("mines.rs");

    #[test]
    fn mines() {
        let mut field = MineField::new(6, 5, 0);
        let mine = IVec2::new(1, 1);
        field[mine].mined = true;
        assert_eq!(field.get_adjacent(IVec2::ZERO).count(), 3);
        assert_eq!(field.get_adjacent(mine).count(), 8);
        assert_eq!(field.count_adjacent_mines(IVec2::ZERO), 1);
        field[mine].flagged = true;
        assert!(matches!(field.reveal(IVec2::new(5, 4)), RevealResult::Success));
        assert!(field[IVec2::new(2, 2)].revealed);
        assert!(!field[IVec2::ZERO].revealed);
        assert!(!field.is_cleared());
        field.reveal(IVec2::ZERO);
        assert!(matches!(field.reveal_flagged(IVec2::ZERO), RevealResult::Success));
        assert!(field.is_cleared());
        field[mine].flagged = false;
        assert!(!field.is_cleared());
        assert!(matches!(field.reveal(mine), RevealResult::HitBomb));
    }
}

mod breakout {
    use super::*;
    include!("breakout.rs");

    #[derive(Resource, Default)]
    struct Hits(usize);

    #[test]
    fn breakout() {
        let mut app = App::new();
        app.insert_resource(Score(0))
            .init_resource::<Hits>()
            .add_observer(|_: On<BallCollided>, mut hits: ResMut<Hits>| hits.0 += 1)
            .add_systems(Update, check_for_collisions);
        let b = app.world_mut().spawn((
            Ball, Transform::from_xyz(-21., 0., 0.), Velocity(Vec2::new(10., 3.)),
        )).id();
        let brick = app.world_mut().spawn((
            Collider, Brick, Transform::from_scale(Vec3::splat(20.)),
        )).id();
        app.update();
        assert!(app.world().get_entity(brick).is_err());
        assert_eq!(app.world().resource::<Score>().0, 1);
        assert_eq!(app.world().get::<Velocity>(b).unwrap().0, Vec2::new(-10., 3.));
        // A persistent wall must not reflect a ball already moving away.
        app.world_mut().spawn((Collider, Transform::from_scale(Vec3::splat(20.))));
        app.update();
        assert_eq!(app.world().resource::<Hits>().0, 2);
        assert_eq!(app.world().resource::<Score>().0, 1);
        assert_eq!(app.world().get::<Velocity>(b).unwrap().0.x, -10.);
    }
}

mod alien {
    use super::*;
    use std::f32::consts::PI;
    include!("alien_cake_addict.rs");

    #[test]
    fn alien_cake_addict() {
        let mut app = App::new();
        let player = app.world_mut().spawn(Transform::default()).id();
        let cake = app.world_mut().spawn_empty().id();
        let mut game = Game::default();
        game.board = (0..BOARD_SIZE_J).map(|j| {
            (0..BOARD_SIZE_I).map(|_| Cell { height: j as f32 * 0.25 }).collect()
        }).collect();
        game.player.entity = Some(player);
        game.player.move_cooldown = Timer::from_seconds(0.3, TimerMode::Once);
        game.bonus.entity = Some(cake);
        game.bonus.j = 1;
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::ArrowRight);
        app.init_resource::<Time>().insert_resource(game).insert_resource(keys)
            .add_systems(Update, move_player);
        tick(&mut app, 250);
        assert_eq!(app.world().resource::<Game>().player.j, 0);
        tick(&mut app, 51);
        let game = app.world().resource::<Game>();
        assert_eq!((game.score, game.cake_eaten), (2, 1));
        assert!(app.world().get_entity(cake).is_err());
        assert_eq!(app.world().get::<Transform>(player).unwrap().translation, Vec3::new(0., 0.25, 1.));
        for _ in 0..BOARD_SIZE_J {
            tick(&mut app, 301);
        }
        let game = app.world().resource::<Game>();
        assert_eq!((game.player.j, game.score), (BOARD_SIZE_J - 1, 2));
    }
}

mod pupils {
    use super::*;
    use bevy::math::ops;
    include!("desk_toy.rs");

    #[test]
    fn desk_toy() {
        let mut app = App::new();
        app.init_resource::<Time>().add_systems(Update, move_pupils);
        let eye = app.world_mut().spawn((
            Pupil { eye_radius: 10., pupil_radius: 2., velocity: Vec2::new(100., 0.) },
            Transform::from_xyz(7., 0., 3.),
        )).id();
        tick(&mut app, 100);
        assert_eq!(app.world().get::<Transform>(eye).unwrap().translation, Vec3::new(8., 0., 3.));
        let velocity = app.world().get::<Pupil>(eye).unwrap().velocity.x;
        assert!((velocity + 75. * 0.04f32.powf(0.1)).abs() < 0.001);
        tick(&mut app, 100);
        assert!(app.world().get::<Transform>(eye).unwrap().translation.x < 8.);
        assert!(app.world().get::<Pupil>(eye).unwrap().velocity.x.abs() < velocity.abs());
    }
}

mod people {
    use super::*;
    use chacha20::ChaCha8Rng;
    use rand::{RngExt, SeedableRng};
    include!("contributors.rs");

    #[test]
    fn contributors() {
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<SharedRng>()
            .add_systems(Update, (gravity, movement, collisions).chain());
        app.world_mut().spawn(Window { resolution: (800, 600).into(), ..default() });
        let bird = app.world_mut().spawn((
            Contributor { name: "Test".into(), num_commits: 1, hue: 0. },
            Transform::from_xyz(370., -280., 1.),
            Velocity { translation: Vec3::new(100., -10., 0.), rotation: 1. },
        )).id();
        tick(&mut app, 10);
        let position = app.world().get::<Transform>(bird).unwrap().translation;
        assert_eq!(position, Vec3::new(362.5, -262.5, 1.));
        let initial = app.world().get::<Velocity>(bird).unwrap().translation;
        assert!(initial.x < 0. && initial.y > 0.);
        tick(&mut app, 10);
        let moved = app.world().get::<Transform>(bird).unwrap().translation;
        assert!(moved.x < position.x && moved.y > position.y);
        let vy = app.world().get::<Velocity>(bird).unwrap().translation.y;
        assert!((vy - initial.y + GRAVITY * 0.01).abs() < 0.001);
    }
}

mod loading {
    use super::*;
    include!("loading_screen.rs");

    #[test]
    fn loading_screen() {
        let mut app = App::new();
        app.add_plugins((arcana_runtime::plugin::HeadlessPlugin::default(), AssetPlugin::default()))
            .insert_resource(LoadingData { confirmation_frames_target: 5, ..default() })
            .insert_resource(LoadingState::LevelLoading)
            .insert_resource(PipelinesReady(true))
            .add_systems(Update, update_loading_data);
        for _ in 0..4 { app.update(); }
        assert_eq!(app.world().resource::<LoadingData>().confirmation_frames_count, 4);
        app.world_mut().resource_mut::<PipelinesReady>().0 = false;
        app.update();
        assert_eq!(app.world().resource::<LoadingData>().confirmation_frames_count, 0);
        app.world_mut().resource_mut::<PipelinesReady>().0 = true;
        for _ in 0..4 { app.update(); }
        assert!(matches!(*app.world().resource::<LoadingState>(), LoadingState::LevelLoading));
        app.update();
        assert!(matches!(*app.world().resource::<LoadingState>(), LoadingState::LevelReady));
    }
}

mod menu {
    use super::*;
    use bevy::state::app::StatesPlugin;
    use bevy::ui_widgets::{Activate, Button};
    include!("game_menu.rs");

    #[test]
    fn game_menu() {
        let mut app = App::new();
        app.add_plugins(StatesPlugin)
            .init_resource::<Time>()
            .insert_state(GameState::Menu)
            .insert_state(MenuState::Main)
            .insert_resource(GameTimer(Timer::from_seconds(5., TimerMode::Once)))
            .add_systems(Update, game.run_if(in_state(GameState::Game)))
            .add_observer(on_button_activate_update_states);
        app.update();
        for (action, expected) in [
            (MenuButtonAction::Settings, MenuState::Settings),
            (MenuButtonAction::SettingsDisplay, MenuState::SettingsDisplay),
            (MenuButtonAction::BackToSettings, MenuState::Settings),
            (MenuButtonAction::BackToMainMenu, MenuState::Main),
            (MenuButtonAction::Play, MenuState::Disabled),
        ] {
            let entity = app.world_mut().spawn((Button::default(), action)).id();
            app.world_mut().trigger(Activate { entity });
            app.update();
            assert_eq!(*app.world().resource::<State<MenuState>>().get(), expected);
        }
        tick(&mut app, 4999);
        assert_eq!(*app.world().resource::<State<GameState>>().get(), GameState::Game);
        tick(&mut app, 1);
        tick(&mut app, 0);
        assert_eq!(*app.world().resource::<State<GameState>>().get(), GameState::Menu);
    }
}
