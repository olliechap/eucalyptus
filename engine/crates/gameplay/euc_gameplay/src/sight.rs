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
///
/// Its field is private, so every blocker goes through the cap (VFX-25): the authority spawns
/// one with [`spawn_sight_blocker`] (`euc_gameplay_net::make_networked_smoke` for networked
/// smoke), and a client follows the authority's with [`follow_sight_blocker`]. A bare insert
/// does not compile:
///
/// ```compile_fail
/// # use euc_gameplay::{SightBlocker, SmokeSpawn};
/// fn bare(spawn: SmokeSpawn) -> SightBlocker {
///     SightBlocker { spawn }
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SightBlocker {
    spawn: SmokeSpawn,
}

impl Component for SightBlocker {}

impl SightBlocker {
    /// The spawn data that fixes this volume over its life.
    pub fn spawn(&self) -> &SmokeSpawn {
        &self.spawn
    }
}

/// Smoke spawns the authority refused, by reason: a resource [`spawn_sight_blocker`] keeps, so a
/// game or server can see when the cap binds in large modes. Each refusal is also logged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SightBlockerStats {
    /// Refused with [`GameplayError::TooManySightBlockers`].
    pub refused_full: u64,
    /// Refused with [`GameplayError::InvalidSmoke`].
    pub refused_invalid: u64,
    /// Refused with [`GameplayError::SmokeStartsInThePast`].
    pub refused_past: u64,
    /// Blockers a client followed while more than [`MAX_LIVE_SIGHT_BLOCKERS`] were live: only
    /// an authority that skips the cap causes it (the readers still count the first 64).
    pub followed_past_cap: u64,
}

impl euc_ecs::Resource for SightBlockerStats {}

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
/// - the spawn is not valid ([`GameplayError::InvalidSmoke`]),
/// - it starts before the world's sight tick ([`GameplayError::SmokeStartsInThePast`]): the cap
///   is checked at the sight tick, so a backdated start could leave a client drawing an earlier
///   tick with more than the cap started, or
/// - [`MAX_LIVE_SIGHT_BLOCKERS`] blockers are already live at the sight tick
///   ([`GameplayError::TooManySightBlockers`]).
///
/// A refused spawn adds nothing, is logged, and is counted in [`SightBlockerStats`]; the game
/// decides what a refused throw does (fizzle with feedback, or refund it). A blocker is live from
/// its spawn until its volume ends ([`SmokeSpawn::end_tick`]), including before it starts, not
/// until the game despawns its entity, so a slot frees on the tick its volume ends. One cap for
/// sight and drawing: VFX's smoke composite holds the same number, so every client draws exactly
/// the smoke that blocks sight.
pub fn spawn_sight_blocker(
    world: &mut World,
    entity: Entity,
    spawn: SmokeSpawn,
) -> Result<(), GameplayError> {
    let tick = sight_tick(world);
    let refused = if !spawn.is_valid() {
        Some(GameplayError::InvalidSmoke)
    } else if spawn.start_tick < tick {
        Some(GameplayError::SmokeStartsInThePast {
            start: spawn.start_tick,
            now: tick,
        })
    } else if live_sight_blockers(world, tick) >= MAX_LIVE_SIGHT_BLOCKERS {
        Some(GameplayError::TooManySightBlockers {
            max: MAX_LIVE_SIGHT_BLOCKERS,
        })
    } else {
        None
    };
    if let Some(error) = refused {
        let mut stats = world
            .resource::<SightBlockerStats>()
            .copied()
            .unwrap_or_default();
        match error {
            GameplayError::InvalidSmoke => stats.refused_invalid += 1,
            GameplayError::SmokeStartsInThePast { .. } => stats.refused_past += 1,
            _ => stats.refused_full += 1,
        }
        world.insert_resource(stats);
        tracing::warn!(?entity, %error, "sight blocker refused");
        return Err(error);
    }
    world
        .insert(entity, SightBlocker { spawn })
        .map_err(|_| GameplayError::NoEntity(entity))
}

/// A client's copy of a blocker the authority spawned (`euc_gameplay_net`'s follower): gives
/// `entity` a [`SightBlocker`] for `spawn` without the cap check, since the authority already
/// made it, and a client holding a relevant subset never holds more than the authority. Not for
/// an authority: spawn there with [`spawn_sight_blocker`]. Should more than
/// [`MAX_LIVE_SIGHT_BLOCKERS`] be live after it, that is counted in
/// [`SightBlockerStats::followed_past_cap`] and logged, and the readers count the first 64.
pub fn follow_sight_blocker(
    world: &mut World,
    entity: Entity,
    spawn: SmokeSpawn,
) -> Result<(), GameplayError> {
    world
        .insert(entity, SightBlocker { spawn })
        .map_err(|_| GameplayError::NoEntity(entity))?;
    let tick = sight_tick(world);
    let live = live_sight_blockers(world, tick);
    if live > MAX_LIVE_SIGHT_BLOCKERS {
        let mut stats = world
            .resource::<SightBlockerStats>()
            .copied()
            .unwrap_or_default();
        stats.followed_past_cap += 1;
        world.insert_resource(stats);
        tracing::warn!(
            ?entity,
            live,
            max = MAX_LIVE_SIGHT_BLOCKERS,
            "followed a sight blocker past the cap"
        );
    }
    Ok(())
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

/// A total order on spawn data alone: start tick, then centre, then every other field's bits.
/// Two spawns equal in it are the same smoke, so either may be kept.
fn order_key(s: &SmokeSpawn) -> (u64, [u64; 3], [u32; 8], u32, [u32; 3]) {
    let c = s.centre.0;
    let shape = match s.shape {
        SmokeShape::Sphere { radius } => [0, radius.to_bits(), 0, 0, 0, 0, 0, 0],
        SmokeShape::Box {
            half_extents: h,
            rotation: r,
        } => [
            1,
            h.x.to_bits(),
            h.y.to_bits(),
            h.z.to_bits(),
            r.x.to_bits(),
            r.y.to_bits(),
            r.z.to_bits(),
            r.w.to_bits(),
        ],
    };
    (
        s.start_tick,
        [c.x.to_bits(), c.y.to_bits(), c.z.to_bits()],
        shape,
        s.core_depth.to_bits(),
        [s.grow_ticks, s.hold_ticks, s.fade_ticks],
    )
}

/// The blockers that count at `tick`, by entity, each with whether it is within the cap: of
/// those live, the first [`MAX_LIVE_SIGHT_BLOCKERS`] by [`order_key`], an order from the spawn
/// data alone, so a server and its clients pick the same ones whatever their entity ids. The
/// authority never holds more than the cap ([`spawn_sight_blocker`]), so this binds only on a
/// client following an authority that skipped it.
fn counted(world: &World, tick: u64) -> Vec<(Entity, SightBlocker, bool)> {
    let all = blockers(world);
    let mut alive: Vec<(_, usize)> = all
        .iter()
        .enumerate()
        .filter(|(_, (_, b))| live(b, tick))
        .map(|(i, (_, b))| (order_key(&b.spawn), i))
        .collect();
    let mut within = vec![false; all.len()];
    if alive.len() > MAX_LIVE_SIGHT_BLOCKERS {
        alive.sort_unstable();
    }
    for &(_, i) in alive.iter().take(MAX_LIVE_SIGHT_BLOCKERS) {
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
