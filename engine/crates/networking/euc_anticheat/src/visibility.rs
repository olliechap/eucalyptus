//! The visibility policy (ACHT-03): replication sends a client only the pawns and projectiles it
//! could see or hear, with margins, so a wallhack has less to show.
//!
//! [`VisibilityPolicy`] is a replication [`RelevancyPolicy`]; [`install_visibility`] registers it
//! and the per-tick system that gathers what it hears. It judges candidates of the named classes
//! (by default `pawn` and `projectile`); everything else, the client's own entities, teammates and
//! entities the server forced relevant are kept. A carried weapon or anything else parented to a
//! pawn with `NetRelevancyParent` hides with it (REPL-26), so the policy never sees it.
//!
//! A candidate is **kept** when any of these holds:
//! - **Heard**: within max(`anticheat.visibility_hearing_m`, the minimum for every source, and
//!   its own movement's noise this tick, `ServerMotion::noise_radius_m`) of the view, or inside
//!   the radius of a discrete `GameplayLoudness` it made (a shot, a landing, an explosion; not a
//!   footstep) within `anticheat.visibility_noise_memory_ms`. A silent weapon's shot is not
//!   heard. The gather runs after gameplay's loudness systems ([`GATHER_AFTER`]).
//! - **In sight**: one of at most five rays is clear of sight-blocking geometry. The rays are, in
//!   order, eye to chest, eye to head, the left eye to the target's right point, the right eye to
//!   its left point, and the upper eye to the head; the first clear one ends the test.
//! - **Held**: it was in sight or heard within `anticheat.visibility_hysteresis_ms`.
//!
//! **The margins are derived, not set** (the ACHT-03 ruling, Q3). The server's eye lags the
//! client's predicted eye by `T = ceiling + (k + 2) / hz` (the connection's lag-compensation
//! ceiling, which is `srtt + 2·rttvar`, its largest interpolation delay, its input lead and the
//! view slack, the conservative choice the ruling allowed; the hidden-target re-judge interval
//! `k`, one send interval and one more so the client holds two samples), capped at
//! the server's rewind window (`netcode.server_rewind_ms`, and three ticks more at 30 Hz). The viewer's eye can move `p = v_view × T` sideways in that time,
//! and `min(jump_apex_m, max_up × T)` up, with `v_view` its fastest grounded speed; the target
//! can move `m = v_target × (k + 1) / hz`, since the client draws it in the past. A client with
//! no measure yet gets the cap. A third-person view (`ServerMotion::view_side_m`, the shoulder
//! offset) widens the sideways margin on both sides. A viewer whose pawn is unknown gets the
//! widest envelope the match has; with none, every candidate is kept. A point target (a
//! projectile) moves as fast as it moved since it was last judged.
//!
//! **What blocks sight**: colliders on [`VisibilityConfig::blocking_layers`], solid, and not on a
//! character or a rewound mover (the filter skips hit-relevant colliders on bodies that are not
//! static). A level puts glass, fences and foliage on a layer outside the mask; doors and walls
//! stay on it.
//!
//! **Cost.** A hidden target is judged every tick by replication; the policy casts its rays only
//! every `k` (`anticheat.visibility_rejudge_ticks`) ticks, staggered by target and client, and
//! returns the cached `Drop` between. A client's pass casts at most
//! `anticheat.visibility_max_rays` rays, visiting candidates nearest first; past the cap every
//! candidate not yet judged is kept and counted (`anticheat.visibility_fail_open`).
//!
//! **It always fails open.** No view, no physics query, no frame from the gather system, no
//! envelope for the viewer: every candidate is kept, with a warning once. A judged entity that is
//! not a point and has no `ServerMotion` is kept, counted and warned about once. A wallhack that
//! sees a little more costs only against cheaters; a target that pops in harms every player. `install_visibility` refuses a world with
//! no physics, which is a configuration error.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use euc_audio_types::{GameplayLoudness, LoudnessKind};
use euc_diagnostics::Metrics;
use euc_ecs::{Entity, Resource, SystemDesc, World};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_netcode::{
    LagCompensationConfig, LagCompensator, MovementEnvelope, NetValidation, ServerInputs,
    ServerMotion, ServerRecord, ValidationLimits,
};
use euc_physics::{LayerMask, PhysicsWorld, QueryFilter, Ray, SceneQuery};
use euc_replication::{
    ClientView, NetClass, NetEntity, NetRelevancyParent, NetTeam, Owner, RelevancyCandidate,
    RelevancyPolicy, RelevancyVerdict, RelevancyVerdicts, ReplicationCommandsExt,
    ReplicationRegistry,
};

use crate::AntiCheatSettings;

/// The per-tick gather system [`install_visibility`] adds.
pub const VISIBILITY_GATHER: &str = "anticheat.visibility_gather";

/// The system the gather runs after: gameplay's `gameplay.loudness` (GAME-42), which runs after
/// its weapons' noises, so the gather reads every noise of the tick in one fixed order. A world
/// without gameplay ignores the anchor.
pub const GATHER_AFTER: &str = "gameplay.loudness";

/// The highest movement-mode code the policy reads envelopes for.
const MAX_MODE: u8 = 15;

/// Where on a pawn the chest is, as a share of its eye height.
const CHEST_SHARE: f32 = 0.75;

/// A ray shorter than this (metres) is clear: the two points are as good as the same.
const MIN_RAY_M: f64 = 0.01;

fn add(a: DVec3, b: DVec3) -> DVec3 {
    DVec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn sub(a: DVec3, b: DVec3) -> DVec3 {
    DVec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn scale(a: DVec3, s: f64) -> DVec3 {
    DVec3::new(a.x * s, a.y * s, a.z * s)
}

/// How a game sets the policy up; the numbers come from [`AntiCheatSettings`].
#[derive(Clone, Debug, PartialEq)]
pub struct VisibilityConfig {
    /// The replication classes judged. A name the registry does not have is skipped with a
    /// warning.
    pub classes: Vec<String>,
    /// The judged classes that are points (a projectile): judged at their origin. A judged
    /// entity of any other class with no `ServerMotion` cannot be aimed at, so it is kept.
    pub point_classes: Vec<String>,
    /// The collision layers whose solid colliders block sight. Everything else (glass, fences,
    /// foliage) is seen through. Layer names are project data, so the game sets the mask.
    pub blocking_layers: LayerMask,
}

impl Default for VisibilityConfig {
    fn default() -> Self {
        Self {
            classes: vec!["pawn".to_string(), "projectile".to_string()],
            point_classes: vec!["projectile".to_string()],
            blocking_layers: LayerMask::ALL,
        }
    }
}

/// Why the policy could not be installed.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum VisibilityError {
    #[error("the visibility policy needs euc_physics' PhysicsPlugin on the server world")]
    NoPhysics,
    #[error("none of the visibility policy's classes {0:?} is in the replication registry")]
    NoClasses(Vec<String>),
}

/// The policy's numbers, from [`AntiCheatSettings`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisibilityTuning {
    /// `anticheat.visibility_hysteresis_ms`.
    pub hold_ms: u32,
    /// `anticheat.visibility_hearing_m`.
    pub hearing_m: f32,
    /// `anticheat.visibility_noise_memory_ms`.
    pub noise_memory_ms: u32,
    /// `anticheat.visibility_rejudge_ticks`, 1 to 4.
    pub rejudge_ticks: u32,
    /// `anticheat.visibility_max_rays`, per client per pass.
    pub max_rays: u32,
}

impl VisibilityTuning {
    pub fn from_settings(s: &AntiCheatSettings) -> Self {
        Self {
            hold_ms: s.visibility_hysteresis_ms,
            hearing_m: s.visibility_hearing_m,
            noise_memory_ms: s.visibility_noise_memory_ms,
            rejudge_ticks: s.visibility_rejudge_ticks.clamp(1, 4),
            max_rays: s.visibility_max_rays.max(1),
        }
    }
}

impl Default for VisibilityTuning {
    fn default() -> Self {
        Self::from_settings(&AntiCheatSettings::default())
    }
}

/// The policy's counters, published as `anticheat.visibility_*` gauges.
#[derive(Debug, Default)]
pub struct VisibilityCounters {
    rays: AtomicU64,
    drops: AtomicU64,
    fail_open: AtomicU64,
    warned_no_query: AtomicBool,
    warned_no_frame: AtomicBool,
    warned_no_record: AtomicBool,
    warned_no_reach: AtomicBool,
}

impl VisibilityCounters {
    /// Rays cast.
    pub fn rays(&self) -> u64 {
        self.rays.load(Ordering::Relaxed)
    }

    /// Candidates dropped (hidden from a client).
    pub fn drops(&self) -> u64 {
        self.drops.load(Ordering::Relaxed)
    }

    /// Candidates kept because the policy could not judge them: the ray cap, no query or frame,
    /// a target with no record or a viewer with no reach.
    pub fn fail_open(&self) -> u64 {
        self.fail_open.load(Ordering::Relaxed)
    }

    pub fn publish(&self, metrics: &Metrics) {
        let gauge =
            |name, value: u64| metrics.set_gauge(name, i64::try_from(value).unwrap_or(i64::MAX));
        gauge("anticheat.visibility_rays", self.rays());
        gauge("anticheat.visibility_drops", self.drops());
        gauge("anticheat.visibility_fail_open", self.fail_open());
    }
}

/// What the policy reads each tick, gathered once by [`VISIBILITY_GATHER`] so the policy reads
/// no events and allocates nothing per client.
#[derive(Clone, Debug, Default)]
pub struct VisibilityFrame {
    /// The server tick gathered.
    pub tick: u64,
    tick_hz: u32,
    /// Noises by source entity, sorted: where, how far they carry, and the last tick heard.
    noises: Vec<(Entity, WorldPos, f32, u64)>,
}

impl Resource for VisibilityFrame {}

impl VisibilityFrame {
    fn heard_since(&self, e: Entity, at: WorldPos, since: u64) -> bool {
        let from = self.noises.partition_point(|n| n.0.to_bits() < e.to_bits());
        self.noises[from..]
            .iter()
            .take_while(|n| n.0 == e)
            .any(|n| n.3 >= since && n.1.distance(at) <= f64::from(n.2))
    }
}

/// The [`VISIBILITY_GATHER`] system: gathers the tick's noises into
/// [`VisibilityFrame`]. The tick is netcode's `ServerInputs::tick`; a world with no netcode
/// server counts its own runs.
pub fn visibility_gather(world: &mut World) {
    // The frame is taken and put back in place, so its noise list keeps its capacity and a
    // steady tick allocates nothing (ECS-34): no copy of the events, no new resource box.
    if world.resource::<VisibilityFrame>().is_none() {
        world.insert_resource(VisibilityFrame::default());
    }
    let mut frame = std::mem::take(
        world
            .resource_mut::<VisibilityFrame>()
            .expect("the frame was inserted"),
    );
    let tick = world
        .resource::<ServerInputs>()
        .map_or(frame.tick + 1, |i| i.tick);
    let hz = world
        .resource::<ValidationLimits>()
        .map(ValidationLimits::tick_hz)
        .or_else(|| {
            world
                .resource::<LagCompensator>()
                .map(|l| l.config().tick_hz)
        })
        .unwrap_or(60);
    frame.tick = tick;
    frame.tick_hz = hz.max(1);
    // Keep a noise for the longest hold (1 s) and drop the rest.
    let keep_from = tick.saturating_sub(u64::from(hz));
    // The tick's noises are read in place, not copied (ECS-34).
    for n in world.events::<GameplayLoudness>() {
        // A footstep is heard through its maker's `ServerMotion::noise_radius_m`, continuously,
        // not as a memory of the last step.
        if n.kind == LoudnessKind::Footstep {
            continue;
        }
        if let Some(source) = n.source {
            // A noise gives its carrier away, as a shot does.
            let source = world
                .get::<NetRelevancyParent>(source)
                .map_or(source, |p| p.0);
            frame.noises.push((source, n.pos, n.radius_m, tick));
        }
    }
    frame.noises.retain(|n| n.3 >= keep_from);
    frame
        .noises
        .sort_unstable_by_key(|n| (n.0.to_bits(), std::cmp::Reverse(n.3)));
    *world
        .resource_mut::<VisibilityFrame>()
        .expect("the frame was inserted") = frame;
}

/// Registers the visibility policy with replication and its gather system on `world`, the
/// server's. Refuses a world with no physics, or no class the registry knows.
pub fn install_visibility(
    world: &mut World,
    registry: &ReplicationRegistry,
    settings: &AntiCheatSettings,
    config: VisibilityConfig,
) -> Result<Arc<VisibilityCounters>, VisibilityError> {
    if world.resource::<PhysicsWorld>().is_none() {
        return Err(VisibilityError::NoPhysics);
    }
    let resolve = |names: &[String]| -> Vec<NetClass> {
        names
            .iter()
            .filter_map(|c| {
                let class = registry.class(c);
                if class.is_none() {
                    tracing::warn!(
                        target: "euc_anticheat",
                        "visibility policy: class `{c}` is not in the replication registry; \
                         its entities are never judged"
                    );
                }
                class
            })
            .collect()
    };
    let classes = resolve(&config.classes);
    if classes.is_empty() {
        return Err(VisibilityError::NoClasses(config.classes));
    }
    let points: Vec<NetClass> = config
        .point_classes
        .iter()
        .filter_map(|c| registry.class(c))
        .collect();
    if config.blocking_layers == LayerMask::ALL {
        tracing::warn!(
            target: "euc_anticheat",
            "visibility policy: every collision layer blocks sight, glass and fences too; set \
             VisibilityConfig::blocking_layers"
        );
    }
    let counters = Arc::new(VisibilityCounters::default());
    world.add_system_after(
        GATHER_AFTER,
        SystemDesc {
            name: VISIBILITY_GATHER,
            reads: &[],
            writes: &[],
        },
        visibility_gather,
    );
    world.add_relevancy_policy(VisibilityPolicy::new(
        classes,
        points,
        config.blocking_layers,
        VisibilityTuning::from_settings(settings),
        Arc::clone(&counters),
    ));
    Ok(counters)
}

/// The visibility policy. Build it with [`install_visibility`], or directly for tests.
#[derive(Debug)]
pub struct VisibilityPolicy {
    classes: Vec<NetClass>,
    points: Vec<NetClass>,
    blocking_layers: LayerMask,
    tuning: VisibilityTuning,
    counters: Arc<VisibilityCounters>,
}

impl VisibilityPolicy {
    /// `classes` are judged; `points` among them are judged at their origin.
    pub fn new(
        classes: Vec<NetClass>,
        points: Vec<NetClass>,
        blocking_layers: LayerMask,
        tuning: VisibilityTuning,
        counters: Arc<VisibilityCounters>,
    ) -> Self {
        let (mut classes, mut points) = (classes, points);
        classes.sort_unstable_by_key(|c| c.index());
        points.sort_unstable_by_key(|c| c.index());
        Self {
            classes,
            points,
            blocking_layers,
            tuning,
            counters,
        }
    }
}

/// One target's memory for one client.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    /// The last tick it was in sight or heard.
    last: Option<u64>,
    /// The last verdict was `Drop`, at this tick.
    dropped_at: Option<u64>,
    /// The pass that touched it last.
    pass: u64,
    /// Where it was and the tick, for a point target's speed.
    origin: Option<(WorldPos, u64)>,
}

/// The policy's state for one client.
#[derive(Debug, Default)]
pub struct VisibilityState {
    seen: BTreeMap<NetEntity, Seen>,
    pass: u64,
    /// The client's pawn, found by its `Owner`.
    pawn: Option<Entity>,
    /// Scratch: candidate indices, nearest first.
    order: Vec<u32>,
}

/// Speeds read from a pawn's envelopes: the fastest grounded horizontal speed, the fastest rise
/// and the highest jump.
#[derive(Clone, Copy, Debug, Default)]
struct Reach {
    horizontal: f32,
    up: f32,
    jump_apex: f32,
}

/// `pawn`'s reach from its own envelopes, else the match's; with no pawn, the widest the match
/// allows.
fn reach_of(world: &World, pawn: Option<Entity>) -> Reach {
    let own = pawn.and_then(|p| world.get::<NetValidation>(p));
    let limits = world.resource::<ValidationLimits>();
    let env = |mode: u8| -> Option<MovementEnvelope> {
        own.and_then(|v| v.envelope(mode).copied())
            .or_else(|| limits.and_then(|l| l.movement(mode).copied()))
    };
    let mut r = Reach::default();
    for mode in 0..=MAX_MODE {
        let Some(e) = env(mode) else {
            continue;
        };
        // Unbounded modes (another system drives the pawn) say nothing about its speed.
        if e.max_horizontal_mps >= f32::MAX {
            continue;
        }
        let finite = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        if e.step_up_m > 0.0 {
            r.horizontal = r.horizontal.max(finite(e.max_horizontal_mps));
        }
        r.up = r.up.max(finite(e.max_up_mps));
        r.jump_apex = r.jump_apex.max(finite(e.jump_apex_m));
    }
    r
}

/// A stable spread of targets and clients over the `k` re-judge ticks.
fn stagger(net: NetEntity, client: u32, k: u64) -> u64 {
    (u64::from(net.index()).wrapping_mul(0x9e37_79b9) ^ u64::from(client)) % k
}

/// The points a ray may aim at on a target: chest, head and the chest's left and right, or the
/// origin for anything but a pawn.
#[derive(Clone, Copy, Debug)]
struct Target {
    chest: DVec3,
    head: DVec3,
}

impl RelevancyPolicy for VisibilityPolicy {
    type ClientState = VisibilityState;

    fn name(&self) -> &'static str {
        "anticheat.visibility"
    }

    fn filter(
        &self,
        client: &ClientView<'_>,
        world: &World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
        state: &mut VisibilityState,
    ) {
        let conn = client.connection();
        let keep_all = |why: &AtomicBool, what: &str| {
            if !why.swap(true, Ordering::Relaxed) {
                tracing::warn!(target: "euc_anticheat", "visibility policy: {what}; keeping every candidate");
            }
        };
        // Fail open: no view (a spectator or a client before its pawn), no frame, no query.
        let Some(eye) = client.view_position() else {
            return;
        };
        let Some(frame) = world.resource::<VisibilityFrame>() else {
            keep_all(&self.counters.warned_no_frame, "no gather frame");
            self.counters
                .fail_open
                .fetch_add(candidates.len() as u64, Ordering::Relaxed);
            return;
        };
        let Some(query) = world.resource::<PhysicsWorld>().map(PhysicsWorld::query) else {
            keep_all(&self.counters.warned_no_query, "no physics query");
            self.counters
                .fail_open
                .fetch_add(candidates.len() as u64, Ordering::Relaxed);
            return;
        };
        let tick = frame.tick;
        let hz = f64::from(frame.tick_hz);
        let k = u64::from(self.tuning.rejudge_ticks.clamp(1, 4));
        let hold = (f64::from(self.tuning.hold_ms) * hz / 1000.0).ceil() as u64;
        let since = tick.saturating_sub(hold);
        let memory = (f64::from(self.tuning.noise_memory_ms) * hz / 1000.0).ceil() as u64;
        let heard_from = tick.saturating_sub(memory);
        state.pass += 1;
        let pass = state.pass;

        // The viewer's pawn, by its owner.
        let still_ours =
            |p: Entity| world.is_alive(p) && world.get::<Owner>(p).is_some_and(|o| o.0 == conn);
        if !state.pawn.is_some_and(still_ours) {
            state.pawn = world
                .resource::<ServerRecord>()
                .and_then(|r| r.pawns().iter().copied().find(|&p| still_ours(p)));
        }
        // An unknown viewer is judged with the widest grounded envelope the match has; with none
        // at all, nothing is judged for it.
        let viewer = reach_of(world, state.pawn);
        if viewer.horizontal == 0.0 && viewer.up == 0.0 && viewer.jump_apex == 0.0 {
            keep_all(
                &self.counters.warned_no_reach,
                "no movement envelope for a viewer",
            );
            self.counters
                .fail_open
                .fetch_add(candidates.len() as u64, Ordering::Relaxed);
            return;
        }
        let view_side = state
            .pawn
            .and_then(|p| world.get::<ServerMotion>(p))
            .map_or(0.0, |m| f64::from(m.view_side_m.max(0.0)));

        // The time the client's eye leads the server's, capped at the rewind window.
        let default_cap = LagCompensationConfig::default().server_rewind_ms;
        let (ceiling, cap_ms) =
            world
                .resource::<LagCompensator>()
                .map_or((None, default_cap), |l| {
                    (
                        l.connection_stats(conn).map(|s| s.ceiling_ticks),
                        l.max_rewind_ms(),
                    )
                });
        let cap = f64::from(cap_ms) / 1000.0;
        let t = ceiling
            .filter(|c| c.is_finite() && *c > 0.0)
            .map_or(cap, |c| ((c + (k + 2) as f64) / hz).min(cap));
        let peek = f64::from(viewer.horizontal) * t + view_side;
        let rise = f64::from(viewer.jump_apex).min(f64::from(viewer.up) * t);
        let hearing_m = f64::from(self.tuning.hearing_m);
        let hearing2 = hearing_m * hearing_m;

        let filter = QueryFilter::default()
            .layers(self.blocking_layers)
            .skip_rewound();
        let team = client.team();

        // Nearest first, so a capped pass spends its rays where pop-in would show most.
        state.order.clear();
        state.order.extend(0..candidates.len() as u32);
        state.order.sort_unstable_by(|&a, &b| {
            let (a, b) = (&candidates[a as usize], &candidates[b as usize]);
            a.distance_m
                .total_cmp(&b.distance_m)
                .then(a.entity.cmp(&b.entity))
        });
        let mut rays = 0u32;
        let mut capped = false;
        for &i in &state.order {
            let c = candidates[i as usize];
            let entry = state.seen.entry(c.entity).or_default();
            entry.pass = pass;
            if self
                .classes
                .binary_search_by_key(&c.class.index(), |x| x.index())
                .is_err()
                || world.get::<Owner>(c.source).is_some_and(|o| o.0 == conn)
                || team.is_some() && world.get::<NetTeam>(c.source).copied() == team
            {
                continue;
            }
            let at = c.origin;
            // Heard: within max(the floor, its own movement's noise this tick), or a recent
            // discrete noise of its (a shot, a landing, an explosion) reaches the view.
            let moving = world
                .get::<ServerMotion>(c.source)
                .map_or(0.0, |m| f64::from(m.noise_radius_m.max(0.0)));
            let d = sub(at.0, eye.0).length();
            let d2 = d * d;
            if d2 <= hearing2
                || d2 <= moving * moving
                || frame.heard_since(c.source, eye, heard_from)
            {
                entry.last = Some(tick);
                entry.dropped_at = None;
                continue;
            }
            // A hidden target is re-cast every `k` ticks; between, its `Drop` stands.
            if entry.dropped_at.is_some()
                && !(tick + stagger(c.entity, conn.0, k)).is_multiple_of(k)
            {
                out.set(i as usize, RelevancyVerdict::Drop);
                continue;
            }
            if capped || rays >= self.tuning.max_rays {
                capped = true;
                // Kept unjudged: a stale `Drop` must not stand on its next off-stagger tick.
                entry.dropped_at = None;
                self.counters.fail_open.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let point = self
                .points
                .binary_search_by_key(&c.class.index(), |x| x.index())
                .is_ok();
            let motion = world.get::<ServerMotion>(c.source);
            if motion.is_none() && !point {
                // A pawn with no record cannot be aimed at: judging its feet would hide a head.
                if !self.counters.warned_no_record.swap(true, Ordering::Relaxed) {
                    tracing::warn!(target: "euc_anticheat", "visibility policy: a judged entity has no ServerMotion; keeping it");
                }
                entry.dropped_at = None;
                self.counters.fail_open.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let target = target_of(world, c.source, at);
            // A pawn moves at most its envelope; a point (a projectile) as fast as it moved
            // since it was last judged.
            let v_target = match motion {
                Some(_) => f64::from(reach_of(world, Some(c.source)).horizontal),
                None => entry
                    .origin
                    .filter(|&(_, t)| t < tick)
                    .map_or(0.0, |(o, t)| o.distance(at) * hz / (tick - t) as f64),
            };
            entry.origin = Some((at, tick));
            let margin = v_target * (k + 1) as f64 / hz;
            let (seen, cast) = in_sight(&query, &filter, eye.0, &target, peek, margin, rise);
            rays += cast;
            if seen {
                entry.last = Some(tick);
                entry.dropped_at = None;
                continue;
            }
            if entry.last.is_some_and(|l| l >= since) {
                continue;
            }
            entry.dropped_at = Some(tick);
            out.set(i as usize, RelevancyVerdict::Drop);
            self.counters.drops.fetch_add(1, Ordering::Relaxed);
        }
        self.counters
            .rays
            .fetch_add(u64::from(rays), Ordering::Relaxed);
        // Forget targets that are no longer candidates.
        if state.seen.len() > candidates.len() * 2 + 16 {
            state.seen.retain(|_, s| pass.saturating_sub(s.pass) < 64);
        }
    }

    fn cadence_ticks(&self) -> u32 {
        4
    }
}

fn target_of(world: &World, source: Entity, at: WorldPos) -> Target {
    match world.get::<ServerMotion>(source) {
        Some(m) => {
            let eye = f64::from(m.eye_height_m.max(0.0));
            Target {
                chest: add(m.feet.0, DVec3::new(0.0, eye * f64::from(CHEST_SHARE), 0.0)),
                head: add(m.feet.0, DVec3::new(0.0, eye, 0.0)),
            }
        }
        None => Target {
            chest: at.0,
            head: at.0,
        },
    }
}

/// Whether a ray from the eye (or one moved by the margins) reaches the target, and how many
/// rays it cast: eye to chest, eye to head, left eye to right point, right eye to left point,
/// upper eye to head, stopping at the first clear one.
fn in_sight(
    query: &SceneQuery,
    filter: &QueryFilter,
    eye: DVec3,
    target: &Target,
    peek: f64,
    margin: f64,
    rise: f64,
) -> (bool, u32) {
    let across = {
        let d = sub(target.chest, eye);
        let flat = DVec3::new(d.z, 0.0, -d.x);
        let len = flat.length();
        if len > 1e-9 {
            scale(flat, 1.0 / len)
        } else {
            DVec3::new(1.0, 0.0, 0.0)
        }
    };
    let up = DVec3::new(0.0, rise, 0.0);
    let pairs = [
        (eye, target.chest),
        (eye, target.head),
        (
            sub(eye, scale(across, peek)),
            add(target.chest, scale(across, margin)),
        ),
        (
            add(eye, scale(across, peek)),
            sub(target.chest, scale(across, margin)),
        ),
        (add(eye, up), target.head),
    ];
    let mut cast = 0;
    for (k, (from, to)) in pairs.into_iter().enumerate() {
        // The second ray aims where the first did on a point target; the side and upper rays
        // add nothing with no margin.
        if k == 1 && target.head == target.chest
            || (k == 2 || k == 3) && peek == 0.0 && margin == 0.0
            || k == 4 && rise == 0.0
        {
            continue;
        }
        cast += 1;
        if clear(query, filter, from, to) {
            return (true, cast);
        }
    }
    (false, cast)
}

fn clear(query: &SceneQuery, filter: &QueryFilter, from: DVec3, to: DVec3) -> bool {
    let d = sub(to, from);
    let len = d.length();
    if len < MIN_RAY_M {
        return true;
    }
    let dir = scale(d, 1.0 / len);
    let ray = Ray::new(
        WorldPos(from),
        Vec3::new(dir.x as f32, dir.y as f32, dir.z as f32),
        len as f32,
    );
    query
        .raycast(&ray, filter)
        .is_none_or(|hit| f64::from(hit.distance) >= len - MIN_RAY_M)
}
