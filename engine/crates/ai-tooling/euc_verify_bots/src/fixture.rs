//! A small grid world for testing bots and detectors: one-metre cells drawn in text, a pawn per
//! player moved only by its input frames, and snapshots.
//!
//! | Cell | Meaning |
//! |---|---|
//! | `#` | Wall: the pawn cannot enter |
//! | `.` | Floor |
//! | `S` | Floor, where the next player spawns |
//! | `G` | Glue: floor the pawn cannot leave, a stuck spot |
//! | `H` | A hole the floor forgot: the pawn sinks with no fall state, a fall-through bug |
//!
//! Row `r`, column `c` is the cell from `(c, r)` to `(c + 1, r + 1)` in world X and Z. Move
//! axis 0 is world X and axis 1 world Z.

use euc_math::{DVec3, Vec3, WorldPos};

use crate::{BotObservation, BotSetup, BotWorld, DetectorObservation, InputFrame, SnapshotId};

/// Fixed ticks per second.
pub const TICK_HZ: u32 = 60;
/// Pawn speed at full input, in m/s.
pub const SPEED: f64 = 4.0;
/// How fast a pawn sinks through a hole, in m/s.
const SINK: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pawn {
    pos: [f64; 3],
    vel: [f64; 3],
    moving: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct State {
    tick: u64,
    pawns: Vec<Pawn>,
}

/// A grid map with one pawn per spawn.
pub struct FixtureMap {
    rows: Vec<Vec<u8>>,
    state: State,
    snapshots: Vec<State>,
    /// Steps taken, the only thing that moves a pawn (with restores).
    pub steps: u64,
}

impl FixtureMap {
    /// A map from text rows; one pawn per `S`, in reading order, standing at the cell's centre.
    pub fn parse(text: &str) -> Self {
        let rows: Vec<Vec<u8>> = text
            .lines()
            .map(str::trim_end)
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.trim_start().as_bytes().to_vec())
            .collect();
        let mut pawns = Vec::new();
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if *cell == b'S' {
                    pawns.push(Pawn {
                        pos: [c as f64 + 0.5, 0.0, r as f64 + 0.5],
                        vel: [0.0; 3],
                        moving: false,
                    });
                }
            }
        }
        Self {
            rows,
            state: State { tick: 0, pawns },
            snapshots: Vec::new(),
            steps: 0,
        }
    }

    fn cell(&self, x: f64, z: f64) -> u8 {
        if x < 0.0 || z < 0.0 {
            return b'#';
        }
        self.rows
            .get(z as usize)
            .and_then(|row| row.get(x as usize))
            .copied()
            .unwrap_or(b'#')
    }

    /// Cells a pawn can stand in.
    pub fn navigable_cells(&self) -> usize {
        self.rows.iter().flatten().filter(|c| **c != b'#').count()
    }

    /// Where `player`'s pawn is.
    pub fn position(&self, player: u8) -> Option<[f64; 3]> {
        self.state.pawns.get(player as usize).map(|p| p.pos)
    }
}

impl BotWorld for FixtureMap {
    fn setup(&self) -> BotSetup {
        BotSetup {
            axes: 2,
            move_axes: [0, 1],
            tick_hz: TICK_HZ,
            navigable_cells: Some(self.navigable_cells()),
            cell_m: 1.0,
        }
    }

    fn players(&self) -> Vec<u8> {
        (0..self.state.pawns.len() as u8).collect()
    }

    fn tick(&self) -> u64 {
        self.state.tick
    }

    fn observe(&self, player: u8) -> BotObservation {
        let pawn = self.state.pawns[player as usize];
        BotObservation {
            player,
            pose: WorldPos(DVec3::new(pawn.pos[0], pawn.pos[1], pawn.pos[2])),
            velocity: Vec3 {
                x: pawn.vel[0] as f32,
                y: pawn.vel[1] as f32,
                z: pawn.vel[2] as f32,
            },
            on_ground: pawn.pos[1] >= 0.0,
            nav_cell: None,
            visible: Vec::new(),
            objectives: Vec::new(),
        }
    }

    fn detector_view(&self, player: u8) -> DetectorObservation {
        let pawn = self.state.pawns[player as usize];
        let here = self.cell(pawn.pos[0], pawn.pos[2]);
        DetectorObservation {
            bot: self.observe(player),
            input_active: pawn.moving,
            idle_intended: false,
            falling: false,
            ground_height: Some(0.0),
            kill_z: -50.0,
            in_bounds: here != b'#',
            bodies: Vec::new(),
            tick_ms: 0.1,
            tick_budget_ms: 1000.0 / f64::from(TICK_HZ),
            tick_hz: TICK_HZ,
        }
    }

    fn step(&mut self, inputs: &[(u8, InputFrame)]) -> Result<(), String> {
        let dt = 1.0 / f64::from(TICK_HZ);
        for (player, frame) in inputs {
            if frame.tick != self.state.tick {
                return Err(format!(
                    "player {player}'s frame is for tick {}, the world is at {}",
                    frame.tick, self.state.tick
                ));
            }
            let index = *player as usize;
            let Some(mut pawn) = self.state.pawns.get(index).copied() else {
                return Err(format!("no player {player}"));
            };
            let axis =
                |i: usize| f64::from(frame.axes.get(i).copied().unwrap_or(0.0)).clamp(-1.0, 1.0);
            let (ax, az) = (axis(0), axis(1));
            pawn.moving = ax != 0.0 || az != 0.0;
            let here = self.cell(pawn.pos[0], pawn.pos[2]);
            let speed = if here == b'G' { 0.0 } else { SPEED };
            pawn.vel = [ax * speed, 0.0, az * speed];
            let x = pawn.pos[0] + pawn.vel[0] * dt;
            if self.cell(x, pawn.pos[2]) != b'#' {
                pawn.pos[0] = x;
            }
            let z = pawn.pos[2] + pawn.vel[2] * dt;
            if self.cell(pawn.pos[0], z) != b'#' {
                pawn.pos[2] = z;
            }
            // Once through the floor it keeps sinking, wherever it walks.
            if self.cell(pawn.pos[0], pawn.pos[2]) == b'H' || pawn.pos[1] < 0.0 {
                pawn.vel[1] = -SINK;
                pawn.pos[1] -= SINK * dt;
            }
            self.state.pawns[index] = pawn;
        }
        self.state.tick += 1;
        self.steps += 1;
        Ok(())
    }

    fn snapshot(&mut self) -> Option<SnapshotId> {
        self.snapshots.push(self.state.clone());
        Some(SnapshotId(self.snapshots.len() as u64 - 1))
    }

    fn restore(&mut self, id: SnapshotId) -> bool {
        let Some(state) = self.snapshots.get(id.0 as usize) else {
            return false;
        };
        // The tick keeps counting: a restore moves the world, not time.
        let tick = self.state.tick;
        self.state = state.clone();
        self.state.tick = tick;
        true
    }
}
