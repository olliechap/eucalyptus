//! Streaming statistics, the transition timeline and budget monitors (WPART-14).
//!
//! [`StreamingStats`] is what the partition knows about itself each tick: how many cells are
//! in each state, how many bytes are in flight, and the counts the phase gates are written
//! against: **pop-ins** (content cells in range of a source and not active), **holes** (pop-ins
//! with no proxy on screen either) and **deadlines** (cells active by the tick a source was
//! predicted to bring them inside their load radius, and interiors staged by the tick a source was predicted
//! to reach their activate radius). [`StreamingStats::publish`] writes them to the engine's
//! metrics under `world.*`.

use euc_diagnostics::{BudgetMonitor, MetricDesc, Metrics};
use euc_memory::{MemTag, PressureLevel};

use crate::{CellState, PlannerConfig};

/// The partition's numbers at the end of a tick. The first group is the state now; the rest
/// count since the partition was made.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct StreamingStats {
    /// The tick these are for.
    pub tick: u64,
    /// Cells in each state, indexed as [`state_index`] gives. `Unloaded` counts only cells
    /// that are wanted and waiting.
    pub cells: [u32; 7],
    /// Cells the planner wants.
    pub wanted: u32,
    /// Cells that hold bytes or live content.
    pub resident: u32,
    /// Stored bytes of reads asked for and not yet back.
    pub in_flight_bytes: u64,
    /// Released cells kept active for their proxy this tick.
    pub held: u32,
    pub proxies_resident: u32,
    pub proxies_shown: u32,
    /// Bytes the resident proxies hold, meshes and atlases, and stored bytes of proxy reads asked
    /// for and not yet back. Neither is in `in_flight_bytes`, which is the cells' (WPART-50).
    pub proxy_resident_bytes: u64,
    pub proxy_in_flight_bytes: u64,
    /// Proxies in range of a source and not resident, this tick (WPART-49).
    pub late_proxies_now: u32,
    /// Entities cells have spawned and not despawned.
    pub live_entities: u32,
    /// Live cells with an arena, and what their arenas hold: bytes handed out and bytes
    /// committed and charged to `MemTag::World` (WPART-22).
    pub cell_arenas: u32,
    pub cell_arena_used_bytes: u64,
    pub cell_arena_committed_bytes: u64,
    /// Content cells in range of a source and not active, this tick.
    pub pop_ins_now: u32,
    /// Of those, the ones with no proxy on screen either, this tick.
    pub holes_now: u32,

    /// Cell-ticks of pop-in: `pop_ins_now` summed over every tick.
    pub pop_in_cell_ticks: u64,
    /// Times a content cell came into range of a source while not active.
    pub pop_in_events: u64,
    /// Cell-ticks of holes: `holes_now` summed over every tick.
    pub hole_cell_ticks: u64,
    /// Wants of content cells active by the tick a source was predicted to bring the cell
    /// inside its load radius (WPART-48), and interior wants staged by the tick a source was
    /// predicted to reach the activate radius (WPART-47). Each want is judged once.
    pub deadlines_met: u64,
    /// Wants of cells and of interiors that were later than that tick, or were let go after it
    /// without being met (WPART-49).
    pub deadlines_missed: u64,
    /// Proxy-ticks of late proxies: `late_proxies_now` summed over every tick.
    pub late_proxy_ticks: u64,
    /// Times a proxy came into range of a source while not resident.
    pub late_proxy_events: u64,
    pub requests: u64,
    pub read_failures: u64,
    pub timeouts: u64,
    pub cells_failed: u64,
    pub cells_activated: u64,
    pub cells_deactivated: u64,
    pub entities_spawned: u64,
    pub entities_despawned: u64,
    pub origin_shifts: u64,
    /// The memory pressure the last `update` answered (WPART-30).
    pub pressure: PressureLevel,
    /// Wanted cells released because pressure gave up the keep margin.
    pub cells_shed_on_pressure: u64,
    /// Look-ahead wants held back because pressure halted prefetch, summed over ticks.
    pub prefetch_held_on_pressure: u64,
    /// Released cells let go at Critical before their proxy was on screen.
    pub holds_dropped_on_pressure: u64,

    /// Interiors in each state, indexed as [`state_index`] gives (WPART-15). `Unloaded` counts
    /// only interiors that are wanted and waiting.
    pub interiors: [u32; 7],
    /// Interiors a source sees through open portals within the activate radius, or stands in,
    /// that are not active, this tick.
    pub interior_pop_ins_now: u32,
    /// Interior-ticks of pop-in: `interior_pop_ins_now` summed over every tick.
    pub interior_pop_in_ticks: u64,
    /// Times an interior became seen or occupied while not active.
    pub interior_pop_in_events: u64,
    /// Interior-ticks a source stood in an interior that was not active.
    pub interior_hole_ticks: u64,
    /// The interiors' share of `deadlines_met` and `deadlines_missed` (WPART-47).
    pub interior_deadlines_met: u64,
    pub interior_deadlines_missed: u64,
}

/// Where `state` is in [`StreamingStats::cells`].
pub fn state_index(state: CellState) -> usize {
    match state {
        CellState::Unloaded => 0,
        CellState::Requested => 1,
        CellState::Loaded => 2,
        CellState::Activating => 3,
        CellState::Active => 4,
        CellState::Deactivating => 5,
        CellState::Unloading => 6,
    }
}

/// Every [`CellState`], in [`state_index`] order.
pub const CELL_STATES: [CellState; 7] = [
    CellState::Unloaded,
    CellState::Requested,
    CellState::Loaded,
    CellState::Activating,
    CellState::Active,
    CellState::Deactivating,
    CellState::Unloading,
];

/// The metrics [`StreamingStats::publish`] writes. Register them once with the engine's
/// registry.
pub const WORLD_METRICS: [MetricDesc; 17] = [
    MetricDesc::gauge("euc.world.cells_active", "count", "Cells that are active."),
    MetricDesc::gauge(
        "euc.world.cells_resident",
        "count",
        "Cells that hold bytes or live content.",
    ),
    MetricDesc::gauge(
        "euc.world.inflight_bytes",
        "bytes",
        "Stored bytes of cell reads asked for and not yet back.",
    ),
    MetricDesc::gauge(
        "euc.world.cells_held",
        "count",
        "Released cells kept active until their proxy is on screen.",
    ),
    MetricDesc::gauge(
        "euc.world.proxies_shown",
        "count",
        "HLOD proxies being drawn.",
    ),
    MetricDesc::gauge(
        "euc.world.proxy_resident_bytes",
        "bytes",
        "Bytes the resident HLOD proxies hold: meshes and atlases.",
    ),
    MetricDesc::gauge(
        "euc.world.proxy_inflight_bytes",
        "bytes",
        "Stored bytes of HLOD proxy reads asked for and not yet back.",
    ),
    MetricDesc::gauge(
        "euc.world.deadline_hit_ratio",
        "permille",
        "Share of cells active, and interiors staged, by the tick they were needed.",
    ),
    MetricDesc::counter(
        "euc.world.pop_in",
        "count",
        "Times a content cell came into range of a source while not active.",
    ),
    MetricDesc::counter(
        "euc.world.pop_in_cell_ticks",
        "count",
        "Cell-ticks a content cell in range of a source was not active.",
    ),
    MetricDesc::counter(
        "euc.world.hole",
        "count",
        "Cell-ticks a content cell in range had neither content nor a proxy on screen.",
    ),
    MetricDesc::counter(
        "euc.world.deadline_miss",
        "count",
        "Cells active, interiors staged, or either let go, after the tick they were needed.",
    ),
    MetricDesc::counter(
        "euc.world.late_proxy",
        "count",
        "Proxy-ticks an HLOD proxy in range of a source was not resident.",
    ),
    MetricDesc::counter(
        "euc.world.cells_failed",
        "count",
        "Cells that failed to load.",
    ),
    MetricDesc::counter(
        "euc.world.origin_shifts",
        "count",
        "Times the local origin moved.",
    ),
    MetricDesc::counter(
        "euc.world.interior_pop_in",
        "count",
        "Times an interior a source sees or stands in was not active.",
    ),
    MetricDesc::counter(
        "euc.world.interior_hole",
        "count",
        "Interior-ticks a source stood in an interior that was not active.",
    ),
];

impl StreamingStats {
    /// Cells in `state`.
    pub fn cells_in(&self, state: CellState) -> u32 {
        self.cells[state_index(state)]
    }

    /// The share of deadlines met, of cells and of interiors; 1 when none has been judged yet.
    pub fn deadline_hit_ratio(&self) -> f64 {
        let total = self.deadlines_met + self.deadlines_missed;
        if total == 0 {
            1.0
        } else {
            self.deadlines_met as f64 / total as f64
        }
    }

    /// Writes the stats to `metrics` under the names in [`WORLD_METRICS`]. Counters advance by
    /// the difference from `previous`, the stats last published (the default the first time).
    pub fn publish(&self, previous: &StreamingStats, metrics: &Metrics) {
        let gauge =
            |name, value: u64| metrics.set_gauge(name, i64::try_from(value).unwrap_or(i64::MAX));
        gauge(
            "euc.world.cells_active",
            u64::from(self.cells_in(CellState::Active)),
        );
        gauge("euc.world.cells_resident", u64::from(self.resident));
        gauge("euc.world.inflight_bytes", self.in_flight_bytes);
        gauge("euc.world.cells_held", u64::from(self.held));
        gauge("euc.world.proxies_shown", u64::from(self.proxies_shown));
        gauge("euc.world.proxy_resident_bytes", self.proxy_resident_bytes);
        gauge("euc.world.proxy_inflight_bytes", self.proxy_in_flight_bytes);
        gauge(
            "euc.world.deadline_hit_ratio",
            (self.deadline_hit_ratio() * 1_000.0).round() as u64,
        );
        let count = |name, now: u64, before: u64| {
            let by = now.saturating_sub(before);
            if by > 0 {
                metrics.inc(name, by);
            }
        };
        count(
            "euc.world.pop_in",
            self.pop_in_events,
            previous.pop_in_events,
        );
        count(
            "euc.world.pop_in_cell_ticks",
            self.pop_in_cell_ticks,
            previous.pop_in_cell_ticks,
        );
        count(
            "euc.world.hole",
            self.hole_cell_ticks,
            previous.hole_cell_ticks,
        );
        count(
            "euc.world.deadline_miss",
            self.deadlines_missed,
            previous.deadlines_missed,
        );
        count(
            "euc.world.late_proxy",
            self.late_proxy_ticks,
            previous.late_proxy_ticks,
        );
        count(
            "euc.world.cells_failed",
            self.cells_failed,
            previous.cells_failed,
        );
        count(
            "euc.world.origin_shifts",
            self.origin_shifts,
            previous.origin_shifts,
        );
        count(
            "euc.world.interior_pop_in",
            self.interior_pop_in_events,
            previous.interior_pop_in_events,
        );
        count(
            "euc.world.interior_hole",
            self.interior_hole_ticks,
            previous.interior_hole_ticks,
        );
    }

    /// The partition's two budgets as monitors: resident cells against
    /// `world.max_resident_cells` and bytes in flight against `world.stream_inflight_mb`.
    /// In-flight bytes can pass their budget by what the cells under a source need; a
    /// monitor over it for more than a moment is the signal.
    pub fn budget_monitors(&self, planner: &PlannerConfig) -> [BudgetMonitor; 2] {
        [
            BudgetMonitor {
                name: "world.max_resident_cells",
                limit: f64::from(planner.max_resident_cells),
                value: f64::from(self.wanted),
                tag: MemTag::World,
            },
            BudgetMonitor {
                name: "world.stream_inflight_bytes",
                limit: planner.stream_inflight_bytes as f64,
                value: self.in_flight_bytes as f64,
                // Payload bytes belong to the IO layer's streaming budget, not to the world's.
                tag: MemTag::Streaming,
            },
        ]
    }
}
