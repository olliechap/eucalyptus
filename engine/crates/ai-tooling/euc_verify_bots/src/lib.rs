//! Playtest bots and detectors (VER-03).
//!
//! A [`PlaytestBot`] plays like a person: each tick it reads a [`BotObservation`], a read-only
//! per-player view, and answers with an [`InputFrame`], the same frame a player's devices make
//! (VER-D4). A [`BotWorld`] is the headless game the bots play; its only way in is
//! [`BotWorld::step`] with those frames, so a bot can never write a component (invariant 4).
//! [`BotRun`] steps a world with its bots and runs [`Detector`]s over every player each tick;
//! what they see becomes [`FindingDraft`]s for `euc_verify` to file.
//!
//! Bots: [`ScriptedBot`] walks a waypoint script (`verify/bots/*.ron`, [`BotScript`]);
//! [`ExplorerBot`] is a small Go-Explore: an archive of visited cells, each with a snapshot,
//! restored to return to the least-visited frontier before wandering on, scored by coverage.
//! Detectors: [`StuckDetector`], [`FallThroughDetector`], [`OutOfBoundsDetector`],
//! [`ExplosionDetector`], [`SoftLockDetector`] and [`HitchDetector`], with thresholds from
//! `verify.detect.*` ([`BotSettings`]).
//!
//! Worlds: [`SessionWorld`] plays an engine-mcp headless session through `euc_verify`'s
//! [`euc_verify::scenario::HeadlessSession`]: frames go in with `input_inject`, views come from
//! `session_observe` (VER-11). [`fixture::FixtureMap`] is a small grid world for tests.
//!
//! [`hitreg`]: hit-registration scenarios, scripted shots and swings at moving targets played
//! through gameplay's weapons, with outcomes a test states by hand (VER-04).
//!
//! [`streaming`]: streaming gates, a source driven, flown and teleported through a generated
//! streamed world, with limits on pop-in, holes, activation spikes and growth (VER-06).

#![forbid(unsafe_code)]

pub mod crowd;
mod detect;
mod explorer;
pub mod fixture;
pub mod hitreg;
pub mod net_soak;
pub mod net_soak_udp;
pub mod netc42;
mod run;
mod scripted;
mod session;
mod settings;
pub mod shot_path;
pub mod streaming;

pub use detect::{
    DetectorObservation, ExplosionDetector, FallThroughDetector, HitchDetector,
    OutOfBoundsDetector, SoftLockDetector, StuckDetector,
};
pub use euc_input::InputFrame;
pub use euc_verify::{FindingDraft, FindingKind};
/// The verification scenes (MCP-23), for this crate's tests.
pub use euc_verify_scenes as scenes;
pub use explorer::{cell_of, ExplorerBot};
pub use run::{BotReport, BotRun};
pub use scripted::{BotScript, ScriptedBot, Waypoint};
pub use session::{SessionWorld, SANDBOX_MOVE, SESSION_TICK_HZ};
pub use settings::{BotSettings, BrowserBounds, HostRule};

use euc_math::{Vec3, WorldPos};

/// A world snapshot a [`BotWorld`] took, by its own numbering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SnapshotId(pub u64);

/// What a bot is told about the game when a run starts.
#[derive(Clone, Debug, PartialEq)]
pub struct BotSetup {
    /// Axes in each [`InputFrame`] (the game's input schema).
    pub axes: usize,
    /// The axes that move the pawn along world +X and world +Z, in `[-1, 1]`.
    pub move_axes: [usize; 2],
    /// Fixed ticks per second.
    pub tick_hz: u32,
    /// Navigable cells of [`Self::cell_m`] on a side, for coverage; `None` when unknown.
    pub navigable_cells: Option<usize>,
    /// The side of a coverage cell, in metres.
    pub cell_m: f64,
}

/// Something a player can see.
#[derive(Clone, Debug, PartialEq)]
pub struct VisibleEntity {
    pub id: u64,
    pub kind: String,
    pub pos: WorldPos,
}

/// An objective as the HUD shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectiveView {
    pub id: String,
    pub done: bool,
    /// Where the marker points, when it does.
    pub target: Option<WorldPos>,
    /// Whether the game can still reach it (its nav query); `None` when it cannot tell.
    pub reachable: Option<bool>,
}

/// A read-only, per-player view of the game: what a player could know. Bots that are not
/// oracles get nothing more.
#[derive(Clone, Debug, PartialEq)]
pub struct BotObservation {
    pub player: u8,
    pub pose: WorldPos,
    pub velocity: Vec3,
    pub on_ground: bool,
    /// The navigation cell, when the game has navigation.
    pub nav_cell: Option<u32>,
    /// Nearest first, capped by the world.
    pub visible: Vec<VisibleEntity>,
    pub objectives: Vec<ObjectiveView>,
}

/// A bot plays through the same input path as a human player.
pub trait PlaytestBot: Send {
    fn kind(&self) -> &'static str;
    fn reset(&mut self, seed: u64, setup: &BotSetup);
    /// Called once per tick before simulation. Must not block: `verify.bot_act_budget_us`.
    fn act(&mut self, obs: &BotObservation, tick: u64) -> InputFrame;
    /// A snapshot to restore before the next tick (Go-Explore's return to a state).
    fn wants_restore(&mut self) -> Option<SnapshotId> {
        None
    }
    /// Whether the bot wants the world it just observed kept, before this tick's step.
    fn wants_snapshot(&mut self) -> bool {
        false
    }
    /// The snapshot taken because [`Self::wants_snapshot`] asked.
    fn snapshot_taken(&mut self, _id: SnapshotId) {}
    /// The world no longer has `id` (a session keeps only its latest snapshots).
    fn restore_failed(&mut self, _id: SnapshotId) {}
    /// Whether the bot ever asks for a restore. A restore rewinds every player, so a run seats
    /// at most one such bot.
    fn restores(&self) -> bool {
        false
    }
    /// Share of the map's cells the bot has visited, for bots scored on coverage.
    fn coverage(&self) -> Option<f64> {
        None
    }
}

/// Watches one player's observations and reports what is wrong.
pub trait Detector: Send {
    fn name(&self) -> &'static str;
    fn observe(&mut self, obs: &DetectorObservation, tick: u64) -> Option<FindingDraft>;
    /// Forgets what it has seen, as after a snapshot restore.
    fn reset(&mut self) {}
    /// Whether it watches the world rather than a player (a hitch is the whole tick's), so a
    /// run checks it once, on the first player.
    fn per_world(&self) -> bool {
        false
    }
}

/// A headless game bots play. Its only input is [`Self::step`].
pub trait BotWorld {
    fn setup(&self) -> BotSetup;
    /// The players bots may drive.
    fn players(&self) -> Vec<u8>;
    /// The tick the next step simulates.
    fn tick(&self) -> u64;
    fn observe(&self, player: u8) -> BotObservation;
    /// The detectors' view: the bot's, and what the engine knows (fall state, bounds, bodies,
    /// tick time).
    fn detector_view(&self, player: u8) -> DetectorObservation;
    /// Simulates one tick with each player's input frame.
    fn step(&mut self, inputs: &[(u8, InputFrame)]) -> Result<(), String>;
    fn snapshot(&mut self) -> Option<SnapshotId>;
    /// Puts the world back to `id`. False when it is gone.
    fn restore(&mut self, id: SnapshotId) -> bool;
}

/// A frame for `tick` that moves along world X and Z by `x` and `z`, each in `[-1, 1]`.
pub fn move_frame(setup: &BotSetup, tick: u64, x: f32, z: f32) -> InputFrame {
    let mut frame = InputFrame::new(tick, setup.axes);
    for (axis, value) in setup.move_axes.into_iter().zip([x, z]) {
        if let Some(slot) = frame.axes.get_mut(axis) {
            *slot = value.clamp(-1.0, 1.0);
        }
    }
    frame
}
