//! The line-of-sight sampler (ACHT-05), on the plan ruled in `reviews/acht05-plan-review.md`.
//!
//! Each tick it reads netcode's [`HitResolved`] rows and re-traces a sample of the confirmed
//! hitscan hits along the server's own ray, in the rewound view the verdict used
//! ([`HitTrace::view`]): from the shot's origin to where it hit the target, with the weapon's
//! bullet layers, solids only, the shooter's and the target's colliders left out, with those of
//! their hit zones (colliders under them by `ChildOf`, walking up from the collider hit). Anything in the
//! way before the hit point is a `LineOfSight` violation at `Review`, never `Restrict`: damage was
//! already applied and stays applied.
//!
//! **What it catches.** NETC-07's cover rule already refuses hits through fixed geometry when the
//! server traces them, so an honest server path never confirms a blocked hit. The sampler is
//! defence in depth: it catches hits through rewound kinematic cover (doors, movers) and
//! removed cover, and server-path bugs that confirm a hit the trace should have stopped. It is
//! not an aimbot detector: a perfect aim along a clear line passes.
//!
//! **What it samples.** A hit whose claim the server adjusted (`Adjusted`) is always checked.
//! Otherwise every hit is checked while the server has judged at most [`EVERY_HIT_SHOTS`] shots
//! over the last second, and one in `anticheat.los_sample_n` per shooter above that, by a
//! counter, so the choice is deterministic. At most `anticheat.los_max_per_tick` checks run a
//! tick; the rest are shed and counted ([`LosStats::shed`]), so a busy tick sheds line-of-sight
//! checks before it sheds the simulation. Projectile hits are not checked: they send no
//! `HitResolved` (an arcing shot passes over cover legitimately, and NETC-07 judges it where it
//! lands). Swings make no claims yet.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use euc_ecs::{ChildOf, Entity, World};
use euc_netcode::{HitResolved, HitTrace, HitVerdict};
use euc_physics::{PhysicsWorld, QueryFilter, Ray, RayHit};
use euc_transport::ConnectionId;

use crate::validate::{InspectCtx, ServerValidator};
use crate::{Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};

/// Reason codes of `LineOfSight` events.
pub mod los_codes {
    /// Something solid lay between the shot's origin and its confirmed hit in the rewound view.
    /// Observed: the distance to the blocker, metres; limit: the distance to the hit.
    pub const BLOCKED: u16 = 1;
}

/// While the server has judged at most this many shots over the last second, every confirmed
/// hit is checked (the spec's "every confirmed hit in P3, ≤ 40 shots").
pub const EVERY_HIT_SHOTS: usize = 40;

/// How close to the hit point a blocker may lie without counting: the target's own surface.
const END_SLACK_M: f32 = 0.01;

/// What the sampler has done since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LosStats {
    /// Hits that carried a trace.
    pub traced: u64,
    /// Hits re-traced.
    pub checked: u64,
    /// Hits left out by the sample.
    pub sampled_out: u64,
    /// Hits sampled but over the tick's cap.
    pub shed: u64,
    /// Hits whose view had left the rewind window, or with no rewind history: not judged.
    pub unviewable: u64,
    /// Of `unviewable`, rows judged late (`HitResolved::late_by_ticks > 0`, NETC-25 PR 2): a late
    /// claim's view can leave the window before the sampler reads it. Per connection:
    /// [`LosSampler::late_unviewable`].
    pub late_unviewable: u64,
    /// Checks that found the line blocked.
    pub blocked: u64,
}

/// The line-of-sight sampler. Register it with [`crate::AntiCheatServer::register_validator`].
#[derive(Debug)]
pub struct LosSampler {
    sample_n: u64,
    max_per_tick: usize,
    /// Per shooter, its sampleable hits so far.
    counters: BTreeMap<ConnectionId, u64>,
    /// Per shooter, its late rows that were unviewable; dropped when it leaves.
    late_unviewable: BTreeMap<ConnectionId, u64>,
    /// Shots judged on each of the last second's ticks, oldest first, with its tick.
    window: VecDeque<(u64, usize)>,
    in_window: usize,
    stats: LosStats,
    /// A copy of `stats` after each tick, for whoever holds [`LosSampler::stats_handle`].
    shared: Arc<Mutex<LosStats>>,
    hits: Vec<RayHit>,
}

impl LosSampler {
    /// `sample_n` is `anticheat.los_sample_n` (1 to 16) and `max_per_tick`
    /// `anticheat.los_max_per_tick` (1 to 1024), both from [`crate::AntiCheatSettings`].
    pub fn new(sample_n: u32, max_per_tick: u32) -> Self {
        Self {
            sample_n: u64::from(sample_n.clamp(1, 16)),
            max_per_tick: max_per_tick.clamp(1, 1024) as usize,
            counters: BTreeMap::new(),
            late_unviewable: BTreeMap::new(),
            window: VecDeque::new(),
            in_window: 0,
            stats: LosStats::default(),
            shared: Arc::default(),
            hits: Vec::new(),
        }
    }

    /// `(sample_n, max_per_tick)` in use.
    pub fn sampling(&self) -> (u32, u32) {
        (self.sample_n as u32, self.max_per_tick as u32)
    }

    pub fn stats(&self) -> LosStats {
        self.stats
    }

    /// How many of `conn`'s late rows were unviewable while it has been connected.
    pub fn late_unviewable(&self, conn: ConnectionId) -> u64 {
        self.late_unviewable.get(&conn).copied().unwrap_or(0)
    }

    fn note_unviewable(&mut self, row: &HitResolved) {
        self.stats.unviewable += 1;
        if row.late_by_ticks > 0 {
            self.stats.late_unviewable += 1;
            *self.late_unviewable.entry(row.shooter).or_default() += 1;
        }
    }

    /// The stats as of the last tick, readable after the sampler is registered with a server.
    pub fn stats_handle(&self) -> Arc<Mutex<LosStats>> {
        Arc::clone(&self.shared)
    }

    /// Adds this tick's judged shots to the last second's count, and returns it.
    fn count_shots(&mut self, tick: u64, tick_rate: u32, shots: usize) -> usize {
        let since = tick.saturating_sub(u64::from(tick_rate.max(1)) - 1);
        while let Some(&(t, n)) = self.window.front() {
            if t >= since {
                break;
            }
            self.in_window -= n;
            self.window.pop_front();
        }
        if shots > 0 {
            self.window.push_back((tick, shots));
            self.in_window += shots;
        }
        self.in_window
    }

    /// Whether this hit is checked.
    fn sampled(&mut self, row: &HitResolved, busy: bool) -> bool {
        if matches!(row.verdict, HitVerdict::Adjusted { .. }) {
            return true;
        }
        let n = self.counters.entry(row.shooter).or_default();
        let pick = n.is_multiple_of(self.sample_n);
        *n += 1;
        !busy || pick
    }

    /// The distance along the trace to the first solid in the way, in `physics`'s view at the
    /// trace's time; `Err` when that view cannot be built.
    fn blocker(
        &mut self,
        world: &World,
        physics: &PhysicsWorld,
        t: &HitTrace,
    ) -> Result<Option<(f32, f32)>, ()> {
        let rewind = physics.rewind().ok_or(())?;
        let view = rewind.view_at(&physics.query(), t.view).map_err(|_| ())?;
        let d = t.end.relative_to(t.origin);
        let len = d.length();
        if !(len.is_finite() && len > END_SLACK_M) {
            return Ok(None);
        }
        let mut filter = QueryFilter::default().layers(t.layers);
        // A filter leaves out four bodies; the rest are passed over below.
        for e in [Some(t.shooter), Some(t.target), t.through[0]]
            .into_iter()
            .flatten()
        {
            if let Some(body) = physics.body_of(e) {
                filter = filter.exclude_body(body);
            }
        }
        let ray = Ray::new(t.origin, d / len, len - END_SLACK_M);
        view.raycast_all(&ray, &filter, &mut self.hits);
        // A collider of the shooter or the target, or of one of their hit zones under them (a
        // headshot past the target's own chest zone), never blocks. Nor does one of the vehicle that
        // the shooter sat in, or of who else did.
        let ends = |e: Entity| e == t.shooter || e == t.target || t.through.contains(&Some(e));
        let first = self
            .hits
            .iter()
            .filter(|h| !h.entity.is_some_and(|e| under(world, e, &ends)))
            .map(|h| h.distance)
            .fold(None, |a: Option<f32>, d| Some(a.map_or(d, |a| a.min(d))));
        Ok(first.map(|d| (d, len)))
    }
}

/// Whether `e` is an end of the line (`ends`) or lies under one by `ChildOf` (at most 8 up): a pawn's own
/// collider or one of its hit zones. Only the path upward from `e` counts, so a wall that shares
/// a group, a platform or a vehicle with the pawn is not skipped.
fn under(world: &World, mut e: Entity, ends: &impl Fn(Entity) -> bool) -> bool {
    for _ in 0..=8 {
        if ends(e) {
            return true;
        }
        match world.get::<ChildOf>(e) {
            Some(parent) => e = parent.0,
            None => return false,
        }
    }
    false
}

impl ServerValidator for LosSampler {
    fn name(&self) -> &'static str {
        "anticheat.line_of_sight"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        for c in ctx.left {
            self.counters.remove(c);
            self.late_unviewable.remove(c);
        }
        // The tick's verdicts are read in place, not copied (ECS-34).
        let shots = ctx.world.events::<HitResolved>().count();
        let busy = self.count_shots(ctx.tick, ctx.tick_rate, shots) > EVERY_HIT_SHOTS;
        let physics = ctx.world.resource::<PhysicsWorld>();
        let mut checked = 0;
        for row in ctx.world.events::<HitResolved>() {
            let Some(trace) = row.trace else {
                continue;
            };
            self.stats.traced += 1;
            if !self.sampled(row, busy) {
                self.stats.sampled_out += 1;
                continue;
            }
            if checked >= self.max_per_tick {
                self.stats.shed += 1;
                continue;
            }
            checked += 1;
            let Some(found) = physics.map(|p| self.blocker(ctx.world, p, &trace)) else {
                self.note_unviewable(row);
                continue;
            };
            match found {
                Err(()) => self.note_unviewable(row),
                Ok(blocked) => {
                    self.stats.checked += 1;
                    if let Some((at, len)) = blocked {
                        self.stats.blocked += 1;
                        out.push(ViolationEvent {
                            at_tick: ctx.tick,
                            subject: SubjectId::Connection(row.shooter.0),
                            kind: ViolationKind::LineOfSight,
                            severity: Severity::Review,
                            detail: ViolationDetail {
                                code: los_codes::BLOCKED,
                                observed: at,
                                limit: len,
                                suppressed: 0,
                            },
                        });
                    }
                }
            }
        }
        *self.shared.lock().unwrap_or_else(PoisonError::into_inner) = self.stats;
    }
}
