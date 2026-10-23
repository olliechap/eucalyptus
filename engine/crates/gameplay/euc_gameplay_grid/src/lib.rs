//! Movement on a grid: a pawn that steps one cell at a time in four directions, turns in place,
//! bumps into what blocks it, and jumps over ledges, as top-down tile games move. The game
//! says what each cell allows through a callback, so the mover knows nothing of maps.
//!
//! [`GridMover`] runs on the fixed tick: hand it the direction held this tick (from input, a
//! script or a bot) and it reports what happened as [`GridEvent`]s. [`Wander`] picks directions
//! for a pawn that strolls around a home cell, from a seeded stream so it replays the same.
//!
//! This is genre code for tile games, so it lives beside the gameplay framework rather than in
//! it (RFC-002).

#![forbid(unsafe_code)]

use euc_math::{Rng, StreamId};
use serde::{Deserialize, Serialize};

/// A grid cell, as column and row. Rows grow downwards.
pub type Cell = (i32, i32);

/// One of four directions on a grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Dir4 {
    Down,
    Up,
    Left,
    Right,
}

impl Dir4 {
    pub const ALL: [Dir4; 4] = [Dir4::Down, Dir4::Up, Dir4::Left, Dir4::Right];

    /// The change in column and row of one step.
    pub const fn delta(self) -> (i32, i32) {
        match self {
            Dir4::Down => (0, 1),
            Dir4::Up => (0, -1),
            Dir4::Left => (-1, 0),
            Dir4::Right => (1, 0),
        }
    }

    pub const fn opposite(self) -> Dir4 {
        match self {
            Dir4::Down => Dir4::Up,
            Dir4::Up => Dir4::Down,
            Dir4::Left => Dir4::Right,
            Dir4::Right => Dir4::Left,
        }
    }

    /// The cell `cells` steps from `from` this way.
    pub const fn step(self, from: Cell, cells: i32) -> Cell {
        let (dx, dy) = self.delta();
        (from.0 + dx * cells, from.1 + dy * cells)
    }

    /// The direction from `from` to an orthogonal neighbour `to`, if it is one.
    pub fn between(from: Cell, to: Cell) -> Option<Dir4> {
        Dir4::ALL.into_iter().find(|d| d.step(from, 1) == to)
    }
}

/// What a cell lets a mover do when it tries to step into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enter {
    /// Something is in the way; the mover turns to face it and bumps.
    Blocked,
    /// The mover walks into the cell.
    Walk,
    /// The mover jumps `cells` cells this way, over what is between (a ledge).
    Jump { cells: u8 },
}

/// Timings, in fixed ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridParams {
    /// Ticks to walk one cell.
    pub step_ticks: u32,
    /// Ticks a direction must be held after a turn before the mover steps that way. 0 steps at
    /// once, as most non-player pawns do.
    pub turn_ticks: u32,
    /// Ticks a bump lasts before the mover can try again.
    pub bump_ticks: u32,
    /// Ticks per cell of a jump.
    pub jump_ticks_per_cell: u32,
}

impl Default for GridParams {
    fn default() -> Self {
        Self {
            step_ticks: 16,
            turn_ticks: 0,
            bump_ticks: 16,
            jump_ticks_per_cell: 8,
        }
    }
}

/// What a mover did on a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridEvent {
    /// Turned to face a new direction without moving.
    Turned(Dir4),
    /// Started walking or jumping from one cell to another.
    Started { from: Cell, to: Cell, jump: bool },
    /// Tried to step and was blocked.
    Bumped(Dir4),
    /// Reached a cell.
    Arrived { cell: Cell, dir: Dir4 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    Turning {
        left: u32,
    },
    Bumping {
        left: u32,
    },
    Moving {
        dir: Dir4,
        to: Cell,
        elapsed: u32,
        total: u32,
        jump: bool,
    },
}

/// A pawn on a grid. `cell` is where it stands, or the cell it is leaving while it moves.
#[derive(Clone, Debug, PartialEq)]
pub struct GridMover {
    pub cell: Cell,
    pub facing: Dir4,
    pub params: GridParams,
    state: State,
    /// Steps taken, for walking animation frames.
    steps: u32,
}

impl GridMover {
    pub fn new(cell: Cell, facing: Dir4, params: GridParams) -> Self {
        Self {
            cell,
            facing,
            params,
            state: State::Idle,
            steps: 0,
        }
    }

    /// Puts the mover on `cell` at once, stopping whatever it was doing (a warp).
    pub fn place(&mut self, cell: Cell, facing: Dir4) {
        self.cell = cell;
        self.facing = facing;
        self.state = State::Idle;
    }

    /// Whether it is between cells.
    pub fn is_moving(&self) -> bool {
        matches!(self.state, State::Moving { .. })
    }

    /// Whether it is jumping.
    pub fn is_jumping(&self) -> bool {
        matches!(self.state, State::Moving { jump: true, .. })
    }

    /// Whether it is free to take a new direction: not moving, turning or bumping.
    pub fn is_idle(&self) -> bool {
        self.state == State::Idle
    }

    /// Whether it is bumping into something.
    pub fn is_bumping(&self) -> bool {
        matches!(self.state, State::Bumping { .. })
    }

    /// Steps taken so far, which picks the walking frame.
    pub fn steps(&self) -> u32 {
        self.steps
    }

    /// The cell it is moving to, while it moves.
    pub fn target(&self) -> Option<Cell> {
        match self.state {
            State::Moving { to, .. } => Some(to),
            _ => None,
        }
    }

    /// The cells it stands on or is entering: what other movers must not step into.
    pub fn occupies(&self, cell: Cell) -> bool {
        self.cell == cell || self.target() == Some(cell)
    }

    /// How far through the current move it is, from 0 to 1; 0 when not moving.
    pub fn progress(&self) -> f32 {
        match self.state {
            State::Moving { elapsed, total, .. } if total > 0 => elapsed as f32 / total as f32,
            _ => 0.0,
        }
    }

    /// Its offset from `cell` in pixels, for cells `cell_px` wide, rounded towards `cell`.
    pub fn pixel_offset(&self, cell_px: i32) -> (i32, i32) {
        match self.state {
            State::Moving {
                dir,
                to,
                elapsed,
                total,
                ..
            } if total > 0 => {
                let cells = (to.0 - self.cell.0).abs() + (to.1 - self.cell.1).abs();
                let px = cells * cell_px * elapsed as i32 / total as i32;
                let (dx, dy) = dir.delta();
                (dx * px, dy * px)
            }
            _ => (0, 0),
        }
    }

    /// How high above the ground it is during a jump, in pixels, for an arc that peaks at
    /// `peak_px` half way; 0 when not jumping.
    pub fn jump_height(&self, peak_px: i32) -> i32 {
        match self.state {
            State::Moving {
                elapsed,
                total,
                jump: true,
                ..
            } if total > 0 => {
                let t = elapsed as f32 / total as f32;
                (4.0 * t * (1.0 - t) * peak_px as f32).round() as i32
            }
            _ => 0,
        }
    }

    /// One tick. `intent` is the direction held, if any. `can_enter(cell, dir)` says what
    /// stepping into `cell` going `dir` does. Returns what happened, in order; arriving and
    /// starting the next step can both happen on one tick, so a held direction walks without
    /// a pause.
    pub fn tick(
        &mut self,
        intent: Option<Dir4>,
        mut can_enter: impl FnMut(Cell, Dir4) -> Enter,
    ) -> Vec<GridEvent> {
        let mut events = Vec::new();
        match self.state {
            State::Moving {
                dir,
                to,
                elapsed,
                total,
                jump,
            } => {
                let elapsed = elapsed + 1;
                if elapsed < total {
                    self.state = State::Moving {
                        dir,
                        to,
                        elapsed,
                        total,
                        jump,
                    };
                    return events;
                }
                self.cell = to;
                self.state = State::Idle;
                events.push(GridEvent::Arrived { cell: to, dir });
                // Keep walking while the same way is held; anything else waits a tick, so
                // the game can react to the arrival (a warp, an encounter) first.
                if intent == Some(dir) {
                    self.try_step(dir, &mut can_enter, &mut events);
                }
            }
            State::Turning { left } => match intent {
                None => self.state = State::Idle,
                Some(dir) if dir != self.facing => self.turn(dir, &mut events),
                Some(dir) => {
                    if left <= 1 {
                        self.state = State::Idle;
                        self.try_step(dir, &mut can_enter, &mut events);
                    } else {
                        self.state = State::Turning { left: left - 1 };
                    }
                }
            },
            State::Bumping { left } => {
                self.state = if left <= 1 {
                    State::Idle
                } else {
                    State::Bumping { left: left - 1 }
                };
                if let Some(dir) = intent.filter(|d| *d != self.facing) {
                    self.state = State::Idle;
                    self.turn(dir, &mut events);
                }
            }
            State::Idle => {
                if let Some(dir) = intent {
                    if dir != self.facing && self.params.turn_ticks > 0 {
                        self.turn(dir, &mut events);
                    } else {
                        self.try_step(dir, &mut can_enter, &mut events);
                    }
                }
            }
        }
        events
    }

    fn turn(&mut self, dir: Dir4, events: &mut Vec<GridEvent>) {
        self.facing = dir;
        self.state = State::Turning {
            left: self.params.turn_ticks,
        };
        events.push(GridEvent::Turned(dir));
    }

    fn try_step(
        &mut self,
        dir: Dir4,
        can_enter: &mut impl FnMut(Cell, Dir4) -> Enter,
        events: &mut Vec<GridEvent>,
    ) {
        self.facing = dir;
        let next = dir.step(self.cell, 1);
        let (to, total, jump) = match can_enter(next, dir) {
            Enter::Blocked => {
                self.state = State::Bumping {
                    left: self.params.bump_ticks.max(1),
                };
                events.push(GridEvent::Bumped(dir));
                return;
            }
            Enter::Walk => (next, self.params.step_ticks, false),
            Enter::Jump { cells } => {
                let cells = u32::from(cells.max(1));
                (
                    dir.step(self.cell, cells as i32),
                    self.params.jump_ticks_per_cell * cells,
                    true,
                )
            }
        };
        self.steps = self.steps.wrapping_add(1);
        events.push(GridEvent::Started {
            from: self.cell,
            to,
            jump,
        });
        if total == 0 {
            self.cell = to;
            events.push(GridEvent::Arrived { cell: to, dir });
            return;
        }
        self.state = State::Moving {
            dir,
            to,
            elapsed: 0,
            total,
            jump,
        };
    }
}

/// The directions a wandering pawn may take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WanderAxes {
    #[default]
    Any,
    Vertical,
    Horizontal,
}

/// Picks directions for a pawn that strolls near a home cell: after a random pause it tries a
/// random allowed direction, and heads back when a step would leave `radius` cells of home.
#[derive(Clone, Debug)]
pub struct Wander {
    pub home: Cell,
    pub radius: i32,
    pub axes: WanderAxes,
    /// The shortest and longest pause between steps, in ticks.
    pub pause: (u32, u32),
    rng: Rng,
    wait: u32,
}

impl Wander {
    /// A wanderer seeded with `seed`; equal seeds wander the same.
    pub fn new(home: Cell, radius: i32, axes: WanderAxes, pause: (u32, u32), seed: u64) -> Self {
        let mut rng = Rng::stream(seed, StreamId(0x5741_4e44));
        let wait = pause_ticks(&mut rng, pause);
        Self {
            home,
            radius,
            axes,
            pause,
            rng,
            wait,
        }
    }

    /// The direction to hold this tick for `mover`.
    pub fn intent(&mut self, mover: &GridMover) -> Option<Dir4> {
        if !mover.is_idle() {
            return None;
        }
        if self.wait > 0 {
            self.wait -= 1;
            return None;
        }
        self.wait = pause_ticks(&mut self.rng, self.pause);
        let choices: &[Dir4] = match self.axes {
            WanderAxes::Any => &Dir4::ALL,
            WanderAxes::Vertical => &[Dir4::Down, Dir4::Up],
            WanderAxes::Horizontal => &[Dir4::Left, Dir4::Right],
        };
        let dir = choices[self.rng.range_u32(0..choices.len() as u32) as usize];
        let next = dir.step(mover.cell, 1);
        let far = (next.0 - self.home.0)
            .abs()
            .max((next.1 - self.home.1).abs());
        Some(if far > self.radius {
            dir.opposite()
        } else {
            dir
        })
    }
}

/// A queue of steps a pawn walks in order, such as a scripted walk or a route to a cell. Each
/// tick it hands the next direction to [`GridMover::tick`], and drops a step once the mover
/// has started it ([`PathFollower::observe`]). A blocked step stays queued and is tried again,
/// so a pawn waits for whoever stands in its way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathFollower {
    steps: std::collections::VecDeque<Dir4>,
    /// Bumps in a row on the current step, for a caller that gives up on a blocked path.
    pub bumps: u32,
}

impl PathFollower {
    /// A follower with these steps queued.
    pub fn new(steps: impl IntoIterator<Item = Dir4>) -> Self {
        Self {
            steps: steps.into_iter().collect(),
            bumps: 0,
        }
    }

    /// Queues one more step.
    pub fn push(&mut self, dir: Dir4) {
        self.steps.push_back(dir);
    }

    /// Drops every queued step.
    pub fn clear(&mut self) {
        self.steps.clear();
        self.bumps = 0;
    }

    /// Whether every step has been started.
    pub fn is_done(&self) -> bool {
        self.steps.is_empty()
    }

    /// Steps not started yet.
    pub fn remaining(&self) -> usize {
        self.steps.len()
    }

    /// The direction to hold this tick: the next step, held through the current one so the
    /// mover walks on without a pause when the next step goes the same way.
    pub fn intent(&self) -> Option<Dir4> {
        self.steps.front().copied()
    }

    /// Takes note of what the mover did with the intent: a started step is dropped, and a
    /// bump is counted.
    pub fn observe(&mut self, events: &[GridEvent]) {
        for e in events {
            match e {
                GridEvent::Started { .. } => {
                    self.steps.pop_front();
                    self.bumps = 0;
                }
                GridEvent::Bumped(_) => self.bumps += 1,
                _ => {}
            }
        }
    }
}

/// The shortest walk from `from` to a cell `goal` accepts, over cells `passable` allows (the
/// goal cell itself need not be passable, so a pawn can walk up to someone). Looks at no more
/// than `limit` cells; `None` when no walk is found. A walk to where it stands is empty.
pub fn find_path(
    from: Cell,
    goal: impl Fn(Cell) -> bool,
    passable: impl Fn(Cell) -> bool,
    limit: usize,
) -> Option<Vec<Dir4>> {
    if goal(from) {
        return Some(Vec::new());
    }
    let mut came: std::collections::BTreeMap<Cell, (Cell, Dir4)> =
        std::collections::BTreeMap::new();
    let mut queue = std::collections::VecDeque::from([from]);
    let mut found = None;
    'search: while let Some(c) = queue.pop_front() {
        for d in Dir4::ALL {
            let n = d.step(c, 1);
            if n == from || came.contains_key(&n) {
                continue;
            }
            if goal(n) {
                came.insert(n, (c, d));
                found = Some(n);
                break 'search;
            }
            if passable(n) {
                came.insert(n, (c, d));
                queue.push_back(n);
            }
        }
        if came.len() > limit {
            return None;
        }
    }
    let mut c = found?;
    let mut path = Vec::new();
    while c != from {
        let (prev, d) = *came.get(&c)?;
        path.push(d);
        c = prev;
    }
    path.reverse();
    Some(path)
}

/// Whether a pawn at `from` facing `facing` sees `target`: straight ahead, no more than `range`
/// cells away, with every cell between `clear`. Returns how many cells away it is.
pub fn sees(
    from: Cell,
    facing: Dir4,
    range: u32,
    target: Cell,
    clear: impl Fn(Cell) -> bool,
) -> Option<u32> {
    for n in 1..=range as i32 {
        let c = facing.step(from, n);
        if c == target {
            return Some(n as u32);
        }
        if !clear(c) {
            return None;
        }
    }
    None
}

fn pause_ticks(rng: &mut Rng, (lo, hi): (u32, u32)) -> u32 {
    if hi <= lo {
        lo
    } else {
        rng.range_u32(lo..hi + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> GridParams {
        GridParams {
            step_ticks: 4,
            turn_ticks: 2,
            bump_ticks: 3,
            jump_ticks_per_cell: 2,
        }
    }

    fn open(_: Cell, _: Dir4) -> Enter {
        Enter::Walk
    }

    #[test]
    fn a_held_direction_walks_cell_after_cell_without_a_pause() {
        let mut m = GridMover::new((0, 0), Dir4::Down, params());
        let e = m.tick(Some(Dir4::Down), open);
        assert_eq!(
            e,
            vec![GridEvent::Started {
                from: (0, 0),
                to: (0, 1),
                jump: false
            }]
        );
        for _ in 0..2 {
            assert!(m.tick(Some(Dir4::Down), open).is_empty());
        }
        assert_eq!(m.pixel_offset(16), (0, 8));
        assert!(m.tick(Some(Dir4::Down), open).is_empty());
        let e = m.tick(Some(Dir4::Down), open);
        assert_eq!(
            e[0],
            GridEvent::Arrived {
                cell: (0, 1),
                dir: Dir4::Down
            }
        );
        assert!(matches!(e[1], GridEvent::Started { to: (0, 2), .. }));
        assert_eq!(m.steps(), 2);
    }

    #[test]
    fn tapping_a_new_direction_turns_in_place_and_holding_it_steps() {
        let mut m = GridMover::new((3, 3), Dir4::Down, params());
        assert_eq!(
            m.tick(Some(Dir4::Left), open),
            vec![GridEvent::Turned(Dir4::Left)]
        );
        assert_eq!(m.facing, Dir4::Left);
        // Let go: it stays put, facing left.
        assert!(m.tick(None, open).is_empty());
        assert!(m.is_idle());
        assert_eq!(m.cell, (3, 3));
        // Facing that way already, it steps at once.
        let e = m.tick(Some(Dir4::Left), open);
        assert!(matches!(e[0], GridEvent::Started { to: (2, 3), .. }));
        // A held turn steps after turn_ticks.
        let mut m = GridMover::new((0, 0), Dir4::Down, params());
        m.tick(Some(Dir4::Right), open);
        assert!(m.tick(Some(Dir4::Right), open).is_empty());
        assert!(matches!(
            m.tick(Some(Dir4::Right), open)[0],
            GridEvent::Started { to: (1, 0), .. }
        ));
    }

    #[test]
    fn walls_bump_and_ledges_jump() {
        let mut m = GridMover::new((0, 0), Dir4::Up, params());
        let wall = |_: Cell, _: Dir4| Enter::Blocked;
        assert_eq!(
            m.tick(Some(Dir4::Up), wall),
            vec![GridEvent::Bumped(Dir4::Up)]
        );
        assert!(m.is_bumping());
        assert_eq!(m.cell, (0, 0));
        for _ in 0..3 {
            m.tick(None, wall);
        }
        assert!(m.is_idle());
        let ledge = |_: Cell, d: Dir4| {
            if d == Dir4::Down {
                Enter::Jump { cells: 2 }
            } else {
                Enter::Blocked
            }
        };
        let mut m = GridMover::new((0, 0), Dir4::Down, params());
        let e = m.tick(Some(Dir4::Down), ledge);
        assert_eq!(
            e,
            vec![GridEvent::Started {
                from: (0, 0),
                to: (0, 2),
                jump: true
            }]
        );
        m.tick(None, ledge);
        assert!(m.jump_height(8) > 0);
        assert_eq!(m.pixel_offset(16), (0, 8));
        m.tick(None, ledge);
        m.tick(None, ledge);
        let e = m.tick(None, ledge);
        assert_eq!(
            e,
            vec![GridEvent::Arrived {
                cell: (0, 2),
                dir: Dir4::Down
            }]
        );
        assert!(m.occupies((0, 2)));
    }

    #[test]
    fn a_follower_walks_its_steps_and_waits_when_blocked() {
        let mut m = GridMover::new(
            (0, 0),
            Dir4::Down,
            GridParams {
                turn_ticks: 0,
                ..params()
            },
        );
        let mut f = PathFollower::new([Dir4::Right, Dir4::Right, Dir4::Down]);
        let mut wall = true;
        for _ in 0..60 {
            // The first cell is blocked for a while, then clears.
            let e = m.tick(f.intent(), |c, _| {
                if wall && c == (1, 0) {
                    Enter::Blocked
                } else {
                    Enter::Walk
                }
            });
            f.observe(&e);
            if f.bumps >= 2 {
                wall = false;
            }
        }
        assert!(f.is_done());
        assert_eq!(m.cell, (2, 1));
    }

    #[test]
    fn paths_go_round_walls_and_sight_stops_at_them() {
        // A wall at x = 1 except at y = 3.
        let open = |c: Cell| c.0 >= 0 && c.1 >= 0 && c.0 < 4 && c.1 < 4 && (c.0 != 1 || c.1 == 3);
        let path = find_path((0, 0), |c| c == (2, 0), open, 100).unwrap();
        assert_eq!(path.len(), 8);
        let mut c = (0, 0);
        for d in &path {
            c = d.step(c, 1);
            assert!(open(c));
        }
        assert_eq!(c, (2, 0));
        assert_eq!(find_path((0, 0), |c| c == (0, 0), open, 10), Some(vec![]));
        assert_eq!(find_path((0, 0), |c| c == (9, 9), open, 100), None);
        // The goal need not be walkable: walking up to someone.
        let path = find_path((0, 3), |c| c == (0, 0), |c| open(c) && c != (0, 0), 100).unwrap();
        assert_eq!(path, vec![Dir4::Up; 3]);
        assert_eq!(sees((0, 0), Dir4::Right, 4, (3, 0), |_| true), Some(3));
        assert_eq!(sees((0, 0), Dir4::Right, 2, (3, 0), |_| true), None);
        assert_eq!(sees((0, 0), Dir4::Right, 4, (3, 0), |c| c != (1, 0)), None);
        assert_eq!(sees((0, 0), Dir4::Down, 4, (3, 0), |_| true), None);
    }

    #[test]
    fn a_wanderer_stays_near_home_and_replays_the_same() {
        let run = |seed| {
            let mut m = GridMover::new(
                (5, 5),
                Dir4::Down,
                GridParams {
                    turn_ticks: 0,
                    ..params()
                },
            );
            let mut w = Wander::new((5, 5), 1, WanderAxes::Any, (0, 3), seed);
            let mut path = Vec::new();
            for _ in 0..400 {
                let intent = w.intent(&m);
                m.tick(intent, open);
                assert!(
                    (m.cell.0 - 5).abs() <= 1 && (m.cell.1 - 5).abs() <= 1,
                    "{:?}",
                    m.cell
                );
                path.push(m.cell);
            }
            path
        };
        assert_eq!(run(9), run(9));
        assert_ne!(run(9), run(10));
        let mut m = GridMover::new((0, 0), Dir4::Down, params());
        let mut w = Wander::new((0, 0), 4, WanderAxes::Vertical, (0, 0), 1);
        for _ in 0..50 {
            if let Some(d) = w.intent(&m) {
                assert!(matches!(d, Dir4::Up | Dir4::Down));
            }
            m.tick(None, open);
        }
    }
}
