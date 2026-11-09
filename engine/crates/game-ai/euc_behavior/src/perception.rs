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

/// An observer's memory, ordered by target.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerceptionMemory {
    pub records: Vec<TargetMemory>,
}

impl Component for PerceptionMemory {}

impl PerceptionMemory {
    pub fn known_targets(&self) -> impl Iterator<Item = &TargetMemory> {
        self.records.iter()
    }

    pub fn last_known(&self, target: Entity) -> Option<&TargetMemory> {
        self.records.iter().find(|r| r.target == target)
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
use euc_ecs::{Event, Resource, World};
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

struct Observer {
    entity: Entity,
    eye: WorldPos,
    p: Perception,
    memory: PerceptionMemory,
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

/// One tick of every observer's senses, in entity order. This is the only code in the crate
/// that reads another entity's true position; brains see only the memory it writes.
pub fn perceive(world: &mut World) {
    use euc_physics::{PhysicsWorld, QueryFilter, Ray, SimJobs, WorldTransform};
    let config = world
        .resource::<PerceptionConfig>()
        .copied()
        .unwrap_or_default();
    let tick = world.resource::<BrainClock>().map_or(0, |c| c.tick);
    let dt = config.tick_dt;
    let mut entities: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    entities.sort_by_key(|e| e.to_bits());
    let mut targets = Vec::new();
    let mut observers = Vec::new();
    for &e in &entities {
        let Some(pos) = world.get::<WorldTransform>(e).map(|t| t.position) else {
            continue;
        };
        if let Some(t) = world.get::<Perceivable>(e) {
            targets.push(Target {
                entity: e,
                pos,
                faction: t.faction,
                points: t.points,
                visibility: t.visibility.clamp(0.0, 1.0),
            });
        }
        if let Some(p) = world.get::<Perception>(e).copied() {
            observers.push(Observer {
                entity: e,
                eye: pos.offset(Vec3::new(0.0, p.eye_height_m, 0.0)),
                p,
                memory: world
                    .get::<PerceptionMemory>(e)
                    .cloned()
                    .unwrap_or_default(),
            });
        }
    }

    // Sight candidates in range and in the cone, by priority: threat over distance, longer
    // unchecked first; the ray budget takes them in that order.
    let mut stats = PerceptionStats::default();
    let mut sensed: Vec<Vec<Sensed>> =
        vec![vec![Sensed::default(); targets.len()]; observers.len()];
    let mut cands: Vec<(f32, usize, usize, f32)> = Vec::new();
    for (oi, o) in observers.iter().enumerate() {
        let look = o.p.look_dir.normalize_or_zero();
        let cos_half = euc_math::det::cos((o.p.fov_deg * 0.5).to_radians());
        for (ti, t) in targets.iter().enumerate() {
            if t.entity == o.entity || t.faction == o.p.faction {
                continue;
            }
            let chest = t.pos.offset(Vec3::new(0.0, t.points[1], 0.0));
            let to = chest.relative_to(o.eye);
            let dist = to.length();
            if dist > o.p.sight_m || dist < 1e-3 || to.normalize_or_zero().dot(look) < cos_half {
                continue;
            }
            let rec = o.memory.last_known(t.entity);
            let since = rec.map_or(60, |r| tick.saturating_sub(r.last_checked_tick).min(60)) as f32;
            let threat = rec.map_or(0.1, |r| r.meter + 0.1);
            cands.push((threat / dist.max(1.0) * (1.0 + since), oi, ti, dist));
        }
    }
    stats.candidates = cands.len() as u32;
    cands.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then(
                observers[a.1]
                    .entity
                    .to_bits()
                    .cmp(&observers[b.1].entity.to_bits()),
            )
            .then(
                targets[a.2]
                    .entity
                    .to_bits()
                    .cmp(&targets[b.2].entity.to_bits()),
            )
    });
    let mut budget = config.rays_per_tick;
    let mut per_observer: Vec<Vec<(usize, f32)>> = vec![Vec::new(); observers.len()];
    for (_, oi, ti, dist) in cands {
        if budget < 3 {
            stats.deferred += 1;
            sensed[oi][ti].deferred = true;
            continue;
        }
        budget -= 3;
        per_observer[oi].push((ti, dist));
    }

    // Smoke (GAME-32): a sight point behind enough sight-blocking volume is not seen.
    let smoke = world
        .resource::<crate::SightBlockers>()
        .filter(|b| !b.volumes.is_empty());
    // One batch of rays per observer, so each excludes its own body.
    if let Some(physics) = world.resource::<PhysicsWorld>() {
        let jobs = world
            .resource::<SimJobs>()
            .map(|j| std::sync::Arc::clone(&j.0))
            .unwrap_or_else(|| std::sync::Arc::new(euc_kernel::JobSystem::new(0)));
        let query = physics.query();
        let mut rays = Vec::new();
        let mut hits = Vec::new();
        for (oi, o) in observers.iter().enumerate() {
            if per_observer[oi].is_empty() {
                continue;
            }
            let mut filter = QueryFilter::default();
            if let Some(body) = physics.body_of(o.entity) {
                filter = filter.exclude_body(body);
            }
            rays.clear();
            for &(ti, _) in &per_observer[oi] {
                for h in targets[ti].points {
                    let point = targets[ti].pos.offset(Vec3::new(0.0, h, 0.0));
                    let to = point.relative_to(o.eye);
                    rays.push(Ray::new(o.eye, to.normalize_or_zero(), to.length()));
                }
            }
            hits.clear();
            hits.resize(rays.len(), None);
            query.batch_raycast(&jobs, &rays, &filter, &mut hits);
            stats.rays += rays.len() as u32;
            for (k, &(ti, dist)) in per_observer[oi].iter().enumerate() {
                let s = &mut sensed[oi][ti];
                s.checked = true;
                stats.checked += 1;
                for p in 0..3 {
                    let ray = &rays[k * 3 + p];
                    let clear = match hits[k * 3 + p] {
                        None => true,
                        Some(h) => {
                            h.entity == Some(targets[ti].entity) || h.distance >= ray.max_dist - 0.3
                        }
                    };
                    let point = targets[ti]
                        .pos
                        .offset(Vec3::new(0.0, targets[ti].points[p], 0.0));
                    if clear && !smoke.is_some_and(|b| b.blocks(o.eye, point)) {
                        s.seen = Some((dist, point));
                        break;
                    }
                }
            }
        }
    }

    // Hearing: gameplay's loudness events and direct stimuli.
    let mut stimuli: Vec<Stimulus> = world.read_events::<Stimulus>();
    for l in world.read_events::<GameplayLoudness>() {
        stimuli.push(Stimulus {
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
    }
    let mut damaged = Vec::new();
    for s in &stimuli {
        let Some(src) = s.instigator else {
            continue;
        };
        let Some(ti) = targets.iter().position(|t| t.entity == src) else {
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
                damaged.push(o.entity);
            }
            let h = &mut sensed[oi][ti].heard;
            if h.is_none_or(|(g, _, _)| gain > g) {
                *h = Some((gain, s.pos, kind));
            }
            stats.heard += 1;
        }
    }

    // Memory and awareness.
    let mut wakes: Vec<(Entity, WakeReason)> = damaged
        .into_iter()
        .map(|e| (e, WakeReason::Damaged))
        .collect();
    for (oi, o) in observers.iter_mut().enumerate() {
        let mut next = Vec::new();
        for (ti, t) in targets.iter().enumerate() {
            let old = o.memory.last_known(t.entity).copied();
            let s = sensed[oi][ti];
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
                // A target with no visibility (fully hidden by stance, light or cover) is not seen.
                Some((dist, point)) if t.visibility > 0.0 => {
                    let strength = t.visibility * (1.0 - 0.5 * dist / o.p.sight_m.max(1e-3));
                    r.meter =
                        (r.meter + o.p.rise_per_s * strength * o.p.awareness_scale * dt).min(1.0);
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
            // Combat holds until the meter falls back below Alerted, so a target ducking out of
            // sight for a moment does not end the fight.
            r.awareness = if r.awareness == Awareness::Combat && r.meter >= ALERTED {
                Awareness::Combat
            } else {
                level(r.meter)
            };
            if r.awareness >= Awareness::Alerted && before < Awareness::Alerted {
                wakes.push((o.entity, WakeReason::NewHostile));
            }
            if r.meter > 0.0 || r.confidence > 0.0 {
                next.push(r);
            }
        }
        o.memory.records = next;
    }
    for o in &observers {
        let combat = o
            .memory
            .records
            .iter()
            .any(|r| r.awareness == Awareness::Combat);
        if let Some(b) = world.get_mut::<Brain>(o.entity) {
            b.flags.set(BrainFlags::COMBAT, combat);
        }
        let _ = world.insert(o.entity, o.memory.clone());
    }
    if let Some(s) = world.resource_mut::<BrainScheduler>() {
        for (e, r) in wakes {
            s.wake(e, r);
        }
    }
    world.insert_resource(stats);
}
