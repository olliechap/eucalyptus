//! The movement validator (ACHT-02): each pawn's speed gained between two of the server's own
//! motion samples, against its envelope, on the plan ruled in `reviews/acht02-plan-review.md`.
//!
//! The server steps every pawn from its owner's inputs, one frame a tick, so an excess here is
//! almost never the client's doing: it is a gameplay or mod bug, server code that moved a pawn
//! outside gameplay's API, or (later) a client-authoritative mode. So the check never flags an
//! honest pawn, reports `Review`, never `Restrict`, and counts every excess in
//! [`CheckCounters::movement_excess`] for the game team, pawns with no owner (bots) included.
//!
//! **The rule.** For a pawn's sample at server tick `t`, with the previous at `t′`:
//! - `Δ = (t − t′) / hz`; the speeds are horizontal `h = |Δxz| / Δ`, up `u = max(0, Δy) / Δ` and
//!   down `d = max(0, −Δy) / Δ`.
//! - `E` is the field-wise maximum of the effective envelopes of both samples' modes (the pawn's
//!   [`NetValidation`], else [`ValidationLimits`]), so a mode change inside the tick is never
//!   flagged. No envelope gives an `Info` "no data" finding and nothing else.
//! - On the ground, the up allowance gains `step_up_m / Δ` and the down allowance
//!   `snap_down_m / Δ`, so a stair is not 20 m/s upward.
//! - Per axis, with `s` = `anticheat.movement_slack`, the ceiling is
//!   `K_t = max(s·E + allowance, min(K_t′, x_t′ + (s − 1)·E))`, and `x_t > K_t` is a violation.
//!   Below the envelope any gain is allowed; above it the ceiling only falls, following the speed
//!   down, so carried momentum (in the air, in a slide, on landing, after a buff ends) is clean
//!   while it does not grow. Speed gained above the envelope is caught.
//! - **Resets.** A pawn's first sample, a new owner and a view reset
//!   ([`crate::AntiCheatServer::view_reset`]) set `K = s·E + allowance` and check nothing. A
//!   sample whose `discontinuity_tick` lies in `(t′, t]` and the sample after it are skipped; the
//!   next sets `K = max(s·E + allowance, x)`, so a launch's speed is carried and may only fall.
//! - **Pushes.** The feet's motion between two samples has the difference of their
//!   [`ServerMotion::pushed`] taken off first: a pawn pushed out of another pawn that walked into
//!   it (the character controller's depenetration) is judged on its own motion only (ACHT-11).
//!   The push explained is capped per axis at what any pawn could move into it, `c·Δ + 2·skin`,
//!   with `c` the largest `s·E` of any recorded pawn in any mode with limits and the skin
//!   [`PUSH_SKIN_M`]; a push above the cap stays in the pawn's own motion. A push out of level
//!   geometry is never in `pushed`: it is the pawn's own motion. A pawn pressed into a wall by
//!   another has in `pushed` only what it kept of that pawn's push (ACHT-12), wall by wall:
//!   across, the push's slide along each wall and, into a wall, only what that wall did not
//!   cancel, and nothing out of a steep wall it was pressed into beyond a steep corner's final
//!   check (its tolerance: the walkable contacts' pushes across plus 1e-3 of the credit);
//!   upright, the net along the push clamped between nothing and the push. A wall's push back
//!   past the pawn's push, its pop out of its skin, and any climb, stay its own motion.
//! - Acceleration is not checked: collisions make it noisy, and the speed rule bounds the gain.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use euc_diagnostics::Metrics;
use euc_ecs::Entity;
use euc_netcode::{MovementEnvelope, NetValidation, ServerMotion, ServerRecord, ValidationLimits};
use euc_replication::Owner;
use euc_transport::ConnectionId;

use crate::validate::{InspectCtx, ServerValidator};
use crate::{Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};

/// Reason codes of `Movement` events.
pub mod movement_codes {
    /// Horizontal speed over its ceiling.
    pub const HORIZONTAL: u16 = 1;
    /// Upward speed over its ceiling.
    pub const UP: u16 = 2;
    /// Downward speed over its ceiling.
    pub const DOWN: u16 = 3;
    /// No envelope for the pawn's mode: never a violation.
    pub const NO_DATA: u16 = 4;
}
use movement_codes::*;

/// The counts the ACHT-02 checks keep for the game team, shared with the validators: an excess
/// on a pawn or a weapon the server stepped is a game or mod bug before it is a cheat.
#[derive(Debug, Default)]
pub struct CheckCounters {
    movement_excess: AtomicU64,
    movement_excess_unowned: AtomicU64,
    fire_overdraw: AtomicU64,
    unmatched_reviews: AtomicU64,
}

impl CheckCounters {
    /// Samples over their ceiling, owned pawns and bots alike.
    pub fn movement_excess(&self) -> u64 {
        self.movement_excess.load(Ordering::Relaxed)
    }

    /// Of those, the ones on pawns with no owner (bots, AI): no event, only this count.
    pub fn movement_excess_unowned(&self) -> u64 {
        self.movement_excess_unowned.load(Ordering::Relaxed)
    }

    /// Server shots that overdrew their weapon's fire bucket.
    pub fn fire_overdraw(&self) -> u64 {
        self.fire_overdraw.load(Ordering::Relaxed)
    }

    /// Windows in which a connection's unmatched hit claims reached `Review`.
    pub fn unmatched_reviews(&self) -> u64 {
        self.unmatched_reviews.load(Ordering::Relaxed)
    }

    pub(crate) fn add_fire_overdraw(&self, n: u64) {
        self.fire_overdraw.fetch_add(n, Ordering::Relaxed);
    }

    pub(crate) fn add_unmatched_review(&self) {
        self.unmatched_reviews.fetch_add(1, Ordering::Relaxed);
    }

    /// Writes the counts to diagnostics as `anticheat.*` gauges.
    pub fn publish(&self, metrics: &Metrics) {
        let gauge =
            |name, value: u64| metrics.set_gauge(name, i64::try_from(value).unwrap_or(i64::MAX));
        gauge("anticheat.movement_excess", self.movement_excess());
        gauge(
            "anticheat.movement_excess_unowned",
            self.movement_excess_unowned(),
        );
        gauge("anticheat.fire_overdraw", self.fire_overdraw());
        gauge("anticheat.unmatched_reviews", self.unmatched_reviews());
    }
}

/// One pawn's state between its samples.
#[derive(Clone, Copy, Debug)]
struct Track {
    tick: u64,
    feet: [f64; 3],
    /// The sample's `pushed`, as `feet`.
    pushed: [f64; 3],
    mode: u8,
    owner: Option<ConnectionId>,
    /// Per axis (horizontal, up, down): the last speed and ceiling.
    speed: [f64; 3],
    ceiling: [f64; 3],
    /// Samples still to skip after a discontinuity, and whether the next one rebases.
    skip: u8,
    rebase: bool,
    /// The run that last saw it, so pawns gone from the record are dropped.
    seen: u64,
}

/// The movement validator. Register it with [`crate::AntiCheatServer::register_validator`];
/// keep [`Self::counters`] to publish.
#[derive(Debug)]
pub struct MovementValidator {
    slack: f64,
    tracks: BTreeMap<u64, Track>,
    run: u64,
    counters: Arc<CheckCounters>,
}

impl MovementValidator {
    /// `slack` is `anticheat.movement_slack` ([`crate::AntiCheatSettings::movement_slack`]);
    /// `counters` is shared with the other ACHT-02 checks.
    pub fn new(slack: f32, counters: Arc<CheckCounters>) -> Self {
        Self {
            slack: f64::from(slack.clamp(1.0, 1.5)),
            tracks: BTreeMap::new(),
            run: 0,
            counters,
        }
    }

    pub fn counters(&self) -> &Arc<CheckCounters> {
        &self.counters
    }

    /// The slack in use: `anticheat.movement_slack`, clamped to 1 to 1.5.
    pub fn slack(&self) -> f64 {
        self.slack
    }
}

/// The envelope in force for `mode` on `pawn`: its own, else the server's default.
fn envelope_of(ctx: &InspectCtx<'_>, pawn: Entity, mode: u8) -> Option<MovementEnvelope> {
    ctx.world
        .get::<NetValidation>(pawn)
        .and_then(|v| v.envelope(mode).copied())
        .or_else(|| {
            ctx.world
                .resource::<ValidationLimits>()
                .and_then(|l| l.movement(mode).copied())
        })
}

/// The character controller's skin (`MovementParams::skin`'s default, 0.02 m): two of them are
/// the overlap allowance in the push cap, the gap both capsules keep.
const PUSH_SKIN_M: f64 = 0.02;

/// The largest speed per axis (horizontal, up, down) any recorded pawn may have in any mode
/// with limits, `s·E`: the fastest another pawn can move into one, so the most a push out of it
/// can explain. Zero without limits.
fn push_cap(ctx: &InspectCtx<'_>, record: &ServerRecord, s: f64) -> [f64; 3] {
    let mut cap = [0.0f64; 3];
    let Some(limits) = ctx.world.resource::<ValidationLimits>() else {
        return cap;
    };
    for &pawn in record.pawns() {
        for mode in limits.modes() {
            if let Some(e) = envelope_of(ctx, pawn, mode) {
                for (c, l) in cap.iter_mut().zip(axis_limits(&e)) {
                    *c = c.max(s * l);
                }
            }
        }
    }
    cap
}

/// `d`, the change in a pawn's pushes over `dt` seconds, capped by `cap` (see [`push_cap`]):
/// the horizontal part to `cap[0]·dt + 2·skin` in length, the vertical to `cap[1]·dt + 2·skin`
/// up and `cap[2]·dt + 2·skin` down.
fn capped_push(d: [f64; 3], cap: [f64; 3], dt: f64) -> [f64; 3] {
    let allow = |c: f64| c * dt + 2.0 * PUSH_SKIN_M;
    let h = (d[0] * d[0] + d[2] * d[2]).sqrt();
    let k = if h > allow(cap[0]) {
        allow(cap[0]) / h
    } else {
        1.0
    };
    let y = d[1].clamp(-allow(cap[2]), allow(cap[1]));
    [d[0] * k, y, d[2] * k]
}

/// The base ceiling per axis, `s·E + allowance`, over `dt` seconds.
fn base(e: &MovementEnvelope, s: f64, dt: f64) -> [f64; 3] {
    let per = |m: f32| if dt > 0.0 { f64::from(m) / dt } else { 0.0 };
    [
        s * f64::from(e.max_horizontal_mps),
        s * f64::from(e.max_up_mps) + per(e.step_up_m),
        s * f64::from(e.max_down_mps) + per(e.snap_down_m),
    ]
}

fn axis_limits(e: &MovementEnvelope) -> [f64; 3] {
    [
        f64::from(e.max_horizontal_mps),
        f64::from(e.max_up_mps),
        f64::from(e.max_down_mps),
    ]
}

impl ServerValidator for MovementValidator {
    fn name(&self) -> &'static str {
        "anticheat.movement"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        let Some(record) = ctx.world.resource::<ServerRecord>() else {
            return;
        };
        self.run += 1;
        let run = self.run;
        let hz = f64::from(ctx.tick_rate);
        let s = self.slack;
        // Worked out on the first push this run.
        let mut cap: Option<[f64; 3]> = None;
        for &pawn in record.pawns() {
            let Some(sample) = ctx.world.get::<ServerMotion>(pawn).copied() else {
                continue;
            };
            let owner = ctx.world.get::<Owner>(pawn).map(|o| o.0);
            let feet = [sample.feet.0.x, sample.feet.0.y, sample.feet.0.z];
            let pushed = [sample.pushed.x, sample.pushed.y, sample.pushed.z];
            let key = pawn.to_bits();
            let reset = owner.is_some_and(|c| ctx.view_resets.binary_search(&c).is_ok());
            let Some(track) = self.tracks.get_mut(&key) else {
                let ceiling = envelope_of(ctx, pawn, sample.mode)
                    .map_or([f64::MAX; 3], |e| base(&e, s, 1.0 / hz));
                self.tracks.insert(
                    key,
                    Track {
                        tick: sample.tick,
                        feet,
                        pushed,
                        mode: sample.mode,
                        owner,
                        speed: [0.0; 3],
                        ceiling,
                        skip: 0,
                        rebase: false,
                        seen: run,
                    },
                );
                continue;
            };
            track.seen = run;
            if sample.tick <= track.tick {
                continue;
            }
            let dt = (sample.tick - track.tick) as f64 / hz;
            let (prev_feet, prev_pushed, prev_mode, prev_tick) =
                (track.feet, track.pushed, track.mode, track.tick);
            track.tick = sample.tick;
            track.feet = feet;
            track.pushed = pushed;
            track.mode = sample.mode;
            let new_owner = track.owner != owner;
            track.owner = owner;
            let env = match (
                envelope_of(ctx, pawn, prev_mode),
                envelope_of(ctx, pawn, sample.mode),
            ) {
                (Some(a), Some(b)) => a.max(b),
                _ => {
                    if let Some(c) = owner {
                        out.push(event(ctx.tick, c, Severity::Info, NO_DATA, 0.0, 0.0));
                    }
                    // Judge nothing on the state from before the gap: the first sample with an
                    // envelope re-bases like one after a discontinuity.
                    track.skip = 0;
                    track.rebase = true;
                    continue;
                }
            };
            let floor = base(&env, s, dt);
            if new_owner || reset {
                track.ceiling = floor;
                track.speed = [0.0; 3];
                track.skip = 0;
                track.rebase = false;
                continue;
            }
            // The pawn's own motion: its feet's, less the pushes out of other pawns between,
            // up to the cap.
            let d = [
                pushed[0] - prev_pushed[0],
                pushed[1] - prev_pushed[1],
                pushed[2] - prev_pushed[2],
            ];
            let push = if d == [0.0; 3] {
                d
            } else {
                let c = *cap.get_or_insert_with(|| push_cap(ctx, record, s));
                capped_push(d, c, dt)
            };
            let (dx, dy, dz) = (
                feet[0] - prev_feet[0] - push[0],
                feet[1] - prev_feet[1] - push[1],
                feet[2] - prev_feet[2] - push[2],
            );
            let x = [
                (dx * dx + dz * dz).sqrt() / dt,
                dy.max(0.0) / dt,
                (-dy).max(0.0) / dt,
            ];
            let prev_x = track.speed;
            track.speed = x;
            if sample.discontinuity_since(prev_tick) {
                track.skip = 1;
                track.rebase = true;
                continue;
            }
            if track.skip > 0 {
                track.skip -= 1;
                continue;
            }
            if track.rebase {
                track.rebase = false;
                for a in 0..3 {
                    track.ceiling[a] = floor[a].max(x[a]);
                }
                continue;
            }
            let limits = axis_limits(&env);
            let mut over = false;
            for (a, code) in [HORIZONTAL, UP, DOWN].into_iter().enumerate() {
                let carried = track.ceiling[a].min(prev_x[a] + (s - 1.0) * limits[a]);
                let k = floor[a].max(carried);
                track.ceiling[a] = k;
                if x[a] > k {
                    over = true;
                    if let Some(c) = owner {
                        out.push(event(
                            ctx.tick,
                            c,
                            Severity::Review,
                            code,
                            x[a] as f32,
                            k as f32,
                        ));
                    }
                }
            }
            if over {
                self.counters
                    .movement_excess
                    .fetch_add(1, Ordering::Relaxed);
                if owner.is_none() {
                    self.counters
                        .movement_excess_unowned
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        if self.tracks.len() > record.pawns().len() {
            self.tracks.retain(|_, t| t.seen == run);
        }
    }
}

fn event(
    tick: u64,
    c: ConnectionId,
    severity: Severity,
    code: u16,
    observed: f32,
    limit: f32,
) -> ViolationEvent {
    ViolationEvent {
        at_tick: tick,
        subject: SubjectId::Connection(c.0),
        kind: ViolationKind::Movement,
        severity,
        detail: ViolationDetail {
            code,
            observed,
            limit,
            suppressed: 0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_ecs::{World, WorldDesc};
    use euc_math::{DVec3, WorldPos};

    const HZ: u32 = 60;
    const WALK: u8 = 0;
    const FALL: u8 = 4;
    const C: ConnectionId = ConnectionId(7);

    fn env(h: f32) -> MovementEnvelope {
        MovementEnvelope {
            max_horizontal_mps: h,
            max_up_mps: 5.0,
            max_down_mps: 50.0,
            max_accel_mps2: 100.0,
            step_up_m: 0.45,
            snap_down_m: 0.3,
            jump_apex_m: 1.2,
        }
    }

    fn air(h: f32) -> MovementEnvelope {
        MovementEnvelope {
            step_up_m: 0.0,
            snap_down_m: 0.0,
            ..env(h)
        }
    }

    /// A world with one pawn owned by `owner`, walking at 6.5 m/s and falling at 9.
    struct Rig {
        world: World,
        pawn: Entity,
        v: MovementValidator,
        tick: u64,
        x: f64,
        y: f64,
        mode: u8,
        disc: Option<u64>,
        /// The sample's `pushed` along X and Y.
        pushed: f64,
        pushed_y: f64,
        events: Vec<ViolationEvent>,
        hz: u32,
        reset: bool,
        owner: Option<ConnectionId>,
    }

    impl Rig {
        fn new(owner: Option<ConnectionId>) -> Self {
            Self::at(owner, HZ)
        }

        fn at(owner: Option<ConnectionId>, hz: u32) -> Self {
            let mut world = World::new(WorldDesc::default());
            let pawn = world.spawn();
            if let Some(c) = owner {
                world.insert(pawn, Owner(c)).unwrap();
            }
            let mut limits = ValidationLimits::new(hz);
            limits.set_movement(&[(WALK, env(6.5)), (FALL, air(9.0))]);
            world.insert_resource(limits);
            let mut record = ServerRecord::default();
            record.add_pawn(pawn);
            world.insert_resource(record);
            let mut rig = Self {
                world,
                pawn,
                v: MovementValidator::new(1.05, Arc::default()),
                tick: 0,
                x: 0.0,
                y: 0.0,
                mode: WALK,
                disc: None,
                pushed: 0.0,
                pushed_y: 0.0,
                events: Vec::new(),
                hz,
                reset: false,
                owner,
            };
            rig.sample();
            rig
        }

        fn set_envelope(&mut self, h: f32) {
            self.world
                .resource_mut::<ValidationLimits>()
                .unwrap()
                .set_movement(&[(WALK, env(h)), (FALL, air(9.0))]);
        }

        fn sample(&mut self) {
            self.write();
            let conns = [self.owner.unwrap_or(C)];
            let resets: &[ConnectionId] = if self.reset { &conns } else { &[] };
            let ctx = InspectCtx::new(&self.world, self.tick, self.hz, &conns, &[], resets);
            self.v.inspect(&ctx, &mut self.events);
        }

        /// The pawn's motion sample at the current tick, into the record.
        fn write(&mut self) {
            let m = ServerMotion {
                tick: self.tick,
                feet: WorldPos(DVec3::new(self.x, self.y, 0.0)),
                mode: self.mode,
                eye_height_m: 1.6,
                view_side_m: 0.0,
                noise_radius_m: 0.0,
                discontinuity_tick: self.disc,
                pushed: DVec3::new(self.pushed, self.pushed_y, 0.0),
            };
            self.world.insert(self.pawn, m).unwrap();
        }

        /// One tick at `speed` m/s along +X, rising `dy` metres.
        fn step(&mut self, speed: f64, dy: f64) {
            self.tick += 1;
            self.x += speed / f64::from(self.hz);
            self.y += dy;
            self.sample();
        }

        fn run(&mut self, n: u64, speed: impl Fn(u64) -> f64) {
            for i in 0..n {
                self.step(speed(i), 0.0);
            }
        }

        fn reviews(&self) -> usize {
            self.events
                .iter()
                .filter(|e| e.severity == Severity::Review)
                .count()
        }
    }

    #[test]
    fn running_at_the_envelope_is_clean_and_half_again_is_caught() {
        let mut r = Rig::new(Some(C));
        r.run(120, |_| 6.5);
        assert_eq!(r.reviews(), 0);
        r.step(6.5 * 1.5, 0.0);
        assert_eq!(r.reviews(), 1);
        let e = &r.events[0];
        assert_eq!(
            (e.kind, e.detail.code),
            (ViolationKind::Movement, HORIZONTAL)
        );
        assert!((e.detail.limit - 6.5 * 1.05).abs() < 1e-3, "{e:?}");
        assert_eq!(r.v.counters().movement_excess(), 1);
    }

    #[test]
    fn a_push_out_of_another_pawn_is_not_the_pawns_speed() {
        let mut r = Rig::new(Some(C));
        r.run(60, |_| 6.5);
        // Pushed 0.1 m a tick (6 m/s at 60 Hz) on top of its own run, and marked as pushed: clean.
        for _ in 0..30 {
            r.pushed += 0.1;
            r.x += 0.1;
            r.step(6.5, 0.0);
        }
        assert_eq!(r.reviews(), 0);
        // The same move unmarked is speed over the ceiling.
        r.x += 0.1;
        r.step(6.5, 0.0);
        assert_eq!(r.reviews(), 1);
        // A push only explains itself: running half again while pushed is still caught.
        let mut r = Rig::new(Some(C));
        r.run(60, |_| 6.5);
        r.pushed += 0.1;
        r.x += 0.1;
        r.step(6.5 * 1.5, 0.0);
        assert_eq!(r.reviews(), 1);
    }

    #[test]
    fn a_push_above_the_cap_leaves_the_excess_judged() {
        // The cap at 60 Hz: the fastest envelope in the limits, the fall's 9 m/s, with the
        // slack, over a tick, and two skins: about 0.2 m.
        let mut r = Rig::new(Some(C));
        r.run(60, |_| 6.5);
        // A 0.15 m push on top of the run is explained.
        r.pushed += 0.15;
        r.x += 0.15;
        r.step(6.5, 0.0);
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
        r.run(5, |_| 6.5);
        // A 1 m "push" in one tick is not: what is over the cap is the pawn's own motion.
        r.pushed += 1.0;
        r.x += 1.0;
        r.step(6.5, 0.0);
        assert_eq!(r.reviews(), 1, "{:?}", r.events);
        let e = &r.events[0];
        assert!(e.detail.observed > 6.5 * 1.5, "{e:?}");
        // A push straight down past the cap is caught on the down axis.
        let mut r = Rig::new(Some(C));
        r.run(60, |_| 6.5);
        r.pushed_y = -3.0;
        r.y -= 3.0;
        r.step(6.5, 0.0);
        assert_eq!(r.reviews(), 1, "{:?}", r.events);
        assert_eq!(r.events[0].detail.code, DOWN);
    }

    #[test]
    fn at_128_hz_a_push_out_of_another_pawn_is_clean() {
        let mut r = Rig::at(Some(C), 128);
        r.run(256, |_| 6.5);
        // Pushed 0.05 m a tick (6.4 m/s at 128 Hz) on top of its run: inside the cap there.
        for _ in 0..64 {
            r.pushed += 0.05;
            r.x += 0.05;
            r.step(6.5, 0.0);
        }
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
        // The same move unmarked is caught.
        r.x += 0.05;
        r.step(6.5, 0.0);
        assert_eq!(r.reviews(), 1);
    }

    #[test]
    fn at_128_hz_the_envelope_is_clean_and_half_again_is_caught() {
        let mut r = Rig::at(Some(C), 128);
        r.run(256, |_| 6.5);
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
        r.run(128, |_| 6.5 * 1.5);
        assert!(r.reviews() > 0);
    }

    #[test]
    fn a_slow_climb_above_the_envelope_is_caught() {
        let mut r = Rig::new(Some(C));
        r.run(30, |_| 6.5);
        // 0.2 m/s more each tick: under the slack at first, then over.
        r.run(10, |i| 6.5 + 0.2 * (i + 1) as f64);
        assert!(r.reviews() > 0);
    }

    #[test]
    fn carried_momentum_is_clean_while_it_does_not_grow() {
        // A buff ends: the envelope drops from 9 to 6.5 and the pawn slows over 10 ticks.
        let mut r = Rig::new(Some(C));
        r.set_envelope(9.0);
        r.run(30, |_| 9.0);
        r.set_envelope(6.5);
        r.run(10, |i| 9.0 - 0.25 * (i + 1) as f64);
        r.run(30, |_| 6.5);
        // Into the air at 9 m/s and landing on the ground still at 9, slowing.
        r.mode = FALL;
        r.run(20, |_| 9.0);
        r.mode = WALK;
        r.run(10, |i| 9.0 - 0.25 * i as f64);
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
        // Above the envelope, the carried speed may not grow again.
        r.mode = FALL;
        r.run(5, |_| 9.0);
        r.mode = WALK;
        r.step(8.0, 0.0);
        r.step(8.6, 0.0);
        assert_eq!(r.reviews(), 1, "{:?}", r.events);
    }

    #[test]
    fn a_launch_is_carried_and_a_further_gain_is_caught() {
        let mut r = Rig::new(Some(C));
        r.run(10, |_| 6.5);
        // A launch pad: the stamp on the tick of the launch.
        r.mode = FALL;
        r.disc = Some(r.tick + 1);
        r.step(20.0, 0.3);
        r.run(20, |i| 19.0 - 0.1 * i as f64);
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
        r.step(20.0, 0.0);
        assert_eq!(r.reviews(), 1);
    }

    #[test]
    fn stairs_up_and_down_are_clean() {
        let mut r = Rig::new(Some(C));
        for i in 0..40 {
            // A 0.4 m step every 8 ticks while walking, then down again.
            let dy = match i % 8 {
                0 if i < 20 => 0.4,
                0 => -0.25,
                _ => 0.0,
            };
            r.step(6.5, dy);
        }
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
    }

    #[test]
    fn a_bot_is_counted_with_no_event_and_no_envelope_is_info() {
        let mut bot = Rig::new(None);
        bot.run(5, |_| 6.5);
        bot.step(20.0, 0.0);
        assert!(bot.events.is_empty());
        assert_eq!(bot.v.counters().movement_excess_unowned(), 1);

        let mut r = Rig::new(Some(C));
        r.mode = 9;
        r.step(6.5, 0.0);
        assert_eq!(r.events.len(), 1);
        assert_eq!(
            (r.events[0].severity, r.events[0].detail.code),
            (Severity::Info, NO_DATA)
        );
    }

    #[test]
    fn a_seats_excess_is_tallied_and_logged_and_the_case_book_stays_empty() {
        use crate::{AntiCheatServer, CaseBook, CasePolicy, MatchId};
        // A server seat's pawn (BEH-10), judged by the server's own scheduler.
        let seat = ConnectionId::local_seat(0, 1);
        let mut r = Rig::new(Some(seat));
        let counters = Arc::new(CheckCounters::default());
        let mut ac =
            AntiCheatServer::new(MatchId(1), HZ, 1.0, CaseBook::new(CasePolicy::default()));
        ac.register_validator(Box::new(MovementValidator::new(
            1.05,
            Arc::clone(&counters),
        )));
        let step = |r: &mut Rig, ac: &mut AntiCheatServer, speed: f64| {
            r.tick += 1;
            r.x += speed / f64::from(r.hz);
            r.write();
            ac.tick(&r.world, r.tick, &[seat, C])
        };
        for _ in 0..60 {
            step(&mut r, &mut ac, 6.5);
        }
        let report = step(&mut r, &mut ac, 20.0);
        assert_eq!((report.reported, report.seat, report.events), (1, 1, 0));
        let tally = ac.seat_tally().clone();
        assert_eq!(
            tally.count(ViolationKind::Movement, HORIZONTAL, Severity::Review),
            1
        );
        assert_eq!(tally.at(Severity::Review), 1);
        assert!(ac.take_events().is_empty());
        assert_eq!(ac.cases().counts().cases_opened, 0);
        assert!(ac.live_case_of(SubjectId::Connection(seat.0)).is_none());
        // Counted with the owned pawns, not as unowned (A2: that count is for NPCs).
        assert_eq!(counters.movement_excess(), 1);
        assert_eq!(counters.movement_excess_unowned(), 0);
        let metrics = euc_diagnostics::Metrics::default();
        tally.publish(&metrics);
        assert_eq!(metrics.gauge("anticheat.seat.movement.review"), 1);
    }

    #[test]
    fn a_gap_with_no_envelope_rebases_instead_of_judging_stale_state() {
        let mut r = Rig::new(Some(C));
        r.run(30, |_| 6.5);
        // Ten ticks in a mode with no envelope at 20 m/s: Info only.
        r.mode = 9;
        r.run(10, |_| 20.0);
        // Back to a known mode, still fast and slowing: the first sample with an envelope
        // re-bases at its own speed, so nothing from before the gap is judged.
        r.mode = WALK;
        r.run(20, |i| 20.0 - 0.5 * i as f64);
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
        // After the re-base the ceiling is carried as usual: a gain is caught.
        r.step(20.0, 0.0);
        assert_eq!(r.reviews(), 1, "{:?}", r.events);
    }

    #[test]
    fn a_view_reset_drops_the_ceiling_to_the_floor_and_checks_nothing() {
        let mut r = Rig::new(Some(C));
        r.run(10, |_| 6.5);
        // A launch carries about 20 m/s.
        r.disc = Some(r.tick + 1);
        r.run(10, |i| 20.0 - 0.1 * i as f64);
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
        // The view reset's sample is not checked, however fast.
        r.reset = true;
        r.step(40.0, 0.0);
        r.reset = false;
        assert_eq!(r.reviews(), 0, "{:?}", r.events);
        // And the carried 20 m/s is gone: the next fast tick is caught against the floor.
        r.step(12.0, 0.0);
        assert_eq!(r.reviews(), 1, "{:?}", r.events);
        assert!((r.events[0].detail.limit - 6.5 * 1.05).abs() < 1e-3);
    }

    #[test]
    fn an_owner_change_drops_the_ceiling_to_the_floor_and_checks_nothing() {
        let mut r = Rig::new(Some(C));
        r.run(10, |_| 6.5);
        r.disc = Some(r.tick + 1);
        r.run(10, |i| 20.0 - 0.1 * i as f64);
        let other = ConnectionId(8);
        r.world.insert(r.pawn, Owner(other)).unwrap();
        r.step(40.0, 0.0);
        assert!(r.events.is_empty(), "{:?}", r.events);
        r.world.insert(r.pawn, Owner(C)).unwrap();
        r.step(6.5, 0.0);
        assert!(r.events.is_empty(), "{:?}", r.events);
        r.step(6.5, 0.0);
        r.step(12.0, 0.0);
        assert_eq!(r.reviews(), 1, "{:?}", r.events);
    }

    #[test]
    fn findings_are_review_never_restrict() {
        let mut r = Rig::new(Some(C));
        for _ in 0..100 {
            r.step(30.0, 1.0);
        }
        assert!(r.reviews() > 0);
        assert!(r.events.iter().all(|e| e.severity != Severity::Restrict));
    }
}
