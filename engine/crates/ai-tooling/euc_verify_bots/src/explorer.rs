//! Explorer bots: a small Go-Explore. The bot keeps an archive of the cells it has visited, each
//! with a snapshot taken the first time it got there. It wanders from a cell for a while,
//! holding directions that lead to cells it has not archived when there are any (novelty) and
//! random ones otherwise, then returns to a promising archived cell, one rarely visited and
//! rarely returned to, by restoring that cell's snapshot, and wanders on from there.
//! It is scored on coverage: archived cells over the map's navigable cells.
//!
//! The return is chosen a little each tick: every `act` weighs the next [`SCAN_PER_TICK`] archived
//! cells in order, wrapping round, and keeps the best seen since the last return, so one `act`
//! costs the same on any map (`verify.bot_act_budget_us`). On an archive bigger than a period's
//! scan, the best is from the cells weighed in that period.
//!
//! When it presses to move and does not, it lingers instead of returning: it tries each of eight
//! directions in turn and keeps the wander going for up to its linger time, so a stuck spot
//! holds it long enough for the stuck detector's window to fill. A wall lets it go at once,
//! since some direction moves it. It lingers once per cell: a spot it has already held is
//! found, so it moves on.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use euc_math::{Rng, StreamId, WorldPos};

use crate::{
    move_frame, BotObservation, BotSettings, BotSetup, InputFrame, PlaytestBot, SnapshotId,
};

/// Ticks of wandering between returns.
const EXPLORE_TICKS: u32 = 90;
/// Archived cells weighed for the next return in each `act`.
pub const SCAN_PER_TICK: usize = 32;
/// Ticks a wandering direction is held, at least and below at most.
const HOLD_TICKS: std::ops::Range<u32> = 8..40;
/// Ticks pressing without moving before the bot lingers, and that each lingering direction is
/// held.
const STILL_TICKS: u32 = 10;
/// Movement under this, in metres, is standing still.
const STILL_M: f64 = 1e-4;
/// Seconds past the stuck detector's window the bot lingers.
const LINGER_MARGIN_S: f64 = 1.0;
/// The largest `verify.detect.stuck_s` the setting allows.
const STUCK_S_MAX: f64 = 600.0;
/// The longest linger: past the longest stuck window by the margin, so the stuck detector can
/// fire at any setting (VER-25).
const LINGER_MAX_S: f64 = STUCK_S_MAX + LINGER_MARGIN_S;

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
    /// Neighbours (of four) not archived yet, kept as cells arrive.
    open: u8,
}

const NEIGHBOURS: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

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
    /// Where it stood last tick, and how many ticks it has pressed without moving.
    last_pos: Option<WorldPos>,
    still: u32,
    linger_s: f64,
    linger_left: u32,
    /// Cells it has lingered in to the end.
    lingered: BTreeSet<(i64, i64)>,
    /// The cell each archived snapshot belongs to, so a dropped one is found at once.
    by_snapshot: BTreeMap<SnapshotId, (i64, i64)>,
    /// The last cell weighed, and the best cell to return to weighed since the last return.
    scan_after: Option<(i64, i64)>,
    scan_best: Option<((i64, i64), SnapshotId, f64)>,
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
            last_pos: None,
            still: 0,
            linger_s: BotSettings::default().stuck_s + LINGER_MARGIN_S,
            linger_left: 0,
            lingered: BTreeSet::new(),
            by_snapshot: BTreeMap::new(),
            scan_after: None,
            scan_best: None,
        }
    }

    /// An explorer that lingers just past `verify.detect.stuck_s`, so the stuck detector fires.
    pub fn for_settings(settings: &BotSettings) -> Self {
        Self::new().with_linger_s(settings.stuck_s + LINGER_MARGIN_S)
    }

    /// Lingers `seconds`, at most [`LINGER_MAX_S`], on a spot where it cannot move; 0 never
    /// lingers, not even for a tick.
    pub fn with_linger_s(mut self, seconds: f64) -> Self {
        self.linger_s = seconds.clamp(0.0, LINGER_MAX_S);
        self
    }

    /// Cells visited so far.
    pub fn cells(&self) -> usize {
        self.archive.len()
    }

    /// Weighs the next [`SCAN_PER_TICK`] archived cells for the return: Go-Explore's weight,
    /// highest for cells rarely visited and rarely returned to, raised for cells beside unreached
    /// ones; the cell weighed first breaks ties.
    fn scan(&mut self) {
        let weight = |entry: &Cell| {
            1.0 / (f64::from(entry.chosen) + 1.0).sqrt()
                + 1.0 / (f64::from(entry.visits) + 1.0).sqrt()
        };
        let start = self.scan_after.map_or(Bound::Unbounded, Bound::Excluded);
        let mut last = None;
        for (cell, entry) in self
            .archive
            .range((start, Bound::Unbounded))
            .take(SCAN_PER_TICK)
        {
            last = Some(*cell);
            let Some(snapshot) = entry.snapshot else {
                continue;
            };
            // Cells next to ones never reached are the frontier. A wall's cells are never
            // reached either, but returning there wears their weight down.
            let w = weight(entry) * (1.0 + f64::from(entry.open) / 4.0);
            if self.scan_best.is_none_or(|(_, _, b)| w > b) {
                self.scan_best = Some((*cell, snapshot, w));
            }
        }
        // Past the last cell, start again from the first.
        self.scan_after = last;
    }

    /// The cell to return to: the best weighed since the last return, if it still has its
    /// snapshot.
    fn frontier(&mut self) -> Option<((i64, i64), SnapshotId)> {
        let (cell, snapshot, _) = self.scan_best.take()?;
        (self.archive.get(&cell)?.snapshot == Some(snapshot)).then_some((cell, snapshot))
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
        *self = Self::new().with_linger_s(self.linger_s);
        self.rng = Rng::stream(seed, StreamId::from_name("explorer"));
        self.setup = Some(setup.clone());
    }

    fn act(&mut self, obs: &BotObservation, tick: u64) -> InputFrame {
        let Some(setup) = self.setup.clone() else {
            return InputFrame::new(tick, 0);
        };
        let cell = cell_of(obs.pose, setup.cell_m);
        if !self.archive.contains_key(&cell) {
            let mut open = 0;
            for (dx, dz) in NEIGHBOURS {
                match self.archive.get_mut(&(cell.0 + dx, cell.1 + dz)) {
                    Some(next) => next.open = next.open.saturating_sub(1),
                    None => open += 1,
                }
            }
            self.archive.insert(
                cell,
                Cell {
                    open,
                    ..Cell::default()
                },
            );
        }
        let entry = self.archive.entry(cell).or_default();
        entry.visits += 1;
        if entry.snapshot.is_none() && self.pending.is_none() {
            self.pending = Some(cell);
        }
        let pressing = self.direction != (0.0, 0.0);
        let moved = self.last_pos.is_none_or(|last| {
            let (a, b) = (obs.pose.0, last.0);
            (a.x - b.x).hypot(a.y - b.y).hypot(a.z - b.z) > STILL_M
        });
        self.last_pos = Some(obs.pose);
        if moved || !pressing {
            self.still = 0;
            self.linger_left = (self.linger_s * f64::from(setup.tick_hz)).ceil() as u32;
        } else {
            self.still += 1;
        }
        if self.still >= STILL_TICKS && self.linger_left > 0 && !self.lingered.contains(&cell) {
            // Stuck, or against a wall: turn an eighth every few ticks and do not return yet.
            if self.linger_left <= 1 {
                self.lingered.insert(cell);
            }
            self.linger_left = self.linger_left.saturating_sub(1);
            if self.still.is_multiple_of(STILL_TICKS) {
                let angle = f64::from(self.still / STILL_TICKS) * std::f64::consts::FRAC_PI_4;
                self.direction = (angle.cos() as f32, angle.sin() as f32);
            }
            return move_frame(&setup, tick, self.direction.0, self.direction.1);
        }
        self.scan();
        if self.explore_left == 0 {
            self.explore_left = EXPLORE_TICKS;
            self.hold = 0;
            if let Some((cell, snapshot)) = self.frontier() {
                if let Some(entry) = self.archive.get_mut(&cell) {
                    entry.chosen += 1;
                }
                self.restore = Some(snapshot);
                self.last_pos = None;
                self.direction = (0.0, 0.0);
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

    fn restore_failed(&mut self, id: SnapshotId) {
        // The world dropped it: the cell takes a new one next time the bot stands there.
        if let Some(cell) = self.by_snapshot.remove(&id)
            && let Some(entry) = self.archive.get_mut(&cell)
            && entry.snapshot == Some(id)
        {
            entry.snapshot = None;
        }
    }

    fn restores(&self) -> bool {
        true
    }

    fn snapshot_taken(&mut self, id: SnapshotId) {
        if let Some(cell) = self.pending.take()
            && let Some(entry) = self.archive.get_mut(&cell)
        {
            if let Some(old) = entry.snapshot.replace(id) {
                self.by_snapshot.remove(&old);
            }
            self.by_snapshot.insert(id, cell);
        }
    }

    fn coverage(&self) -> Option<f64> {
        let cells = self.setup.as_ref()?.navigable_cells?;
        Some((self.archive.len() as f64 / cells.max(1) as f64).min(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{DVec3, Vec3};

    fn setup() -> BotSetup {
        BotSetup {
            axes: 2,
            move_axes: [0, 1],
            tick_hz: 60,
            navigable_cells: None,
            cell_m: 1.0,
        }
    }

    fn at(x: f64) -> BotObservation {
        BotObservation {
            player: 0,
            pose: WorldPos(DVec3::new(x, 0.0, 0.0)),
            velocity: Vec3::ZERO,
            on_ground: true,
            nav_cell: None,
            visible: Vec::new(),
            objectives: Vec::new(),
        }
    }

    /// Stands the bot still, pressing, for `ticks` ticks after one tick of walking.
    fn pinned(bot: &mut ExplorerBot, ticks: u64) {
        bot.reset(1, &setup());
        bot.act(&at(0.5), 0);
        for tick in 1..=ticks {
            if bot.direction == (0.0, 0.0) {
                bot.direction = (1.0, 0.0);
            }
            bot.act(&at(0.5), tick);
        }
    }

    /// VER-25: a linger of zero never lingers, not even one tick; a short one lingers and
    /// then gives the cell up.
    #[test]
    fn zero_linger_lingers_no_tick() {
        let mut bot = ExplorerBot::new().with_linger_s(0.0);
        pinned(&mut bot, u64::from(STILL_TICKS) * 4);
        assert!(bot.lingered.is_empty(), "{:?}", bot.lingered);
        assert_eq!(bot.linger_left, 0);

        let mut bot = ExplorerBot::new().with_linger_s(0.5);
        pinned(&mut bot, u64::from(STILL_TICKS) + 40);
        assert!(bot.lingered.contains(&(0, 0)), "{:?}", bot.lingered);
    }

    /// VER-25: the longest stuck window still gets a linger past it.
    #[test]
    fn the_longest_stuck_window_still_lingers_past_it() {
        let settings = BotSettings {
            stuck_s: STUCK_S_MAX,
            ..BotSettings::default()
        };
        let bot = ExplorerBot::for_settings(&settings);
        assert!(bot.linger_s > settings.stuck_s, "{}", bot.linger_s);
        assert_eq!(ExplorerBot::new().with_linger_s(1e9).linger_s, LINGER_MAX_S);
    }

    /// VER-25: a dropped snapshot clears only its own cell, found through the index, and a
    /// replaced one leaves no stale entry.
    #[test]
    fn a_dropped_snapshot_clears_only_its_cell() {
        let mut bot = ExplorerBot::new();
        bot.reset(1, &setup());
        for (i, x) in [0.5, 1.5, 2.5].into_iter().enumerate() {
            bot.act(&at(x), i as u64);
            assert!(bot.wants_snapshot());
            bot.snapshot_taken(SnapshotId(i as u64));
        }
        assert_eq!(bot.by_snapshot.len(), 3);
        bot.restore_failed(SnapshotId(1));
        assert_eq!(bot.archive[&(1, 0)].snapshot, None);
        assert_eq!(bot.archive[&(0, 0)].snapshot, Some(SnapshotId(0)));
        assert_eq!(bot.archive[&(2, 0)].snapshot, Some(SnapshotId(2)));
        assert_eq!(bot.by_snapshot.len(), 2);
        // The cell takes a new snapshot the next time the bot stands there.
        bot.act(&at(1.5), 3);
        assert!(bot.wants_snapshot());
        bot.snapshot_taken(SnapshotId(3));
        assert_eq!(bot.archive[&(1, 0)].snapshot, Some(SnapshotId(3)));
        bot.restore_failed(SnapshotId(1));
        assert_eq!(bot.archive[&(1, 0)].snapshot, Some(SnapshotId(3)));
    }
}
