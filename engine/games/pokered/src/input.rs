//! The Game Boy's buttons as the game reads them each tick, from the engine's input actions:
//! held state, and presses since the last tick. Bots and tests build a [`Pad`] directly.

use euc_gameplay::grid::Dir4;
use euc_input::{Binding, Control, InputAction, InputContext, Trigger};
use euc_platform::{KeyCode, PadButton};

pub const UP: InputAction = InputAction::button("pokered.up");
pub const DOWN: InputAction = InputAction::button("pokered.down");
pub const LEFT: InputAction = InputAction::button("pokered.left");
pub const RIGHT: InputAction = InputAction::button("pokered.right");
pub const A: InputAction = InputAction::button("pokered.a");
pub const B: InputAction = InputAction::button("pokered.b");
pub const START: InputAction = InputAction::button("pokered.start");
pub const SELECT: InputAction = InputAction::button("pokered.select");
/// Leaves the game (the engine's quit; the original has no such button).
pub const QUIT: InputAction = InputAction::button("pokered.quit");
/// Switches between the 2D view and the voxel view (Select does too).
pub const VIEW: InputAction = InputAction::button("pokered.view");

/// The actions and their default bindings: arrows or WASD, Z or Space for A, X or Backspace
/// for B, Enter for Start, Right Shift for Select, F2 for the view, Escape to quit; the pad's
/// d-pad, South, East, Start and Select.
pub fn input_desc() -> euc_client::InputDesc {
    let bind = |action: InputAction, controls: &[Control]| {
        controls
            .iter()
            .map(|c| Binding::new(action.id, c.clone(), Trigger::Down))
            .collect::<Vec<_>>()
    };
    let k = Control::Key;
    let p = Control::Gamepad;
    let mut ctx = InputContext::new("pokered", 10);
    for b in [
        bind(UP, &[k(KeyCode::Up), k(KeyCode::W), p(PadButton::DPadUp)]),
        bind(
            DOWN,
            &[k(KeyCode::Down), k(KeyCode::S), p(PadButton::DPadDown)],
        ),
        bind(
            LEFT,
            &[k(KeyCode::Left), k(KeyCode::A), p(PadButton::DPadLeft)],
        ),
        bind(
            RIGHT,
            &[k(KeyCode::Right), k(KeyCode::D), p(PadButton::DPadRight)],
        ),
        bind(
            A_BUTTON,
            &[
                k(KeyCode::Z),
                k(KeyCode::Space),
                k(KeyCode::J),
                p(PadButton::South),
            ],
        ),
        bind(
            B,
            &[
                k(KeyCode::X),
                k(KeyCode::Backspace),
                k(KeyCode::K),
                p(PadButton::East),
            ],
        ),
        bind(START, &[k(KeyCode::Enter), p(PadButton::Start)]),
        bind(SELECT, &[k(KeyCode::ShiftRight), p(PadButton::Select)]),
        bind(QUIT, &[k(KeyCode::Escape)]),
        bind(VIEW, &[k(KeyCode::F2)]),
    ]
    .into_iter()
    .flatten()
    {
        ctx = ctx.bind(b);
    }
    euc_client::InputDesc {
        actions: vec![
            UP, DOWN, LEFT, RIGHT, A_BUTTON, B, START, SELECT, QUIT, VIEW,
        ],
        contexts: vec![ctx],
    }
}

/// The A button's action (`A` is also a key name, so the constant reads clearer with this).
pub const A_BUTTON: InputAction = A;

/// The buttons held, and pressed since the last tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub a: bool,
    pub b: bool,
    pub start: bool,
    pub select: bool,
    pub a_pressed: bool,
    pub b_pressed: bool,
    pub start_pressed: bool,
    pub select_pressed: bool,
    /// A direction pressed this tick (for menus).
    pub dir_pressed: Option<Dir4>,
}

impl Pad {
    /// The pad after `held` this tick, given what was held last tick.
    pub fn next(prev: &Pad, held: Held) -> Pad {
        let dir_now = held.dir();
        let dir_before = Held::from(prev).dir();
        Pad {
            up: held.up,
            down: held.down,
            left: held.left,
            right: held.right,
            a: held.a,
            b: held.b,
            start: held.start,
            select: held.select,
            a_pressed: held.a && !prev.a,
            b_pressed: held.b && !prev.b,
            start_pressed: held.start && !prev.start,
            select_pressed: held.select && !prev.select,
            dir_pressed: dir_now.filter(|d| Some(*d) != dir_before),
        }
    }

    /// The direction held, one at a time: the last one in up, down, left, right order wins as
    /// the original reads the pad.
    pub fn dir(&self) -> Option<Dir4> {
        Held::from(self).dir()
    }

    /// A direction pressed this tick as a step for a menu cursor.
    pub fn dir_pressed(&self) -> Option<(i32, i32)> {
        self.dir_pressed.map(Dir4::delta)
    }

    /// Only nothing held: a pad for a tick with no input.
    pub fn idle() -> Pad {
        Pad::default()
    }
}

/// What is held on a tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub a: bool,
    pub b: bool,
    pub start: bool,
    pub select: bool,
}

impl Held {
    pub fn dir(&self) -> Option<Dir4> {
        if self.up {
            Some(Dir4::Up)
        } else if self.down {
            Some(Dir4::Down)
        } else if self.left {
            Some(Dir4::Left)
        } else if self.right {
            Some(Dir4::Right)
        } else {
            None
        }
    }

    /// Holding one direction.
    pub fn toward(dir: Dir4) -> Held {
        let mut h = Held::default();
        match dir {
            Dir4::Up => h.up = true,
            Dir4::Down => h.down = true,
            Dir4::Left => h.left = true,
            Dir4::Right => h.right = true,
        }
        h
    }

    pub fn a() -> Held {
        Held {
            a: true,
            ..Held::default()
        }
    }

    pub fn b() -> Held {
        Held {
            b: true,
            ..Held::default()
        }
    }

    pub fn start() -> Held {
        Held {
            start: true,
            ..Held::default()
        }
    }
}

impl From<&Pad> for Held {
    fn from(p: &Pad) -> Self {
        Held {
            up: p.up,
            down: p.down,
            left: p.left,
            right: p.right,
            a: p.a,
            b: p.b,
            start: p.start,
            select: p.select,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_fire_once_per_hold() {
        let p1 = Pad::next(&Pad::idle(), Held::a());
        assert!(p1.a && p1.a_pressed);
        let p2 = Pad::next(&p1, Held::a());
        assert!(p2.a && !p2.a_pressed);
        let p3 = Pad::next(&p2, Held::toward(Dir4::Up));
        assert_eq!(p3.dir_pressed, Some(Dir4::Up));
        assert_eq!(Pad::next(&p3, Held::toward(Dir4::Up)).dir_pressed, None);
    }
}
