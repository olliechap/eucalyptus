//! Sliced path requests: brains queue [`PathQuery`]s, and each tick [`PathRequests::update`]
//! runs A* slices in priority order until the tick's budget is spent. Unfinished searches
//! carry over to the next tick.

use std::collections::BTreeMap;
use std::time::Duration;
use web_time::Instant;

use euc_math::{Vec3, WorldPos};

use crate::path::Search;
use crate::{
    NavLayer, NavMesh, NavSettings, PathCorridor, PathFailure, QueryFilter, DEFAULT_EXTENTS,
};

/// Priority class of a query. Higher classes run first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PathPriority {
    Background,
    Ambient,
    PlayerVisible,
    Combat,
}

impl PathPriority {
    fn promoted(self) -> Self {
        match self {
            Self::Background => Self::Ambient,
            Self::Ambient => Self::PlayerVisible,
            _ => Self::Combat,
        }
    }
}

/// Where a path should end.
#[derive(Clone, Debug, PartialEq)]
pub enum PathGoal {
    Point(WorldPos),
    /// Anywhere within `radius_m` of `center`.
    WithinRadius {
        center: WorldPos,
        radius_m: f32,
    },
    /// The cheapest to reach of several points, such as cover spots or exits.
    AnyOf(Vec<WorldPos>),
}

/// A path request.
#[derive(Clone, Debug, PartialEq)]
pub struct PathQuery {
    /// Opaque id of whoever asked; ties in priority are broken by it, then by ticket.
    pub requester: u64,
    pub layer: NavLayer,
    pub start: WorldPos,
    pub goal: PathGoal,
    pub filter: QueryFilter,
    pub priority: PathPriority,
    /// Stop and accept the best partial path once the search cost passes this.
    pub max_partial_cost: Option<f32>,
    /// Half-extents for snapping the start and goal to the mesh.
    pub extents: Vec3,
}

impl PathQuery {
    /// A query from `start` to `goal` on `layer` with the default filter, `Ambient` priority.
    pub fn new(requester: u64, layer: NavLayer, start: WorldPos, goal: PathGoal) -> Self {
        Self {
            requester,
            layer,
            start,
            goal,
            filter: QueryFilter::default(),
            priority: PathPriority::Ambient,
            max_partial_cost: None,
            extents: DEFAULT_EXTENTS,
        }
    }
}

/// Handle of a queued query.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct PathTicket(pub u32);

/// How a finished query ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStatus {
    Complete,
    /// The goal was out of reach or past the cost limit; the corridor ends as near as it got.
    Partial,
    Failed(PathFailure),
}

/// A finished query.
#[derive(Clone, Debug, PartialEq)]
pub struct PathResult {
    pub ticket: PathTicket,
    pub requester: u64,
    pub status: PathStatus,
    /// Empty when the query failed.
    pub corridor: Option<PathCorridor>,
    pub cost: f32,
    pub computed_tick: u64,
    /// A* expansions the search used.
    pub expanded: usize,
}

/// What [`PathRequests::poll`] says about a ticket.
#[derive(Clone, Debug, PartialEq)]
pub enum PathPoll<'a> {
    Pending,
    Done(&'a PathResult),
    Unknown,
}

/// Per-tick work limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathBudget {
    /// A* expansions in one slice (`nav.slice_max_nodes`).
    pub slice_max_nodes: u32,
    /// Expansions per tick across all queries; deterministic runs use this alone.
    pub max_nodes_per_tick: u32,
    /// Wall time per tick (`nav.query_budget_ms`); `None` in deterministic mode, where time is
    /// never read.
    pub time_budget: Option<Duration>,
    /// Ticks a query may wait before it is promoted one class (0.5 s at 60 Hz).
    pub promote_after_ticks: u64,
}

impl Default for PathBudget {
    fn default() -> Self {
        Self {
            slice_max_nodes: 512,
            max_nodes_per_tick: 8192,
            time_budget: None,
            promote_after_ticks: 30,
        }
    }
}

impl PathBudget {
    /// The budget from navigation's settings. Deterministic runs drop the time budget and
    /// keep only node counts.
    pub fn from_settings(settings: &NavSettings, deterministic: bool) -> Self {
        let slice = settings.slice_max_nodes.max(1);
        Self {
            slice_max_nodes: slice,
            max_nodes_per_tick: slice.saturating_mul(16),
            time_budget: (!deterministic).then(|| {
                Duration::from_secs_f64(f64::from(settings.query_budget_ms.max(0.0)) / 1000.0)
            }),
            promote_after_ticks: 30,
        }
    }
}

/// What one [`PathRequests::update`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathTickStats {
    pub slices: u32,
    pub nodes: u32,
    pub finished: u32,
    /// Queries left for later ticks.
    pub rolled_over: u32,
    /// True when the time or node budget stopped the tick.
    pub budget_hit: bool,
    /// True when a deterministic queue was handed a time budget and ran on node counts alone.
    pub time_budget_refused: bool,
    /// Wall time the tick took; zero when no time budget was in force.
    pub elapsed: Duration,
}

#[derive(Clone, Debug)]
struct Pending {
    ticket: PathTicket,
    query: PathQuery,
    queued_tick: u64,
    search: Option<Search>,
}

/// The query queue. Brains enqueue; the dispatcher runs slices under a budget; results wait
/// until taken.
///
/// A [deterministic](PathRequests::deterministic) queue counts A* expansions only: it never
/// reads the clock, and it refuses a [`PathBudget::time_budget`], so the same requests finish on
/// the same ticks on every run and machine.
#[derive(Clone, Debug, Default)]
pub struct PathRequests {
    deterministic: bool,
    next: u32,
    tick: u64,
    pending: Vec<Pending>,
    done: BTreeMap<PathTicket, PathResult>,
    /// Total expansions since creation.
    pub total_nodes: u64,
}

impl PathRequests {
    pub fn new() -> Self {
        Self::default()
    }

    /// A queue for deterministic runs (replays, lockstep, tests): budgets are node counts only.
    pub fn deterministic() -> Self {
        Self {
            deterministic: true,
            ..Self::default()
        }
    }

    /// Whether the queue refuses time budgets.
    pub fn is_deterministic(&self) -> bool {
        self.deterministic
    }

    /// Queues a query.
    pub fn request(&mut self, query: PathQuery) -> PathTicket {
        self.next = self.next.wrapping_add(1);
        let ticket = PathTicket(self.next);
        self.pending.push(Pending {
            ticket,
            query,
            queued_tick: self.tick,
            search: None,
        });
        ticket
    }

    /// Gives a queued query a new start and goal and keeps its place and age in the queue, so an
    /// agent whose goal keeps moving is still served in turn. Returns false, and changes nothing,
    /// once the search has started or the ticket is not queued.
    pub fn retarget(&mut self, ticket: PathTicket, start: WorldPos, goal: PathGoal) -> bool {
        match self
            .pending
            .iter_mut()
            .find(|p| p.ticket == ticket && p.search.is_none())
        {
            Some(p) => {
                p.query.start = start;
                p.query.goal = goal;
                true
            }
            None => false,
        }
    }

    /// Drops a queued query or a finished result.
    pub fn cancel(&mut self, ticket: PathTicket) {
        self.pending.retain(|p| p.ticket != ticket);
        self.done.remove(&ticket);
    }

    /// Where a query is.
    pub fn poll(&self, ticket: PathTicket) -> PathPoll<'_> {
        if let Some(r) = self.done.get(&ticket) {
            PathPoll::Done(r)
        } else if self.pending.iter().any(|p| p.ticket == ticket) {
            PathPoll::Pending
        } else {
            PathPoll::Unknown
        }
    }

    /// Takes a finished result.
    pub fn take(&mut self, ticket: PathTicket) -> Option<PathResult> {
        self.done.remove(&ticket)
    }

    /// Queries still waiting or running.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// The tick the queue is on.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    fn effective(&self, p: &Pending, budget: &PathBudget) -> PathPriority {
        let waited = self.tick.saturating_sub(p.queued_tick);
        let mut prio = p.query.priority;
        if let Some(steps) = waited.checked_div(budget.promote_after_ticks) {
            for _ in 0..steps.min(3) {
                prio = prio.promoted();
            }
        }
        prio
    }

    /// Runs slices in (priority, requester, ticket) order until the budget is spent. A
    /// deterministic queue ignores `budget.time_budget` and says so in the stats.
    pub fn update(&mut self, mesh: &NavMesh, budget: &PathBudget) -> PathTickStats {
        let mut stats = PathTickStats::default();
        let time_budget = if self.deterministic {
            stats.time_budget_refused = budget.time_budget.is_some();
            None
        } else {
            budget.time_budget
        };
        // The clock is read only for a time budget, which a deterministic queue refuses above.
        #[allow(clippy::disallowed_methods)]
        let started = time_budget.map(|_| Instant::now());
        let mut order: Vec<(std::cmp::Reverse<PathPriority>, u64, PathTicket, usize)> = self
            .pending
            .iter()
            .enumerate()
            .map(|(i, p)| {
                (
                    std::cmp::Reverse(self.effective(p, budget)),
                    p.query.requester,
                    p.ticket,
                    i,
                )
            })
            .collect();
        order.sort();
        let mut finished: Vec<usize> = Vec::new();
        'queries: for &(_, _, _, i) in &order {
            loop {
                if stats.nodes >= budget.max_nodes_per_tick {
                    stats.budget_hit = true;
                    break 'queries;
                }
                if let (Some(t0), Some(limit)) = (started, time_budget)
                    && since(t0) >= limit
                {
                    stats.budget_hit = true;
                    break 'queries;
                }
                let p = &mut self.pending[i];
                if p.search.is_none() {
                    let q = &p.query;
                    match Search::new(
                        mesh,
                        q.layer,
                        q.start,
                        &q.goal,
                        q.extents,
                        &q.filter,
                        q.max_partial_cost,
                    ) {
                        Ok(s) => p.search = Some(s),
                        Err(f) => {
                            self.done.insert(
                                p.ticket,
                                PathResult {
                                    ticket: p.ticket,
                                    requester: p.query.requester,
                                    status: PathStatus::Failed(f),
                                    corridor: None,
                                    cost: 0.0,
                                    computed_tick: self.tick,
                                    expanded: 0,
                                },
                            );
                            finished.push(i);
                            stats.finished += 1;
                            continue 'queries;
                        }
                    }
                }
                let Some(search) = p.search.as_mut() else {
                    continue 'queries;
                };
                let room = budget
                    .slice_max_nodes
                    .min(budget.max_nodes_per_tick - stats.nodes)
                    .max(1);
                let ran = search.step(mesh, room as usize);
                stats.slices += 1;
                stats.nodes += ran as u32;
                self.total_nodes += ran as u64;
                if search.is_done() {
                    let result = match search.finish(mesh) {
                        Ok((corridor, cost, partial)) => PathResult {
                            ticket: p.ticket,
                            requester: p.query.requester,
                            status: if partial {
                                PathStatus::Partial
                            } else {
                                PathStatus::Complete
                            },
                            corridor: Some(corridor),
                            cost,
                            computed_tick: self.tick,
                            expanded: search.expanded,
                        },
                        Err(f) => PathResult {
                            ticket: p.ticket,
                            requester: p.query.requester,
                            status: PathStatus::Failed(f),
                            corridor: None,
                            cost: 0.0,
                            computed_tick: self.tick,
                            expanded: search.expanded,
                        },
                    };
                    self.done.insert(p.ticket, result);
                    finished.push(i);
                    stats.finished += 1;
                    continue 'queries;
                }
            }
        }
        finished.sort_unstable();
        for i in finished.into_iter().rev() {
            self.pending.remove(i);
        }
        stats.rolled_over = self.pending.len() as u32;
        stats.elapsed = started.map_or(Duration::ZERO, since);
        self.tick += 1;
        stats
    }
}

/// Wall time since `t0`: read only for a time budget, which a deterministic queue refuses.
#[allow(clippy::disallowed_methods)]
fn since(t0: Instant) -> Duration {
    t0.elapsed()
}
