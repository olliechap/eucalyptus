//! Sight-blocking volumes (GAME-32): the gameplay authority VFX-11's competitive smoke draws
//! (VFX-D6). A [`SightBlocker`] holds the spawn data of a smoke volume, and [`smoke_volume`]
//! turns it and a tick into the `euc_math::SightVolume` of that tick. The server and every client
//! run that one function on the same replicated spawn data, so a client's volume at a tick is the
//! server's bit for bit without its size ever being sent.
//!
//! `gameplay.sight_blockers` writes the tick's volumes into `euc_behavior`'s
//! [`SightBlockers`](euc_behavior::SightBlockers) before `ai.perceive`, so bots' perception and
//! the EQS line-of-sight test see through smoke only below the blocking depth. Server line of
//! sight asks [`sight_blocked`]. A segment is blocked when the volumes' summed optical depth τ
//! reaches the depth whose opacity, 1 − exp(−τ), is [`SightBlocking::opacity`]: the opacity VFX
//! draws at `vfx.competitive_smoke_floor` 1.

use euc_behavior::SightBlockers;
use euc_ecs::{Component, Entity, World};
use euc_math::{Quat, SightShape, SightVolume, Vec3, WorldPos, MAX_LIVE_SIGHT_BLOCKERS};

use crate::GameplayError;
use euc_physics::PhysicsWorld;

/// The world system that writes the tick's sight-blocking volumes for perception.
pub const SIGHT_BLOCKERS: &str = "gameplay.sight_blockers";

/// A smoke volume's shape at full size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SmokeShape {
    Sphere { radius: f32 },
    Box { half_extents: Vec3, rotation: Quat },
}

/// Everything that fixes a smoke volume over its life: replicated once, never its size.
///
/// Over its life a volume:
/// - grows from nothing to full size, linearly over `grow_ticks`, at full density;
/// - holds at full size for `hold_ticks`;
/// - thins to nothing, linearly over `fade_ticks`, at full size.
///
/// It exists from `start_tick` for `grow_ticks + hold_ticks + fade_ticks` ticks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmokeSpawn {
    pub centre: WorldPos,
    pub shape: SmokeShape,
    /// Optical depth along the core line at full size and density (`SightVolume::core_depth`).
    pub core_depth: f32,
    pub start_tick: u64,
    pub grow_ticks: u32,
    pub hold_ticks: u32,
    pub fade_ticks: u32,
}

impl SmokeSpawn {
    /// Whether the volume at full size and density passes [`SightVolume::is_valid`]. A spawn
    /// that does not blocks nothing and draws nothing (GAME-47).
    pub fn is_valid(&self) -> bool {
        let shape = match self.shape {
            SmokeShape::Sphere { radius } => SightShape::Sphere { radius },
            SmokeShape::Box {
                half_extents,
                rotation,
            } => SightShape::Box {
                half_extents,
                rotation,
            },
        };
        SightVolume {
            centre: self.centre,
            shape,
            core_depth: self.core_depth,
        }
        .is_valid()
    }

    /// One past the last tick the volume exists.
    pub fn end_tick(&self) -> u64 {
        self.start_tick
            + u64::from(self.grow_ticks)
            + u64::from(self.hold_ticks)
            + u64::from(self.fade_ticks)
    }
}

/// A sight-blocking volume on an entity: smoke from a grenade, a launcher or a level's vent.
/// Spawn it on the authority; a networked game replicates the spawn data (`euc_gameplay_net`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SightBlocker {
    pub spawn: SmokeSpawn,
}

impl Component for SightBlocker {}

/// The volume of `spawn` at `tick`, or `None` before it starts, from its end, and for a spawn
/// that fails [`SmokeSpawn::is_valid`]. Only + − × ÷ on `f32`, so the bits are the same on every
/// target and every side.
pub fn smoke_volume(spawn: &SmokeSpawn, tick: u64) -> Option<SightVolume> {
    if tick < spawn.start_tick || tick >= spawn.end_tick() || !spawn.is_valid() {
        return None;
    }
    let age = tick - spawn.start_tick;
    let grow = u64::from(spawn.grow_ticks);
    let hold = u64::from(spawn.hold_ticks);
    let (scale, density) = if age < grow {
        // The first tick already shows smoke: it reaches full size on its last growing tick.
        ((age + 1) as f32 / grow as f32, 1.0)
    } else if age < grow + hold {
        (1.0, 1.0)
    } else {
        let left = spawn.end_tick() - tick;
        (1.0, left as f32 / spawn.fade_ticks as f32)
    };
    let shape = match spawn.shape {
        SmokeShape::Sphere { radius } => SightShape::Sphere {
            radius: radius * scale,
        },
        SmokeShape::Box {
            half_extents,
            rotation,
        } => SightShape::Box {
            half_extents: half_extents * scale,
            rotation,
        },
    };
    // Optical depth along the core line scales with its length while the density holds.
    Some(SightVolume {
        centre: spawn.centre,
        shape,
        core_depth: spawn.core_depth * scale * density,
    })
}

/// Where sight-blocking volumes stop sight: a resource; the default without one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SightBlocking {
    /// `gameplay.sight_block_opacity`: the opacity at or above which a sight line is blocked.
    pub opacity: f32,
}

impl Default for SightBlocking {
    fn default() -> Self {
        Self { opacity: 0.9 }
    }
}

impl euc_ecs::Resource for SightBlocking {}

impl SightBlocking {
    /// Reads `gameplay.sight_block_opacity` (0.05 to 0.999); the default for anything else.
    pub fn from_resolved(values: &euc_reflect::settings::Resolved) -> Self {
        let opacity = values
            .get("gameplay.sight_block_opacity")
            .and_then(euc_reflect::settings::SettingValue::as_f64)
            .filter(|v| (0.05..=0.999).contains(v))
            .map_or(Self::default().opacity, |v| v as f32);
        Self { opacity }
    }

    /// The optical depth whose opacity is [`Self::opacity`]: −ln(1 − opacity), through
    /// `euc_math::det::ln` so a replay on another platform keeps its boundary ticks in strict
    /// mode. An opacity at or above 1 never blocks (infinite depth); at or below 0 blocks
    /// nothing.
    pub fn blocking_depth(&self) -> f32 {
        if self.opacity.is_nan() || self.opacity <= 0.0 {
            return f32::INFINITY;
        }
        -euc_math::det::ln(1.0 - self.opacity.min(1.0))
    }
}

/// The tick sight-blocking volumes are read at: the physics tick, as gameplay stamps its noises.
/// A client draws smoke at it too (`euc_client`'s `gameplay-vfx` feature, GAME-44).
pub fn sight_tick(world: &World) -> u64 {
    world
        .resource::<PhysicsWorld>()
        .map_or(0, PhysicsWorld::tick)
}

/// Spawns smoke on the authority (VFX-25): gives `entity` a [`SightBlocker`] for `spawn`, unless
/// the spawn is not valid ([`GameplayError::InvalidSmoke`]) or
/// [`MAX_LIVE_SIGHT_BLOCKERS`] blockers are already live at the world's sight tick
/// ([`GameplayError::TooManySightBlockers`]); a refused spawn adds nothing. A blocker is live from
/// its spawn until its volume ends ([`SmokeSpawn::end_tick`]), not until the game despawns its
/// entity, so a slot frees on the tick its volume ends. One cap for sight and drawing: VFX's
/// smoke composite holds the same number, so every client draws exactly the smoke that blocks
/// sight. Spawning past it with a bare `insert` is not refused here, but readers count only the
/// first [`MAX_LIVE_SIGHT_BLOCKERS`] ([`sight_blockers_at`], [`smoke_volumes_at`]).
pub fn spawn_sight_blocker(
    world: &mut World,
    entity: Entity,
    spawn: SmokeSpawn,
) -> Result<(), GameplayError> {
    if !spawn.is_valid() {
        return Err(GameplayError::InvalidSmoke);
    }
    let tick = sight_tick(world);
    if live_sight_blockers(world, tick) >= MAX_LIVE_SIGHT_BLOCKERS {
        return Err(GameplayError::TooManySightBlockers {
            max: MAX_LIVE_SIGHT_BLOCKERS,
        });
    }
    world
        .insert(entity, SightBlocker { spawn })
        .map_err(|_| GameplayError::NoEntity(entity))
}

/// How many [`SightBlocker`]s are live at `tick`: spawned and whose volume has not ended,
/// including one that starts later.
pub fn live_sight_blockers(world: &World, tick: u64) -> usize {
    blockers(world)
        .iter()
        .filter(|(_, b)| live(b, tick))
        .count()
}

fn live(b: &SightBlocker, tick: u64) -> bool {
    b.spawn.is_valid() && tick < b.spawn.end_tick()
}

/// Every [`SightBlocker`], by entity.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later, and a typed
// query needs `&mut World`.
#[allow(deprecated)]
fn blockers(world: &World) -> Vec<(Entity, SightBlocker)> {
    let mut blockers: Vec<(Entity, SightBlocker)> = world
        .entities_with::<SightBlocker>()
        .into_iter()
        .filter_map(|e| Some((e, *world.get::<SightBlocker>(e)?)))
        .collect();
    blockers.sort_unstable_by_key(|(e, _)| e.to_bits());
    blockers
}

/// The blockers that count at `tick`, by entity, each with whether it is within the cap: of
/// those live, the first [`MAX_LIVE_SIGHT_BLOCKERS`] by start tick and then centre, an order
/// from the spawn data alone, so a server and its clients pick the same ones whatever their
/// entity ids. Only a world filled past the cap with bare inserts leaves any out.
fn counted(world: &World, tick: u64) -> Vec<(Entity, SightBlocker, bool)> {
    let all = blockers(world);
    let mut alive: Vec<(u64, [u64; 3], usize)> = all
        .iter()
        .enumerate()
        .filter(|(_, (_, b))| live(b, tick))
        .map(|(i, (_, b))| {
            let c = b.spawn.centre.0;
            (
                b.spawn.start_tick,
                [c.x.to_bits(), c.y.to_bits(), c.z.to_bits()],
                i,
            )
        })
        .collect();
    let mut within = vec![false; all.len()];
    if alive.len() > MAX_LIVE_SIGHT_BLOCKERS {
        alive.sort_unstable();
    }
    for &(_, _, i) in alive.iter().take(MAX_LIVE_SIGHT_BLOCKERS) {
        within[i] = true;
    }
    all.into_iter()
        .zip(within)
        .map(|((e, b), w)| (e, b, w))
        .collect()
}

/// Every [`SightBlocker`]'s volume at `tick`, by entity, with the world's blocking depth. Only
/// the blockers within the cap count ([`spawn_sight_blocker`]).
pub fn sight_blockers_at(world: &World, tick: u64) -> SightBlockers {
    SightBlockers {
        volumes: counted(world, tick)
            .iter()
            .filter(|(_, _, within)| *within)
            .filter_map(|(_, b, _)| smoke_volume(&b.spawn, tick))
            .collect(),
        blocking_depth: world
            .resource::<SightBlocking>()
            .copied()
            .unwrap_or_default()
            .blocking_depth(),
    }
}

/// Server line of sight through smoke: whether this tick's sight-blocking volumes block
/// `from` → `to`. Colliders are the caller's ray; this answers only for smoke.
pub fn sight_blocked(world: &World, from: WorldPos, to: WorldPos) -> bool {
    sight_blockers_at(world, sight_tick(world)).blocks(from, to)
}

/// `gameplay.sight_blockers`: this tick's volumes into `euc_behavior::SightBlockers`.
pub(crate) fn sight_blockers(world: &mut World) {
    let blockers = sight_blockers_at(world, sight_tick(world));
    world.insert_resource(blockers);
}

/// Every [`SightBlocker`]'s entity and volume at `tick`, by entity, for a client to draw: a
/// client sets each one as the occluder of the `Occluding` `euc_vfx::Emitter` on that entity
/// every frame (VFX-11). A volume not started, finished, or past the cap is given empty (depth
/// 0), so it draws nothing; the client ends a finished one's effect, which frees its occluding
/// slot (VFX-25). Gameplay is shared by servers and clients and cannot name VFX, which is client
/// only, so the client makes that call.
pub fn smoke_volumes_at(world: &World, tick: u64) -> Vec<(Entity, SightVolume)> {
    counted(world, tick)
        .into_iter()
        .map(|(e, b, within)| {
            let volume = within
                .then(|| smoke_volume(&b.spawn, tick))
                .flatten()
                .unwrap_or(SightVolume {
                    centre: b.spawn.centre,
                    shape: SightShape::Sphere { radius: 0.0 },
                    core_depth: 0.0,
                });
            (e, volume)
        })
        .collect()
}
