//! Projectiles and melee swings (GAME-09). Both go through `euc_physics` sweeps, the same code on
//! a client and a server: projectiles in one batched `sweep_projectiles` a tick, swings as a
//! sphere swept from the eye while the hit window is open.

use euc_animation::{AnimNotifies, AnimNotify};
use euc_ecs::{Component, Entity, Event, World};
use euc_gameplay::{resolve_hit, send_damage, DamageRequest, DamageSource, GameplayClock};
use euc_math::{Vec3, WorldPos};
use euc_physics::{PhysicsWorld, Projectile, QueryFilter, SweepHit};

use crate::{look_from_eye, Delivery, ShotHit, WeaponId, WeaponLibrary};

/// A projectile in flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileShot {
    pub weapon: Entity,
    pub owner: Entity,
    pub def: WeaponId,
    pub shot_seq: u32,
    pub position: WorldPos,
    pub velocity: Vec3,
    pub radius: f32,
    /// Gravity already scaled by the asset.
    pub gravity: Vec3,
    pub drag: f32,
    pub ticks_left: u32,
    /// Metres flown so far, for damage falloff.
    pub travelled: f32,
}

impl Component for ProjectileShot {}

/// Sent when a projectile or a swing hits something. Hitscan reports its hit on
/// [`crate::WeaponFired`] instead.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotImpact {
    pub weapon: Entity,
    pub owner: Entity,
    pub shot_seq: u32,
    pub hit: ShotHit,
    /// The damage target the hit resolved to, if any.
    pub target: Option<Entity>,
}

impl Event for ShotImpact {}

/// Sent when a projectile runs out of lifetime without hitting anything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileExpired {
    pub projectile: Entity,
    pub position: WorldPos,
}

impl Event for ProjectileExpired {}

/// The cue names a melee animation marks its hit window with.
pub const MELEE_OPEN: &str = "melee.open";
pub const MELEE_CLOSE: &str = "melee.close";

/// A swing in progress.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swing {
    pub shot_seq: u32,
    pub ticks: u32,
    pub open: bool,
    /// Damage targets this swing has hit; each is hit once.
    pub hit: [Option<Entity>; 4],
}

/// Which shot of which weapon.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShotRef {
    pub weapon: Entity,
    pub owner: Entity,
    pub def: WeaponId,
    pub shot_seq: u32,
}

/// Spawns the projectile for `shot`.
pub(crate) fn spawn_projectile(
    world: &mut World,
    shot: ShotRef,
    origin: WorldPos,
    dir: Vec3,
    library: &WeaponLibrary,
) {
    let ShotRef {
        weapon,
        owner,
        def,
        shot_seq,
    } = shot;
    let Some(Delivery::Projectile {
        speed_mps,
        gravity_scale,
        drag,
        radius_m,
        lifetime_s,
    }) = library.get(def).map(|d| d.delivery)
    else {
        return;
    };
    let clock = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default();
    let gravity = world
        .resource::<PhysicsWorld>()
        .map_or(Vec3::new(0.0, -9.81, 0.0), |p| p.desc().gravity);
    let shot = ProjectileShot {
        weapon,
        owner,
        def,
        shot_seq,
        position: origin,
        velocity: dir * speed_mps,
        radius: radius_m,
        gravity: gravity * gravity_scale,
        drag,
        ticks_left: clock.ticks_for(lifetime_s).max(1),
        travelled: 0.0,
    };
    let e = world.spawn();
    let _ = world.insert(e, shot);
}

/// One tick of flight: the new velocity after gravity and drag, and the displacement. With no
/// drag the displacement is exact for constant gravity.
pub fn step_ballistic(velocity: Vec3, gravity: Vec3, drag: f32, dt: f32) -> (Vec3, Vec3) {
    let next = (velocity + gravity * dt) * (1.0 / (1.0 + drag * dt));
    (next, (velocity + next) * (0.5 * dt))
}

/// Whether a hit on `entity` is the shooter itself or one of its hit zones.
fn is_owner(world: &World, owner: Entity, entity: Option<Entity>) -> bool {
    matches!(entity, Some(e) if e == owner || resolve_hit(world, e).is_some_and(|(o, _)| o == owner))
}

/// Sweeps one shape, skipping the shooter and `skip` targets, re-sweeping with each skipped body
/// excluded while the filter has room.
fn sweep_skipping(
    world: &World,
    owner: Entity,
    p: &Projectile,
    skip: &[Option<Entity>],
) -> Option<SweepHit> {
    let physics = world.resource::<PhysicsWorld>()?;
    let mut filter = QueryFilter::default();
    if let Some(body) = physics.body_of(owner) {
        filter = filter.exclude_body(body);
    }
    let query = physics.query();
    for _ in 0..4 {
        let hit = query.sweep_projectile(p, &filter)?;
        let target = hit
            .entity
            .and_then(|e| resolve_hit(world, e))
            .map(|(t, _)| t);
        let skipped =
            is_owner(world, owner, hit.entity) || target.is_some_and(|t| skip.contains(&Some(t)));
        if !skipped {
            return Some(hit);
        }
        if filter.exclude.iter().all(Option::is_some) {
            return None;
        }
        filter = filter.exclude_body(hit.body);
    }
    None
}

fn shot_hit(hit: &SweepHit) -> ShotHit {
    ShotHit {
        position: hit.position,
        normal: hit.normal,
        distance: hit.distance,
        entity: hit.entity,
        material: hit.material,
    }
}

/// Damages what `hit` resolves to and reports the impact. Returns the target.
fn impact(
    world: &mut World,
    library: &WeaponLibrary,
    shot: ShotRef,
    hit: &SweepHit,
    dir: Vec3,
    distance: f32,
) -> Option<Entity> {
    let ShotRef {
        weapon,
        owner,
        def,
        shot_seq,
    } = shot;
    let resolved = hit.entity.and_then(|e| resolve_hit(world, e));
    if let (Some((target, zone)), Some(d), Some(damage_type)) =
        (resolved, library.get(def), library.damage_type(def))
    {
        send_damage(
            world,
            DamageRequest {
                instigator: Some(owner),
                target,
                amount: d.damage.base * d.damage.falloff_at(distance),
                damage_type,
                hit_zone: zone,
                impulse: dir.normalize_or_zero() * d.damage.impulse,
                source: DamageSource::Weapon { shot_seq },
            },
        );
    }
    let target = resolved.map(|(t, _)| t);
    world.send_event(ShotImpact {
        weapon,
        owner,
        shot_seq,
        hit: shot_hit(hit),
        target,
    });
    target
}

/// One tick of every projectile in flight, in entity order: all of them in one batched sweep.
pub fn run_projectiles(world: &mut World, library: &WeaponLibrary) {
    let dt = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default()
        .tick_dt;
    let mut shots: Vec<(Entity, ProjectileShot)> = world
        .query::<Entity>()
        .iter(world)
        .filter_map(|e| world.get::<ProjectileShot>(e).map(|s| (e, *s)))
        .collect();
    if shots.is_empty() {
        return;
    }
    shots.sort_by_key(|(e, _)| e.to_bits());
    let mut batch = Vec::with_capacity(shots.len());
    let mut next = Vec::with_capacity(shots.len());
    for (_, s) in &shots {
        let (v, d) = step_ballistic(s.velocity, s.gravity, s.drag, dt);
        next.push((v, d));
        batch.push(Projectile {
            from: s.position,
            velocity: d * (1.0 / dt),
            radius: s.radius,
            dt,
        });
    }
    let mut hits = Vec::new();
    match world.resource::<PhysicsWorld>() {
        Some(physics) => {
            physics
                .query()
                .sweep_projectiles(&batch, &QueryFilter::default(), &mut hits)
        }
        None => hits.resize(batch.len(), None),
    }
    for (i, (entity, mut s)) in shots.into_iter().enumerate() {
        let (v, d) = next[i];
        // The shared filter cannot exclude each shooter, so a hit on the shooter is swept again
        // on its own without it.
        let hit = match hits[i] {
            Some(h) if is_owner(world, s.owner, h.entity) => {
                sweep_skipping(world, s.owner, &batch[i], &[])
            }
            h => h,
        };
        if let Some(hit) = hit {
            let distance = s.travelled + hit.distance;
            let shot = ShotRef {
                weapon: s.weapon,
                owner: s.owner,
                def: s.def,
                shot_seq: s.shot_seq,
            };
            impact(world, library, shot, &hit, d, distance);
            let _ = world.despawn(entity);
            continue;
        }
        s.position = s.position.offset(d);
        s.velocity = v;
        s.travelled += d.length();
        s.ticks_left -= 1;
        if s.ticks_left == 0 {
            world.send_event(ProjectileExpired {
                projectile: entity,
                position: s.position,
            });
            let _ = world.despawn(entity);
        } else {
            let _ = world.insert(entity, s);
        }
    }
}

/// One tick of a swing: updates its window and, while open, sweeps from the eye. Returns `None`
/// when the swing is over.
pub(crate) fn run_swing(
    world: &mut World,
    library: &WeaponLibrary,
    def: WeaponId,
    weapon: Entity,
    owner: Entity,
    mut swing: Swing,
) -> Option<Swing> {
    let Some(Delivery::Melee {
        reach_m,
        radius_m,
        swing_secs,
        window_s: (open_s, close_s),
    }) = library.get(def).map(|d| d.delivery)
    else {
        return None;
    };
    let dt = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default()
        .tick_dt;
    let elapsed = swing.ticks as f32 * dt;
    match world.get::<AnimNotifies>(owner) {
        Some(notifies) => {
            let (open, close) = (
                AnimNotify::cue_id(MELEE_OPEN),
                AnimNotify::cue_id(MELEE_CLOSE),
            );
            for n in &notifies.0 {
                match *n {
                    AnimNotify::Generic { id } if id == open => swing.open = true,
                    AnimNotify::Generic { id } if id == close => swing.open = false,
                    _ => {}
                }
            }
        }
        None => swing.open = elapsed + 1e-4 >= open_s && elapsed + 1e-4 < close_s,
    }
    if swing.open && swing.hit.iter().any(Option::is_none) {
        if let Some((eye, dir)) = look_from_eye(world, owner) {
            let p = Projectile {
                from: eye,
                velocity: dir * reach_m,
                radius: radius_m,
                dt: 1.0,
            };
            if let Some(hit) = sweep_skipping(world, owner, &p, &swing.hit) {
                let shot = ShotRef {
                    weapon,
                    owner,
                    def,
                    shot_seq: swing.shot_seq,
                };
                let target = impact(world, library, shot, &hit, dir, hit.distance);
                if let (Some(t), Some(slot)) = (target, swing.hit.iter_mut().find(|s| s.is_none()))
                {
                    *slot = Some(t);
                }
            }
        }
    }
    swing.ticks += 1;
    (swing.ticks as f32 * dt + 1e-4 < swing_secs).then_some(swing)
}
