use bevy::{math::CompassOctant, prelude::*, window::WindowPosition};

#[derive(Debug, Clone, Copy)]
enum Mode {
    Move,
    Resize,
    None,
}

#[derive(Component)]
pub(super) struct Drag {
    mode: Mode,
    direction: CompassOctant,
    last_request: String,
}

impl Default for Drag {
    fn default() -> Self {
        Self {
            mode: Mode::Move,
            direction: CompassOctant::NorthWest,
            last_request: "None".into(),
        }
    }
}

impl Drag {
    pub(super) fn key(&mut self, key: KeyCode) {
        match key {
            KeyCode::KeyA => {
                self.mode = match self.mode {
                    Mode::Move => Mode::Resize,
                    Mode::Resize => Mode::None,
                    Mode::None => Mode::Move,
                };
            }
            KeyCode::KeyS | KeyCode::KeyD => {
                let step = if key == KeyCode::KeyS { 7 } else { 1 };
                self.direction =
                    CompassOctant::from_index((self.direction.to_index() + step) % 8).unwrap();
            }
            _ => {}
        }
    }

    pub(super) fn press(&mut self, window: &mut Window) {
        // Keep the lab's border hit targets in Move. In Resize the selected
        // direction applies everywhere, even on another edge.
        let direction = match self.mode {
            Mode::Move => window.cursor_position().and_then(|p| edge(p, window.size())),
            Mode::Resize => Some(self.direction),
            Mode::None => {
                self.last_request = "None".into();
                return;
            }
        };
        self.last_request = if let Some(direction) = direction {
            window.start_drag_resize(direction);
            format!("Resize {direction:?}")
        } else {
            window.start_drag_move();
            "Move".into()
        };
    }

    pub(super) fn readout(&self, window: &Window) -> String {
        // A backend may decline a request or withhold desktop coordinates.
        // Report observed geometry separately, never infer it from the click.
        let position = match window.position {
            WindowPosition::At(p) => format!("{}, {}", p.x, p.y),
            _ => "unreported".into(),
        };
        format!(
            "A • Left click: {:?}    S / D • Direction: {:?}\n\
             Move: drag inside to move or an edge to resize\n\
             Last request: {}    Esc • close\n\
             Position: {position}    Size: {} × {} px",
            self.mode,
            self.direction,
            self.last_request,
            window.physical_width(),
            window.physical_height(),
        )
    }
}

fn edge(p: Vec2, size: Vec2) -> Option<CompassOctant> {
    use CompassOctant::*;
    let side = |distance: f32, extent: f32| {
        if distance < 16.0 {
            -1
        } else if distance > extent - 16.0 {
            1
        } else {
            0
        }
    };
    Some(match (side(p.x, size.x), side(p.y, size.y)) {
        (-1, -1) => NorthWest,
        (0, -1) => North,
        (1, -1) => NorthEast,
        (-1, 0) => West,
        (1, 0) => East,
        (-1, 1) => SouthWest,
        (0, 1) => South,
        (1, 1) => SouthEast,
        _ => return None,
    })
}
