//! Explorer bots: a small Go-Explore. The bot keeps an archive of the cells it has visited, each
//! with a snapshot taken the first time it got there. It wanders from a cell for a while,
//! holding directions that lead to cells it has not archived when there are any (novelty) and
//! random ones otherwise, then returns to a promising archived cell, one rarely visited and
//! rarely returned to, by restoring that cell's snapshot, and wanders on from there.
//! It is scored on coverage: archived cells over the map's navigable cells.

use std::collections::BTreeMap;

use euc_math::{Rng, StreamId, WorldPos};

use crate::{move_frame, BotObservation, BotSetup, InputFrame, PlaytestBot, SnapshotId};

/// Ticks of wandering between returns.
const EXPLORE_TICKS: u32 = 90;
/// Ticks a wandering direction is held, at least and below at most.
const HOLD_TICKS: std::ops::Range<u32> = 8..40;

/// The coverage cell `pos` is in, on the X–Z grid of `cell_m` metres.
pub fn cell_of(pos: WorldPos, cell_m: f64) -> (i64, i64) {
    let size = cell_m.max(1e-3);
    (
        (pos.0.x / size).floor() as i64,
        (pos.0.z / size).floor() as i64,
    )
}

#[derive(Clone, Copy, Debug, Default)]
struct Cell {
    snapshot: Option<SnapshotId>,
    visits: u32,
    chosen: u32,
}

/// Explores by returning to its least-chosen archived cell and wandering on.
pub struct ExplorerBot {
    rng: Rng,
    setup: Option<BotSetup>,
    archive: BTreeMap<(i64, i64), Cell>,
    /// A new cell waiting for its snapshot.
    pending: Option<(i64, i64)>,
    restore: Option<SnapshotId>,
    direction: (f32, f32),
    hold: u32,
    explore_left: u32,
}

impl Default for ExplorerBot {
    fn default() -> Self {
        Self::new()
    }
}

impl ExplorerBot {
    pub fn new() -> Self {
        Self {
            rng: Rng::stream(0, StreamId::from_name("explorer")),
            setup: None,
            archive: BTreeMap::new(),
            pending: None,
            restore: None,
            direction: (0.0, 0.0),
            hold: 0,
            explore_left: EXPLORE_TICKS,
        }
    }

    /// Cells visited so far.
    pub fn cells(&self) -> usize {
        self.archive.len()
    }

    /// The archived cell to return to: Go-Explore's weight, highest for cells rarely visited
    /// and rarely returned to, raised for cells beside unreached ones; the first cell in order
    /// breaks ties.
    fn frontier(&self) -> Option<((i64, i64), SnapshotId)> {
        let weight = |entry: &Cell| {
            1.0 / (f64::from(entry.chosen) + 1.0).sqrt()
                + 1.0 / (f64::from(entry.visits) + 1.0).sqrt()
        };
        let mut best: Option<((i64, i64), SnapshotId, f64)> = None;
        for (cell, entry) in &self.archive {
            let Some(snapshot) = entry.snapshot else {
                continue;
            };
            // Cells next to ones never reached are the frontier. A wall's cells are never
            // reached either, but returning there wears their weight down.
            let open = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .filter(|(dx, dz)| !self.archive.contains_key(&(cell.0 + dx, cell.1 + dz)))
                .count();
            let w = weight(entry) * (1.0 + open as f64 / 4.0);
            if best.is_none_or(|(_, _, b)| w > b) {
                best = Some((*cell, snapshot, w));
            }
        }
        best.map(|(cell, snapshot, _)| (cell, snapshot))
    }

    /// A direction toward a cell not archived yet, two cells away, when one of eight is;
    /// otherwise a random one.
    fn pick_direction(&mut self, pos: WorldPos, cell_m: f64) -> (f32, f32) {
        let mut novel = Vec::new();
        for i in 0..8 {
            let angle = i as f64 * std::f64::consts::FRAC_PI_4;
            let (dx, dz) = (angle.cos(), angle.sin());
            let ahead = WorldPos(euc_math::DVec3::new(
                pos.0.x + dx * 2.0 * cell_m,
                pos.0.y,
                pos.0.z + dz * 2.0 * cell_m,
            ));
            if !self.archive.contains_key(&cell_of(ahead, cell_m)) {
                novel.push((dx as f32, dz as f32));
            }
        }
        if !novel.is_empty() {
            return novel[self.rng.range_u32(0..novel.len() as u32) as usize];
        }
        let angle = self.rng.f32() * std::f32::consts::TAU;
        (angle.cos(), angle.sin())
    }
}

impl PlaytestBot for ExplorerBot {
    fn kind(&self) -> &'static str {
        "explorer"
    }

    fn reset(&mut self, seed: u64, setup: &BotSetup) {
        *self = Self::new();
        self.rng = Rng::stream(seed, StreamId::from_name("explorer"));
        self.setup = Some(setup.clone());
    }

    fn act(&mut self, obs: &BotObservation, tick: u64) -> InputFrame {
        let Some(setup) = self.setup.clone() else {
            return InputFrame::new(tick, 0);
        };
        let cell = cell_of(obs.pose, setup.cell_m);
        let entry = self.archive.entry(cell).or_default();
        entry.visits += 1;
        if entry.snapshot.is_none() && self.pending.is_none() {
            self.pending = Some(cell);
        }
        if self.explore_left == 0 {
            self.explore_left = EXPLORE_TICKS;
            self.hold = 0;
            if let Some((cell, snapshot)) = self.frontier() {
                if let Some(entry) = self.archive.get_mut(&cell) {
                    entry.chosen += 1;
                }
                self.restore = Some(snapshot);
                return InputFrame::new(tick, setup.axes);
            }
        }
        self.explore_left -= 1;
        if self.hold == 0 {
            self.direction = self.pick_direction(obs.pose, setup.cell_m);
            self.hold = self.rng.range_u32(HOLD_TICKS);
        }
        self.hold -= 1;
        move_frame(&setup, tick, self.direction.0, self.direction.1)
    }

    fn wants_restore(&mut self) -> Option<SnapshotId> {
        self.restore.take()
    }

    fn wants_snapshot(&mut self) -> bool {
        self.pending.is_some()
    }

    fn snapshot_taken(&mut self, id: SnapshotId) {
        if let Some(cell) = self.pending.take()
            && let Some(entry) = self.archive.get_mut(&cell)
        {
            entry.snapshot = Some(id);
        }
    }

    fn coverage(&self) -> Option<f64> {
        let cells = self.setup.as_ref()?.navigable_cells?;
        Some((self.archive.len() as f64 / cells.max(1) as f64).min(1.0))
    }
}
