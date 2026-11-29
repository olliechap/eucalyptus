//! What a brain knows about others: memory records from perception. Brains read only these,
//! never another entity's true state.

use euc_ecs::{Component, Entity};
use euc_math::{Vec3, WorldPos};

/// How a target was last sensed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SenseKind {
    #[default]
    Sight,
    Hearing,
    Damage,
    /// Told by the squad.
    Squad,
}

/// How aware an observer is of a target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Awareness {
    #[default]
    Unaware,
    Suspicious,
    Alerted,
    Combat,
}

/// What an observer remembers of one target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetMemory {
    pub target: Entity,
    pub last_pos: WorldPos,
    pub last_vel: Vec3,
    pub last_seen_tick: u64,
    /// The last tick sight checked it.
    pub last_checked_tick: u64,
    /// 0 to 1: how much the record is still trusted.
    pub confidence: f32,
    /// The awareness meter, 0 to 1.
    pub meter: f32,
    pub awareness: Awareness,
    pub sense: SenseKind,
    /// Whether it is in sight this tick.
    pub visible: bool,
    /// The point last seen (head, chest or pelvis), or where a noise came from.
    pub aim_point: WorldPos,
}

/// An observer's memory, ordered by target (`Entity::to_bits`); [`Self::last_known`] relies on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerceptionMemory {
    pub records: Vec<TargetMemory>,
}

impl Component for PerceptionMemory {}

impl PerceptionMemory {
    pub fn known_targets(&self) -> impl Iterator<Item = &TargetMemory> {
        self.records.iter()
    }

    /// The record of `target`, found by binary search: perception keeps the records in
    /// target order (`Entity::to_bits`), and code that writes `records` must keep that order
    /// (checked in debug builds).
    pub fn last_known(&self, target: Entity) -> Option<&TargetMemory> {
        debug_assert!(
            self.records.is_sorted_by_key(|r| r.target.to_bits()),
            "PerceptionMemory::records must stay in target order"
        );
        self.records
            .binary_search_by_key(&target.to_bits(), |r| r.target.to_bits())
            .ok()
            .map(|i| &self.records[i])
    }

    pub fn awareness(&self, target: Entity) -> Awareness {
        self.last_known(target)
            .map_or(Awareness::Unaware, |r| r.awareness)
    }

    /// The most aware, then most confident, then nearest-in-order record at `level` or above.
    pub fn most_threatening(&self, level: Awareness) -> Option<&TargetMemory> {
        self.records
            .iter()
            .filter(|r| r.awareness >= level)
            .max_by(|a, b| {
                a.awareness
                    .cmp(&b.awareness)
                    .then(a.confidence.total_cmp(&b.confidence))
                    .then(b.target.to_bits().cmp(&a.target.to_bits()))
            })
    }
}

// ------------------------------------------------------------------------------------ the senses

use euc_audio_types::{GameplayLoudness, LoudnessKind};
use euc_ecs::{Event, QueryState, Resource, World};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;

use crate::{Brain, BrainClock, BrainFlags, BrainScheduler, FactionId, WakeReason};

/// The perceive system.
pub const PERCEIVE: &str = "ai.perceive";
/// The profiler zone it opens.
pub const SPAN_PERCEIVE: &str = "euc.behavior.perceive";

/// An observer's senses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Perception {
    pub faction: FactionId,
    /// The whole sight cone, in degrees.
    pub fov_deg: f32,
    pub sight_m: f32,
    pub eye_height_m: f32,
    /// Where the observer looks. Gameplay keeps it in step with the pawn's view.
    pub look_dir: Vec3,
    /// Multiplies how far noises carry to this observer.
    pub hearing_scale: f32,
    /// Multiplies how fast awareness rises: the difficulty lever.
    pub awareness_scale: f32,
    /// Meter gained per second of full-strength sight.
    pub rise_per_s: f32,
    /// Meter lost per second without input.
    pub decay_per_s: f32,
    /// Seconds an unseen record stays trusted.
    pub memory_s: f32,
}

impl Default for Perception {
    fn default() -> Self {
        Self {
            faction: FactionId::default(),
            fov_deg: 120.0,
            sight_m: 40.0,
            eye_height_m: 1.6,
            look_dir: Vec3::new(0.0, 0.0, -1.0),
            hearing_scale: 1.0,
            awareness_scale: 1.0,
            rise_per_s: 2.5,
            decay_per_s: 0.25,
            memory_s: 8.0,
        }
    }
}

impl Component for Perception {}

/// Something observers can see, with the heights of the points sight checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Perceivable {
    pub faction: FactionId,
    /// Heights above the transform of the head, chest and pelvis.
    pub points: [f32; 3],
    /// 0 to 1: stance, light and cover modifiers from gameplay.
    pub visibility: f32,
}

impl Default for Perceivable {
    fn default() -> Self {
        Self {
            faction: FactionId::default(),
            points: [1.7, 1.2, 0.9],
            visibility: 1.0,
        }
    }
}

impl Component for Perceivable {}

/// What a stimulus was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StimulusKind {
    Gunshot,
    Footstep,
    Explosion,
    Shout,
    Damage,
    Custom(u16),
}

/// Something an observer may notice without seeing it: built from gameplay's
/// [`GameplayLoudness`] for sounds, or sent directly for damage, touch and squad calls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stimulus {
    pub kind: StimulusKind,
    pub pos: WorldPos,
    /// How far it carries, in metres. Damage reaches only its target.
    pub radius_m: f32,
    pub instigator: Option<Entity>,
    /// For damage, who was hurt.
    pub target: Option<Entity>,
}

impl Event for Stimulus {}

/// Perception's budget and tick length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerceptionConfig {
    /// `ai.perception_rays_per_tick`.
    pub rays_per_tick: u32,
    pub tick_dt: f32,
}

impl Default for PerceptionConfig {
    fn default() -> Self {
        Self {
            rays_per_tick: 4096,
            tick_dt: 1.0 / 60.0,
        }
    }
}

impl Resource for PerceptionConfig {}

impl PerceptionConfig {
    pub fn from_settings(values: &Resolved) -> Self {
        let mut c = Self::default();
        c.apply_with(|k| values.get(k).cloned());
        c
    }

    pub fn apply_cvars(&mut self, cvars: &CVarRegistry) {
        self.apply_with(|key| cvars.get::<SettingValue>(key).ok());
    }

    fn apply_with(&mut self, get: impl Fn(&str) -> Option<SettingValue>) {
        if let Some(n) = get("ai.perception_rays_per_tick")
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
        {
            self.rays_per_tick = n.clamp(0.0, 1_000_000.0) as u32;
        }
    }
}

/// Counters from the last perceive, for tests and debug views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PerceptionStats {
    pub candidates: u32,
    pub checked: u32,
    pub rays: u32,
    pub deferred: u32,
    pub heard: u32,
}

impl Resource for PerceptionStats {}

const SUSPICIOUS: f32 = 0.25;
const ALERTED: f32 = 0.6;

fn level(meter: f32) -> Awareness {
    if meter >= 0.999 {
        Awareness::Combat
    } else if meter >= ALERTED {
        Awareness::Alerted
    } else if meter >= SUSPICIOUS {
        Awareness::Suspicious
    } else {
        Awareness::Unaware
    }
}

#[derive(Clone, Copy)]
struct Target {
    entity: Entity,
    pos: WorldPos,
    faction: FactionId,
    points: [f32; 3],
    visibility: f32,
}

#[derive(Clone, Copy)]
struct Observer {
    entity: Entity,
    eye: WorldPos,
    p: Perception,
    /// The observer's own body, which its rays pass through.
    filter: euc_physics::QueryFilter,
}

/// What one observer learned of one target this tick.
#[derive(Clone, Copy, Default)]
struct Sensed {
    seen: Option<(f32, WorldPos)>,
    checked: bool,
    /// A sight candidate the ray budget skipped: no news this tick.
    deferred: bool,
    heard: Option<(f32, WorldPos, SenseKind)>,
}

type TargetQuery = QueryState<(
    Entity,
    &'static Perceivable,
    &'static euc_physics::WorldTransform,
)>;
type ObserverQuery = QueryState<(
    Entity,
    &'static Perception,
    &'static euc_physics::WorldTransform,
)>;

/// The perceive system with its buffers kept from tick to tick, so a warm tick allocates
/// nothing (BEH-20, invariant 3). The plugin registers one; [`perceive`] runs a fresh one.
/// Only observers (`Perception`) and targets (`Perceivable`) are scanned, each memory is
/// updated in place, and every observer's sight rays go to physics as one batch.
#[derive(Default)]
pub struct Perceiver {
    queries: Option<(TargetQuery, ObserverQuery)>,
    targets: Vec<Target>,
    observers: Vec<Observer>,
    /// Observers × targets, row-major.
    sensed: Vec<Sensed>,
    /// (priority, observer, target, distance) of each sight candidate.
    cands: Vec<(f32, u32, u32, f32)>,
    /// The candidates the ray budget takes: (observer, target, distance).
    checks: Vec<(u32, u32, f32)>,
    rays: Vec<euc_physics::Ray>,
    hits: Vec<Option<euc_physics::RayHit>>,
    /// Each observer's wake this tick, the least of its reasons (as the scheduler keeps).
    wakes: Vec<Option<WakeReason>>,
    next: Vec<TargetMemory>,
    /// The most ray-batch parts the simulation's job pool has been reserved for, and that pool
    /// (held weakly, so a replaced pool is never mistaken for it).
    reserved_parts: usize,
    reserved_pool: Option<std::sync::Weak<euc_kernel::JobSystem>>,
}

/// One tick of every observer's senses, in entity order. This is the only code in the crate
/// that reads another entity's true position; brains see only the memory it writes. It runs a
/// new [`Perceiver`], so it allocates its buffers each call; the plugin's system keeps one.
pub fn perceive(world: &mut World) {
    Perceiver::default().run(world);
}

impl Perceiver {
    /// One tick of every observer's senses, in entity order.
    pub fn run(&mut self, world: &mut World) {
        let config = world
            .resource::<PerceptionConfig>()
            .copied()
            .unwrap_or_default();
        let tick = world.resource::<BrainClock>().map_or(0, |c| c.tick);
        self.gather(world);
        let mut stats = PerceptionStats::default();
        self.choose(world, tick, config.rays_per_tick, &mut stats);
        self.cast(world, &mut stats);
        self.hear(world, &mut stats);
        self.remember(world, tick, config.tick_dt);
        match world.resource_mut::<PerceptionStats>() {
            Some(s) => *s = stats,
            None => world.insert_resource(stats),
        }
    }

    /// Targets and observers with a transform, each in entity order.
    fn gather(&mut self, world: &mut World) {
        let (tq, oq) = self
            .queries
            .get_or_insert_with(|| (world.query(), world.query()));
        let physics = world.resource::<euc_physics::PhysicsWorld>();
        self.targets.clear();
        for (entity, t, at) in tq.iter(world) {
            self.targets.push(Target {
                entity,
                pos: at.position,
                faction: t.faction,
                points: t.points,
                visibility: t.visibility.clamp(0.0, 1.0),
            });
        }
        self.observers.clear();
        for (entity, p, at) in oq.iter(world) {
            let mut filter = euc_physics::QueryFilter::default();
            if let Some(body) = physics.and_then(|ph| ph.body_of(entity)) {
                filter = filter.exclude_body(body);
            }
            self.observers.push(Observer {
                entity,
                eye: at.position.offset(Vec3::new(0.0, p.eye_height_m, 0.0)),
                p: *p,
                filter,
            });
        }
        // Entities are unique, so an unstable sort (which allocates nothing) gives entity order.
        self.targets.sort_unstable_by_key(|t| t.entity.to_bits());
        self.observers.sort_unstable_by_key(|o| o.entity.to_bits());
        self.sensed.clear();
        self.sensed
            .resize(self.observers.len() * self.targets.len(), Sensed::default());
    }

    /// Sight candidates in range and in the cone, by priority: threat over distance, longer
    /// unchecked first; the ray budget takes them in that order.
    fn choose(
        &mut self,
        world: &World,
        tick: u64,
        rays_per_tick: u32,
        stats: &mut PerceptionStats,
    ) {
        let (observers, targets) = (&self.observers, &self.targets);
        self.cands.clear();
        for (oi, o) in observers.iter().enumerate() {
            let look = o.p.look_dir.normalize_or_zero();
            let cos_half = euc_math::det::cos((o.p.fov_deg * 0.5).to_radians());
            let memory = world.get::<PerceptionMemory>(o.entity);
            for (ti, t) in targets.iter().enumerate() {
                if t.entity == o.entity || t.faction == o.p.faction {
                    continue;
                }
                let chest = t.pos.offset(Vec3::new(0.0, t.points[1], 0.0));
                let to = chest.relative_to(o.eye);
                let dist = to.length();
                if dist > o.p.sight_m || dist < 1e-3 || to.normalize_or_zero().dot(look) < cos_half
                {
                    continue;
                }
                let rec = memory.and_then(|m| m.last_known(t.entity));
                let since =
                    rec.map_or(60, |r| tick.saturating_sub(r.last_checked_tick).min(60)) as f32;
                let threat = rec.map_or(0.1, |r| r.meter + 0.1);
                self.cands.push((
                    threat / dist.max(1.0) * (1.0 + since),
                    oi as u32,
                    ti as u32,
                    dist,
                ));
            }
        }
        stats.candidates = self.cands.len() as u32;
        // The budget takes the first `take` candidates by priority, highest first, then observer
        // and target in entity order. Observers and targets are already in entity order, so
        // their indices order them as their entities do, and the whole order is one integer key
        // (BEH-23: comparing through the entities cost more than the rays). Each (observer,
        // target) pair is one candidate, so keys are unique, and selecting the first `take`
        // before sorting them gives exactly the prefix a full sort gives, allocating nothing.
        let key = |c: &(f32, u32, u32, f32)| -> u128 {
            let bits = c.0.to_bits();
            // `f32::total_cmp`'s order as an unsigned integer, then flipped: highest first.
            let ordered = if bits >> 31 == 1 {
                !bits
            } else {
                bits | 0x8000_0000
            };
            (u128::from(!ordered) << 64) | (u128::from(c.1) << 32) | u128::from(c.2)
        };
        let take = (rays_per_tick / 3) as usize;
        if self.cands.len() > take {
            if take > 0 {
                self.cands.select_nth_unstable_by_key(take - 1, key);
            }
            let n = targets.len();
            for &(_, oi, ti, _) in &self.cands[take..] {
                stats.deferred += 1;
                self.sensed[oi as usize * n + ti as usize].deferred = true;
            }
            self.cands.truncate(take);
        }
        self.cands.sort_unstable_by_key(key);
        self.checks.clear();
        self.checks
            .extend(self.cands.iter().map(|&(_, oi, ti, dist)| (oi, ti, dist)));
    }

    /// Every check's three sight rays (head, chest, pelvis), all observers in one batch, each
    /// passing through its own observer's body. Smoke (GAME-32): a sight point behind enough
    /// sight-blocking volume is not seen.
    fn cast(&mut self, world: &World, stats: &mut PerceptionStats) {
        let Some(physics) = world.resource::<euc_physics::PhysicsWorld>() else {
            return;
        };
        let smoke = world
            .resource::<crate::SightBlockers>()
            .filter(|b| !b.volumes.is_empty());
        let (observers, targets) = (&self.observers, &self.targets);
        self.rays.clear();
        for &(oi, ti, _) in &self.checks {
            let (o, t) = (&observers[oi as usize], &targets[ti as usize]);
            for h in t.points {
                let point = t.pos.offset(Vec3::new(0.0, h, 0.0));
                let to = point.relative_to(o.eye);
                self.rays.push(euc_physics::Ray::new(
                    o.eye,
                    to.normalize_or_zero(),
                    to.length(),
                ));
            }
        }
        let query = physics.query();
        self.hits.clear();
        self.hits.resize(self.rays.len(), None);
        let checks = &self.checks;
        let filter = |k: usize| observers[checks[k / 3].0 as usize].filter;
        match world.resource::<euc_physics::SimJobs>() {
            // The rays go out on the simulation's jobs, `physics.batch_ray_bucket` a job. The
            // pool is reserved for this batch's parts the first time it needs more, so a warm
            // tick allocates nothing (BEH-23 on KERN-31). Each ray's hit depends only on the ray,
            // its filter and the scene, so the result is the same at any worker count.
            Some(jobs) => {
                // A pool replaced since the last reservation (a new `SimJobs`) is reserved
                // afresh. The pool is shared: another batch queued at the same time (another
                // system's on the same tick) can still grow its lane once, as KERN-31 says.
                let parts = self.rays.len().div_ceil(query.batch_bucket());
                let same_pool = self
                    .reserved_pool
                    .as_ref()
                    .is_some_and(|p| std::ptr::eq(p.as_ptr(), std::sync::Arc::as_ptr(&jobs.0)));
                if !same_pool || parts > self.reserved_parts {
                    jobs.0.reserve(euc_kernel::Reservation {
                        queue_depth: parts,
                        scope_states: 1,
                    });
                    self.reserved_parts = if same_pool {
                        parts.max(self.reserved_parts)
                    } else {
                        parts
                    };
                    self.reserved_pool = Some(std::sync::Arc::downgrade(&jobs.0));
                }
                query.batch_raycast_by(&jobs.0, &self.rays, filter, &mut self.hits);
            }
            None => {
                for (k, (ray, hit)) in self.rays.iter().zip(self.hits.iter_mut()).enumerate() {
                    *hit = query.raycast(ray, &filter(k));
                }
            }
        }
        stats.rays += self.rays.len() as u32;
        let n = targets.len();
        for (k, &(oi, ti, dist)) in self.checks.iter().enumerate() {
            let (o, t) = (&observers[oi as usize], &targets[ti as usize]);
            let s = &mut self.sensed[oi as usize * n + ti as usize];
            s.checked = true;
            stats.checked += 1;
            for p in 0..3 {
                let ray = &self.rays[k * 3 + p];
                let clear = match self.hits[k * 3 + p] {
                    None => true,
                    Some(h) => h.entity == Some(t.entity) || h.distance >= ray.max_dist - 0.3,
                };
                let point = t.pos.offset(Vec3::new(0.0, t.points[p], 0.0));
                if clear && !smoke.is_some_and(|b| b.blocks(o.eye, point)) {
                    s.seen = Some((dist, point));
                    break;
                }
            }
        }
    }

    /// Hearing: gameplay's loudness events and direct stimuli, read in place.
    fn hear(&mut self, world: &World, stats: &mut PerceptionStats) {
        let loud = world.events::<GameplayLoudness>().map(|l| Stimulus {
            kind: match l.kind {
                LoudnessKind::Gunshot | LoudnessKind::SuppressedShot => StimulusKind::Gunshot,
                LoudnessKind::Explosion => StimulusKind::Explosion,
                LoudnessKind::Footstep => StimulusKind::Footstep,
                LoudnessKind::Voice => StimulusKind::Shout,
                LoudnessKind::Vehicle | LoudnessKind::Impact => StimulusKind::Custom(0),
            },
            pos: l.pos,
            radius_m: l.radius_m,
            instigator: l.source,
            target: None,
        });
        let (observers, targets) = (&self.observers, &self.targets);
        let n = targets.len();
        self.wakes.clear();
        self.wakes.resize(observers.len(), None);
        for s in world.events::<Stimulus>().copied().chain(loud) {
            let Some(src) = s.instigator else {
                continue;
            };
            let Ok(ti) = targets.binary_search_by_key(&src.to_bits(), |t| t.entity.to_bits())
            else {
                continue;
            };
            for (oi, o) in observers.iter().enumerate() {
                if src == o.entity || targets[ti].faction == o.p.faction {
                    continue;
                }
                let (gain, kind) = match s.kind {
                    StimulusKind::Damage if s.target == Some(o.entity) => (1.0, SenseKind::Damage),
                    StimulusKind::Damage => continue,
                    StimulusKind::Gunshot | StimulusKind::Explosion => (0.6, SenseKind::Hearing),
                    _ => (0.3, SenseKind::Hearing),
                };
                if kind == SenseKind::Hearing
                    && s.pos.distance(o.eye) > f64::from(s.radius_m * o.p.hearing_scale)
                {
                    continue;
                }
                if kind == SenseKind::Damage {
                    wake(&mut self.wakes[oi], WakeReason::Damaged);
                }
                let h = &mut self.sensed[oi * n + ti].heard;
                if h.is_none_or(|(g, _, _)| gain > g) {
                    *h = Some((gain, s.pos, kind));
                }
                stats.heard += 1;
            }
        }
    }

    /// Memory and awareness, each observer's records rewritten in place.
    fn remember(&mut self, world: &mut World, tick: u64, dt: f32) {
        let n = self.targets.len();
        for oi in 0..self.observers.len() {
            let o = self.observers[oi];
            if world.get::<PerceptionMemory>(o.entity).is_none() {
                let _ = world.insert(o.entity, PerceptionMemory::default());
            }
            let Some(memory) = world.get_mut::<PerceptionMemory>(o.entity) else {
                continue;
            };
            self.next.clear();
            // An observer can know at most every target, so with room for them all neither
            // buffer grows as targets become known: only while the target count grows.
            self.next.reserve(n);
            for (ti, t) in self.targets.iter().enumerate() {
                let old = memory.last_known(t.entity).copied();
                let s = self.sensed[oi * n + ti];
                if old.is_none() && s.seen.is_none() && s.heard.is_none() {
                    continue;
                }
                let mut r = old.unwrap_or(TargetMemory {
                    target: t.entity,
                    last_pos: t.pos,
                    last_vel: Vec3::ZERO,
                    last_seen_tick: tick,
                    last_checked_tick: tick,
                    confidence: 0.0,
                    meter: 0.0,
                    awareness: Awareness::Unaware,
                    sense: SenseKind::Sight,
                    visible: false,
                    aim_point: t.pos,
                });
                if s.checked {
                    r.last_checked_tick = tick;
                }
                match s.seen {
                    // A target with no visibility (fully hidden by stance, light or cover) is
                    // not seen.
                    Some((dist, point)) if t.visibility > 0.0 => {
                        let strength = t.visibility * (1.0 - 0.5 * dist / o.p.sight_m.max(1e-3));
                        r.meter = (r.meter + o.p.rise_per_s * strength * o.p.awareness_scale * dt)
                            .min(1.0);
                        let gap = tick.saturating_sub(r.last_seen_tick);
                        r.last_vel = if old.is_some_and(|o| o.visible) && (1..=10).contains(&gap) {
                            t.pos.relative_to(r.last_pos) * (1.0 / (gap as f32 * dt))
                        } else {
                            Vec3::ZERO
                        };
                        r.last_pos = t.pos;
                        r.aim_point = point;
                        r.last_seen_tick = tick;
                        r.confidence = 1.0;
                        r.sense = SenseKind::Sight;
                        r.visible = true;
                    }
                    // A candidate the budget skipped keeps what it had.
                    None if s.deferred => {}
                    // Checked and hidden, or out of range or the cone: no sight this tick.
                    _ => {
                        r.visible = false;
                        r.meter = (r.meter - o.p.decay_per_s * dt).max(0.0);
                        r.confidence = (r.confidence - dt / o.p.memory_s.max(1e-3)).max(0.0);
                    }
                }
                if let Some((gain, pos, kind)) = s.heard {
                    r.meter = (r.meter + gain).min(1.0);
                    if !r.visible {
                        // A noise tells where it was, not where the source is now.
                        r.last_pos = pos;
                        r.aim_point = pos;
                        r.last_vel = Vec3::ZERO;
                        r.last_seen_tick = tick;
                        r.confidence = r.confidence.max(0.6);
                        r.sense = kind;
                    }
                }
                let before = old.map_or(Awareness::Unaware, |o| o.awareness);
                // Combat holds until the meter falls back below Alerted, so a target ducking out
                // of sight for a moment does not end the fight.
                r.awareness = if r.awareness == Awareness::Combat && r.meter >= ALERTED {
                    Awareness::Combat
                } else {
                    level(r.meter)
                };
                if r.awareness >= Awareness::Alerted && before < Awareness::Alerted {
                    wake(&mut self.wakes[oi], WakeReason::NewHostile);
                }
                if r.meter > 0.0 || r.confidence > 0.0 {
                    self.next.push(r);
                }
            }
            // Copied back into the observer's own buffer, so each keeps its capacity.
            memory.records.clear();
            memory.records.reserve(n);
            memory.records.extend_from_slice(&self.next);
            let combat = memory
                .records
                .iter()
                .any(|r| r.awareness == Awareness::Combat);
            if let Some(b) = world.get_mut::<Brain>(o.entity) {
                b.flags.set(BrainFlags::COMBAT, combat);
            }
        }
        if let Some(s) = world.resource_mut::<BrainScheduler>() {
            // Room for every observer's wake, so waking allocates only while the observer
            // count grows.
            s.reserve_wakes(self.observers.len());
            for (o, r) in self.observers.iter().zip(&self.wakes) {
                if let Some(r) = *r {
                    s.wake(o.entity, r);
                }
            }
        }
    }
}

fn wake(slot: &mut Option<WakeReason>, reason: WakeReason) {
    *slot = Some(slot.map_or(reason, |r| r.min(reason)));
}
