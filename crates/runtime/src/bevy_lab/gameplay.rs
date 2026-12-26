//! Small, scene-owned games. The board uses percentages so pointer targets track
//! the embedded scene camera, including when Studio resizes its viewport.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    prelude::*,
    window::{WindowRef, WindowResolution},
};

const INK: Color = Color::srgb_u8(17, 27, 49);
const SLATE: Color = Color::srgb_u8(61, 87, 120);
const SKY: Color = Color::srgb_u8(119, 194, 238);
const MINT: Color = Color::srgb_u8(102, 228, 179);
const GOLD: Color = Color::srgb_u8(255, 197, 93);
const ROSE: Color = Color::srgb_u8(255, 126, 139);
const PALETTE: [Color; 4] = [SKY, MINT, GOLD, ROSE];

#[derive(Component)]
enum Game {
    Picnic { visitor: usize, cake: usize, score: u32 },
    Canopy(Canopy),
    Crew { phase: f32, selected: Option<usize> },
    Signal { page: Page, color: usize, hits: u32 },
    Island(Island),
    Survey(Survey),
}

#[derive(Component)]
struct Piece {
    index: usize,
    label: Entity,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            (play, draw).chain().run_if(any_with_component::<Game>),
            flutter.run_if(any_with_component::<Firefly>),
        ),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let (game, count) = match id {
        "alien_cake_addict" => (Game::Picnic { visitor: 14, cake: 16, score: 0 }, 36),
        "breakout" => (Game::Canopy(Canopy::new()), BRICKS + 2),
        "contributors" => (Game::Crew { phase: 0., selected: None }, CREW.len()),
        "desk_toy" => {
            desk_toy(commands, root);
            return true;
        }
        "game_menu" => (Game::Signal { page: Page::Menu, color: 0, hits: 0 }, 2),
        "loading_screen" => (Game::Island(Island::default()), 36),
        "mines" => (Game::Survey(Survey::default()), 36),
        _ => return false,
    };
    let board = commands.spawn((
        game,
        Node {
            position_type: PositionType::Absolute,
            left: percent(15),
            top: percent(19),
            width: percent(70),
            height: percent(68),
            border_radius: BorderRadius::all(px(12)),
            ..default()
        },
        BackgroundColor(INK),
        ChildOf(root),
    )).id();
    // Index `count` is the status strip, above the playfield.
    for index in 0..=count {
        let tile = commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(px(8)),
                ..default()
            },
            BackgroundColor::default(),
            ChildOf(board),
        )).id();
        let label = commands.spawn((
            Text::default(),
            TextColor(INK),
            TextFont::from_font_size(16.),
            Pickable::IGNORE,
            ChildOf(tile),
        )).id();
        commands.entity(tile).insert(Piece { index, label });
        if index < count {
            commands.entity(tile).observe(click);
        }
    }
    true
}

fn click(
    event: On<PointerClick>,
    blocked: Option<Res<ControlsBlocked>>,
    pieces: Query<(&Piece, &ChildOf)>,
    mut games: Query<&mut Game>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let Ok((piece, board)) = pieces.get(event.entity) else { return };
    let Ok(mut game) = games.get_mut(board.parent()) else { return };
    game.choose(piece.index, event.button);
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Menu,
    Settings,
    Play,
}

// Fictional credits for the flight crew. Each badge follows its own flight path.
const CREW: [(&str, &str); 6] = [
    ("KO", "Kora Olin / terrain"),
    ("IV", "Io Vale / navigation"),
    ("RY", "Ren Yu / lighting"),
    ("AE", "Ada Elm / tools"),
    ("NS", "Nico Sol / animation"),
    ("TT", "Teo Tide / testing"),
];

impl Game {
    fn choose(&mut self, index: usize, button: PointerButton) {
        if let Self::Survey(survey) = self {
            survey.choose(index, button);
            return;
        }
        if button != PointerButton::Primary {
            return;
        }
        match self {
            Self::Picnic { visitor, cake, score } if adjacent(*visitor, index) => {
                *visitor = index;
                if index == *cake {
                    *score += 1;
                    *cake = (index + 13 + *score as usize % 11) % 36;
                }
            }
            Self::Crew { selected, .. } => *selected = Some(index),
            Self::Signal { page, color, hits } => match (*page, index) {
                (Page::Menu, 0) => *page = Page::Settings,
                (Page::Menu, _) => {
                    *hits = 0;
                    *page = Page::Play;
                }
                (Page::Settings, 0) => *color = (*color + 1) % PALETTE.len(),
                (Page::Play, 0) => *hits += 1,
                _ => *page = Page::Menu,
            },
            Self::Island(level) if level.ready() && adjacent(level.player, index) => {
                if level.land & (1 << index) != 0 {
                    level.player = index;
                }
            }
            _ => {}
        }
    }
}

fn adjacent(a: usize, b: usize) -> bool {
    (a % 6).abs_diff(b % 6) + (a / 6).abs_diff(b / 6) == 1
}

fn play(
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut games: Query<&mut Game>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let pressed = |key| keys.as_ref().is_some_and(|k| k.just_pressed(key));
    let held = |key| keys.as_ref().is_some_and(|k| k.pressed(key));
    let dt = time.delta_secs();
    for mut game in &mut games {
        let position = match &*game {
            Game::Picnic { visitor, .. } => Some(*visitor),
            Game::Island(level) => Some(level.player),
            _ => None,
        };
        if let Some(p) = position {
            for (key, offset) in [
                (KeyCode::ArrowLeft, -1),
                (KeyCode::ArrowRight, 1),
                (KeyCode::ArrowUp, -6),
                (KeyCode::ArrowDown, 6),
            ] {
                if !pressed(key) {
                    continue;
                }
                if let Some(i @ 0..36) = p.checked_add_signed(offset) {
                    game.choose(i, PointerButton::Primary);
                    break;
                }
            }
        }
        // Don't invalidate a static grid every frame.
        match &*game {
            Game::Picnic { .. } | Game::Signal { .. } => continue,
            Game::Island(level) if (level.ready() || level.number == 0)
                && !pressed(KeyCode::Digit1) && !pressed(KeyCode::Digit2) => continue,
            Game::Survey(_) if !pressed(KeyCode::KeyR) => continue,
            _ => {}
        }
        match &mut *game {
            Game::Canopy(canopy) => {
                if pressed(KeyCode::KeyR) {
                    *canopy = Canopy::new();
                }
                if pressed(KeyCode::Space) {
                    canopy.flying = true;
                }
                let axis = held(KeyCode::ArrowRight) as i8 - held(KeyCode::ArrowLeft) as i8;
                canopy.advance(dt, axis as f32);
            }
            Game::Crew { phase, .. } => *phase += dt,
            Game::Island(level) => {
                if pressed(KeyCode::Digit1) || pressed(KeyCode::Digit2) {
                    *level = Island {
                        number: if pressed(KeyCode::Digit1) { 1 } else { 2 },
                        ..default()
                    };
                }
                level.load(dt);
            }
            Game::Survey(survey) => *survey = Survey::default(),
            _ => {}
        }
    }
}

// A broken arch of fruit. Steering the rebound with the paddle's edges
// makes it possible to send a shot behind the arch.
const BRICKS: usize = 15;

struct Canopy {
    paddle: f32,
    ball: Vec2,
    velocity: Vec2,
    flying: bool,
    picked: [bool; BRICKS],
}

fn fruit(i: usize) -> Vec2 {
    let x = (i % 5) as f32 - 2.;
    Vec2::new(50. + x * 18., 10. + x * x * 3. + (i / 5) as f32 * 10.)
}

impl Canopy {
    fn new() -> Self {
        Self {
            paddle: 50.,
            ball: Vec2::new(50., 87.),
            velocity: Vec2::new(21., -64.),
            flying: false,
            picked: [false; BRICKS],
        }
    }

    fn advance(&mut self, dt: f32, axis: f32) {
        // Substep so a slow frame can't send the seed through the paddle.
        let steps = (dt * 100.).ceil().max(1.) as usize;
        let step = dt / steps as f32;
        for _ in 0..steps {
            self.paddle = (self.paddle + axis * step * 75.).clamp(10., 90.);
            if !self.flying {
                self.ball = Vec2::new(self.paddle, 87.);
                continue;
            }
            self.ball += self.velocity * step;
            if !(1.5..=98.5).contains(&self.ball.x) {
                self.velocity.x *= -1.;
                self.ball.x = self.ball.x.clamp(1.5, 98.5);
            }
            if self.ball.y < 2.5 {
                self.velocity.y = self.velocity.y.abs();
            }
            for (i, picked) in self.picked.iter_mut().enumerate() {
                let d = (self.ball - fruit(i)).abs();
                if !*picked && d.x < 9. && d.y < 6. {
                    *picked = true;
                    if 9. - d.x < 6. - d.y {
                        self.velocity.x *= -1.;
                    } else {
                        self.velocity.y *= -1.;
                    }
                    break;
                }
            }
            let offset = self.ball.x - self.paddle;
            if self.velocity.y > 0. && (88.5..92.).contains(&self.ball.y) && offset.abs() < 11.5 {
                self.velocity = Vec2::new(offset * 4., -64.);
            }
            if self.ball.y > 100. {
                self.flying = false;
                self.velocity = Vec2::new(21., -64.);
            }
        }
    }
}

#[derive(Default)]
struct Island {
    number: usize,
    player: usize,
    elapsed: f32,
    built: usize,
    land: u64,
}

impl Island {
    fn ready(&self) -> bool {
        self.built == 36
    }

    fn load(&mut self, dt: f32) {
        if self.number == 0 || self.ready() {
            return;
        }
        // Stream one path at a time into the staging grid. Do not expose
        // collision or movement on a half-built island.
        self.elapsed += dt;
        let target = ((self.elapsed * 24.) as usize).min(36);
        while self.built < target {
            let (x, y) = (self.built % 6, self.built / 6);
            let walkable = if self.number == 1 {
                x.abs_diff(y) <= 1 || x == 4
            } else {
                y.is_multiple_of(2) || x == if y == 3 { 0 } else { 5 }
            };
            if walkable {
                self.land |= 1 << self.built;
            }
            self.built += 1;
        }
    }
}

struct Tile {
    bounds: [f32; 4],
    color: Color,
    text: String,
}

fn tile(bounds: [f32; 4], color: Color, text: impl Into<String>) -> Tile {
    Tile { bounds, color, text: text.into() }
}

fn status(text: impl Into<String>) -> Tile {
    tile([4., 2., 92., 10.], SKY, text)
}

fn cell(i: usize, color: Color, text: impl Into<String>) -> Tile {
    let x = 5.5 + (i % 6) as f32 * 15.;
    let y = 14. + (i / 6) as f32 * 14.;
    tile([x, y, 14., 13.], color, text)
}

impl Game {
    fn tile(&self, i: usize) -> Option<Tile> {
        Some(match self {
            Self::Picnic { visitor, cake, score } => match i {
                36 => status(format!("Moon picnic   /   {score} slices")),
                i if i == *visitor => cell(i, MINT, "<o.o>"),
                i if i == *cake => cell(i, ROSE, "Cake"),
                _ => cell(i, SLATE, ""),
            },
            Self::Crew { phase, selected } => {
                if i == CREW.len() {
                    status(selected.map_or("Meet the flight crew", |n| CREW[n].1))
                } else {
                    let angle = *phase * (0.6 + 0.04 * i as f32) + i as f32;
                    let x = 12. + 31. * (i % 3) as f32 + 7. * angle.cos();
                    let y = 30. + 38. * (i / 3) as f32 + 11. * angle.sin();
                    let color = if *selected == Some(i) { Color::WHITE } else { PALETTE[i % 4] };
                    tile([x, y, 14., 18.], color, CREW[i].0)
                }
            }
            Self::Signal { page, color, hits } => {
                let accent = PALETTE[*color];
                match (page, i) {
                    (Page::Menu, 0) => tile([25., 30., 50., 18.], SKY, "Settings"),
                    (Page::Menu, 1) => tile([25., 55., 50., 18.], accent, "Play"),
                    (Page::Menu, _) => status("Signal chase"),
                    (Page::Settings, 0) => tile([25., 30., 50., 18.], accent, "Cycle color"),
                    (Page::Settings, _) if i > 1 => status("Settings"),
                    (Page::Play, 0) => {
                        let x = 8. + (*hits * 41 % 65) as f32;
                        let y = 16. + (*hits * 19 % 45) as f32;
                        tile([x, y, 20., 16.], accent, "Hit")
                    }
                    (Page::Play, _) if i > 1 => status(format!("Signals caught   /   {hits}")),
                    _ => tile([30., 80., 40., 14.], SKY, "Back"),
                }
            }
            Self::Canopy(c) => {
                let score = c.picked.iter().filter(|&&p| p).count();
                if i < BRICKS && !c.picked[i] {
                    let p = fruit(i);
                    tile([p.x - 7.5, p.y - 3.5, 15., 7.], PALETTE[i / 5 + 1], "")
                } else if i == BRICKS {
                    tile([c.paddle - 10., 91., 20., 4.], SKY, "")
                } else if i == BRICKS + 1 {
                    tile([c.ball.x - 1.5, c.ball.y - 2.5, 3., 5.], Color::WHITE, "")
                } else if i == BRICKS + 2 {
                    if score == BRICKS {
                        tile([20., 53., 60., 10.], MINT, "Harvest complete!  R to reset")
                    } else if !c.flying {
                        tile([20., 53., 60., 10.], SKY, format!("{score} picked   /   Space to launch"))
                    } else {
                        return None;
                    }
                } else {
                    return None;
                }
            }
            Self::Island(level) => match i {
                36 if level.number == 0 => status("Press 1 for Reef or 2 for Maze"),
                36 if !level.ready() => status(format!("Loading island   /   {} of 36", level.built)),
                36 if level.player == 35 => status("Beacon reached!   /   1 or 2 to sail again"),
                36 => status("Walk to the gold beacon"),
                i if i >= level.built => cell(i, SLATE, ""),
                i if i == level.player => cell(i, ROSE, "You"),
                35 => cell(i, GOLD, "End"),
                _ if level.land & (1 << i) != 0 => cell(i, MINT, ""),
                _ => cell(i, SKY, "~"),
            },
            Self::Survey(survey) => {
                let bit = 1 << i;
                match i {
                    36 if survey.open & MINES != 0 => status("Mine struck   /   R to retry"),
                    36 if survey.finished() => status("All clear!   /   R to restart"),
                    36 => status(format!("6 mines   /   {} flags", survey.flags.count_ones())),
                    _ if survey.finished() && MINES & bit != 0 => cell(i, ROSE, "*"),
                    _ if survey.flags & bit != 0 => cell(i, GOLD, "F"),
                    _ if survey.open & bit != 0 => cell(i, MINT, survey.count(i).to_string()),
                    _ => cell(i, SLATE, ""),
                }
            }
        })
    }
}

fn draw(
    games: Query<&Game, Changed<Game>>,
    mut pieces: Query<(&ChildOf, &Piece, &mut Node, &mut BackgroundColor)>,
    mut labels: Query<&mut Text>,
) {
    for (parent, piece, mut node, mut background) in &mut pieces {
        let Ok(game) = games.get(parent.parent()) else { continue };
        let Some(tile) = game.tile(piece.index) else {
            node.display = Display::None;
            continue;
        };
        let [x, y, w, h] = tile.bounds;
        node.display = Display::Flex;
        node.left = percent(x);
        node.top = percent(y);
        node.width = percent(w);
        node.height = percent(h);
        background.0 = tile.color;
        if let Ok(mut text) = labels.get_mut(piece.label) {
            if text.0 != tile.text {
                text.0 = tile.text;
            }
        }
    }
}

#[derive(Component)]
struct Firefly {
    velocity: Vec2,
}

fn desk_toy(commands: &mut Commands, root: Entity) {
    let layer = RenderLayers::layer(30);
    let window = commands.spawn((
        Window {
            title: "Firefly".into(),
            transparent: true,
            resolution: WindowResolution::new(360, 260),
            ..default()
        },
        Transform::default(),
        Visibility::default(),
        ChildOf(root),
    )).id();
    commands.spawn((
        Camera2d,
        Camera { clear_color: ClearColorConfig::Custom(Color::NONE), ..default() },
        RenderTarget::Window(WindowRef::Entity(window)),
        layer.clone(),
        ChildOf(window),
    ));
    let body = commands.spawn((
        Firefly { velocity: Vec2::ZERO },
        Transform::default(),
        Visibility::default(),
        ChildOf(window),
    )).id();
    for (color, x, y, w, h, angle) in [
        (SKY, -17., 8., 24., 12., -0.6),
        (MINT, 17., 8., 24., 12., 0.6),
        (INK, 0., 2., 16., 24., 0.),
        (GOLD, 0., -11., 13., 12., 0.),
        (Color::WHITE, -4., 8., 4., 4., 0.),
        (Color::WHITE, 4., 8., 4., 4., 0.),
    ] {
        commands.spawn((
            Sprite::from_color(color, Vec2::new(w, h)),
            Transform::from_xyz(x, y, if color == INK { 0. } else { 1. })
                .with_rotation(Quat::from_rotation_z(angle)),
            layer.clone(),
            ChildOf(body),
        ));
    }
}

fn flutter(
    blocked: Option<Res<ControlsBlocked>>,
    time: Res<Time>,
    windows: Query<&Window>,
    mut flies: Query<(&ChildOf, &mut Firefly, &mut Transform)>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    for (parent, mut fly, mut transform) in &mut flies {
        let Ok(window) = windows.get(parent.parent()) else { continue };
        let t = time.elapsed_secs();
        let dt = time.delta_secs().min(0.04);
        let target = window.cursor_position()
            .map(|p| (p - window.size() * 0.5) * Vec2::new(1., -1.))
            .unwrap_or_else(|| Vec2::new(70. * t.cos(), 42. * (2. * t).sin()));
        let delta = target - transform.translation.truncate();
        fly.velocity += delta * (45. * dt);
        fly.velocity *= (-6. * dt).exp();
        transform.translation += (fly.velocity * dt).extend(0.);
        transform.rotation = Quat::from_rotation_z(-fly.velocity.x * 0.002);
    }
}

#[derive(Default)]
struct Survey {
    open: u64,
    flags: u64,
}

const MINES: u64 = (1 << 3) | (1 << 8) | (1 << 12) | (1 << 22) | (1 << 27) | (1 << 31);

impl Survey {
    fn finished(&self) -> bool {
        self.open & MINES != 0 || self.open.count_ones() == 36 - MINES.count_ones()
    }

    fn choose(&mut self, index: usize, button: PointerButton) {
        let bit = 1 << index;
        if self.finished() || self.open & bit != 0 {
            return;
        }
        match button {
            PointerButton::Secondary => self.flags ^= bit,
            PointerButton::Primary if self.flags & bit == 0 => self.open |= bit,
            _ => {}
        }
    }

    fn count(&self, i: usize) -> usize {
        (0usize..36).filter(|&j| {
            MINES & (1 << j) != 0 && (i % 6).abs_diff(j % 6) <= 1 && (i / 6).abs_diff(j / 6) <= 1
        }).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_entities_follow_the_scene_and_keyboard_respects_blocking() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        for id in [
            "alien_cake_addict", "breakout", "contributors", "desk_toy",
            "game_menu", "loading_screen", "mines",
        ] {
            let world = app.world_mut();
            let root = world.spawn((Node::default(), Transform::default())).id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            world.insert_resource(ControlsBlocked(true));
            world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ArrowRight);
            app.update();
            let world = app.world_mut();
            if id == "desk_toy" {
                assert!(world.query::<&Window>().single(world).unwrap().transparent);
                assert_eq!(world.query::<&Firefly>().iter(world).count(), 1);
            } else {
                assert!(world.query::<&Piece>().iter(world).next().is_some());
                let game = world.query::<&Game>().single(world).unwrap();
                if id == "alien_cake_addict" {
                    assert!(matches!(game, Game::Picnic { visitor: 14, .. }));
                    world.insert_resource(ControlsBlocked(false));
                    app.update();
                    let world = app.world_mut();
                    let game = world.query::<&Game>().single(world).unwrap();
                    assert!(matches!(game, Game::Picnic { visitor: 15, .. }));
                }
            }
            let world = app.world_mut();
            world.despawn(root);
            assert!(world.query::<&Game>().iter(world).next().is_none());
            assert!(world.query::<&Piece>().iter(world).next().is_none());
            assert!(world.query::<&Window>().iter(world).next().is_none());
            assert!(world.query::<&Firefly>().iter(world).next().is_none());
        }
    }

    #[test]
    fn settings_persist_into_play_and_credits_can_be_selected() {
        let mut game = Game::Signal { page: Page::Menu, color: 0, hits: 0 };
        for i in [0, 0, 1, 1, 0] {
            game.choose(i, PointerButton::Primary);
        }
        assert!(matches!(game, Game::Signal { page: Page::Play, color: 1, hits: 1 }));
        assert_eq!(game.tile(0).unwrap().color, MINT);
        let mut crew = Game::Crew { phase: 0., selected: None };
        crew.choose(2, PointerButton::Primary);
        assert_eq!(crew.tile(CREW.len()).unwrap().text, CREW[2].1);
    }

    #[test]
    fn islands_load_before_movement_and_picnic_rewards_collection() {
        for number in [1, 2] {
            let mut level = Island { number, ..default() };
            level.load(0.5);
            assert!(!level.ready());
            level.load(1.);
            assert!(level.ready());
            let mut game = Game::Island(level);
            game.choose(1, PointerButton::Primary);
            assert!(matches!(game, Game::Island(Island { player: 1, .. })));
        }
        let mut game = Game::Picnic { visitor: 5, cake: 11, score: 0 };
        game.choose(6, PointerButton::Primary);
        assert!(matches!(game, Game::Picnic { visitor: 5, .. }));
        game.choose(11, PointerButton::Primary);
        assert!(matches!(game, Game::Picnic { visitor: 11, score: 1, cake } if cake != 11));
    }

    #[test]
    fn fruit_and_paddle_reverse_the_seed() {
        let mut game = Canopy::new();
        game.flying = true;
        // Approach the exposed bottom row rather than starting inside the next fruit.
        let index = BRICKS - 3;
        game.ball = fruit(index) + Vec2::Y * 6.;
        game.advance(0.02, 0.);
        assert!(game.picked[index] && game.velocity.y > 0.);
        game.ball = Vec2::new(55., 88.);
        game.advance(0.02, 0.);
        assert!(game.velocity.y < 0. && game.velocity.x > 0.);
    }

    #[test]
    fn flags_protect_cells_and_mines_end_the_round() {
        let mut survey = Survey::default();
        assert_eq!(survey.count(2), 2);
        survey.choose(3, PointerButton::Secondary);
        survey.choose(3, PointerButton::Primary);
        assert!(!survey.finished());
        survey.choose(3, PointerButton::Secondary);
        survey.choose(3, PointerButton::Primary);
        assert!(survey.finished());
        survey.choose(4, PointerButton::Primary);
        assert_eq!(survey.open, 1 << 3);
    }
}
