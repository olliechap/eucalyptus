//! Projectiles and melee swings (GAME-09). Both go through `euc_physics` sweeps, the same code on
//! a client and a server: projectiles in one batched `sweep_projectiles` a tick, swings as a
//! sphere swept from the eye while the hit window is open.

use euc_animation::{AnimNotifies, AnimNotify};
use euc_ecs::{Component, Entity, Event, World};
use euc_gameplay::{resolve_hit, send_damage, DamageRequest, DamageSource, GameplayClock};
use euc_math::{Vec3, WorldPos};
use euc_physics::{PhysicsWorld, Projectile, QueryFilter, SceneQuery, SimJobs, SweepHit};

use crate::{look_from_eye, Delivery, DrawnBodies, ShotHit, WeaponId, WeaponLibrary};

/// A projectile in flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileShot {
    pub weapon: Entity,
    pub owner: Entity,
    pub def: WeaponId,
    pub shot_seq: u32,
    /// Which pellet of its shot, 0 for a one-pellet weapon.
    pub pellet: u8,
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
    /// The damage target the hit resolved to, if any. `None` when the server's cover rule
    /// refused the hit (NETC-07).
    pub target: Option<Entity>,
}

impl Event for ShotImpact {}

/// Sent when a projectile runs out of lifetime without hitting anything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileExpired {
    pub projectile: Entity,
    pub position: WorldPos,
    /// The weapon and shot it was fired by, as on [`ShotImpact`].
    pub weapon: Entity,
    pub shot_seq: u32,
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

/// Spawns the projectile for pellet `pellet` of `shot`.
pub(crate) fn spawn_projectile(
    world: &mut World,
    shot: ShotRef,
    pellet: u8,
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
    if let Some(shot) = projectile_shot(
        world,
        (weapon, owner),
        def,
        (shot_seq, pellet),
        (origin, dir),
        library,
    ) {
        let e = world.spawn();
        let _ = world.insert(e, shot);
    }
}

/// The projectile pellet `pellet` of shot `shot_seq` of the projectile weapon `weapon` (of def
/// `def`, carried by `owner`) launches along `line` (origin, direction): `None` for a def that
/// is not a projectile weapon. The origin is the shooter's eye (`pellet_line_in`), never a
/// muzzle, so the first sweep starts inside the pawn and a barrel through a thin wall gives no
/// spawn point past it (ACHT-20). A networked weapon spawns it under a prediction key (GAME-39).
pub fn projectile_shot(
    world: &World,
    (weapon, owner): (Entity, Entity),
    def: WeaponId,
    (shot_seq, pellet): (u32, u8),
    (origin, dir): (WorldPos, Vec3),
    library: &WeaponLibrary,
) -> Option<ProjectileShot> {
    let Some(Delivery::Projectile {
        speed_mps,
        gravity_scale,
        drag,
        radius_m,
        lifetime_s,
    }) = library.get(def).map(|d| d.delivery)
    else {
        return None;
    };
    let clock = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default();
    let gravity = world
        .resource::<PhysicsWorld>()
        .map_or(Vec3::new(0.0, -9.81, 0.0), |p| p.desc().gravity);
    Some(ProjectileShot {
        weapon,
        owner,
        def,
        shot_seq,
        pellet,
        position: origin,
        velocity: dir * speed_mps,
        radius: radius_m,
        gravity: gravity * gravity_scale,
        drag,
        ticks_left: clock.ticks_for(lifetime_s).max(1),
        travelled: 0.0,
    })
}

/// The ticks a projectile of `def` lives: what [`projectile_shot`] gives it.
pub fn projectile_life(world: &World, def: WeaponId, library: &WeaponLibrary) -> Option<u32> {
    let Some(Delivery::Projectile { lifetime_s, .. }) = library.get(def).map(|d| d.delivery) else {
        return None;
    };
    let clock = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default();
    Some(clock.ticks_for(lifetime_s).max(1))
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
    sweep_skipping_in(
        world,
        &physics.query(),
        QueryFilter::default(),
        owner,
        p,
        |hit| {
            let target = hit
                .entity
                .and_then(|e| resolve_hit(world, e))
                .map(|(t, _)| t);
            target.is_some_and(|t| skip.contains(&Some(t)))
        },
    )
}

/// The first hit of `p` in `query` under `filter` that is neither the shooter's nor `skip`ped,
/// re-sweeping with each skipped body excluded while the filter has room (four bodies; a sweep
/// through more reports nothing).
fn sweep_skipping_in(
    world: &World,
    query: &SceneQuery,
    mut filter: QueryFilter,
    owner: Entity,
    p: &Projectile,
    skip: impl Fn(&SweepHit) -> bool,
) -> Option<SweepHit> {
    if let Some(body) = world
        .resource::<PhysicsWorld>()
        .and_then(|physics| physics.body_of(owner))
    {
        filter = filter.exclude_body(body);
    }
    for _ in 0..4 {
        let hit = query.sweep_projectile(p, &filter)?;
        if !(is_owner(world, owner, hit.entity) || skip(&hit)) {
            return Some(hit);
        }
        if filter.exclude.iter().all(Option::is_some) {
            return None;
        }
        filter = filter.exclude_body(hit.body);
    }
    None
}

/// Where a projectile's shooter saw the world while it flies (NETC-07).
#[derive(Clone, Copy)]
pub enum ProjectileSight<'a> {
    /// The live world.
    Live,
    /// A server sweeping a client's projectile: the live world without the colliders a rewound
    /// view replaces (`QueryFilter::skip_rewound`), and this view, rewound to what the shooter
    /// saw, for them. The nearer hit wins: each hit-relevant mover is in one of the two.
    Rewound(&'a SceneQuery),
    /// A client predicting its own projectile: bodies it draws away from their simulated pose
    /// are hit where they are drawn, as [`crate::trace_hitscan_drawn_in`] does for hitscan.
    Drawn(&'a DrawnBodies),
}

/// The first hit of `p`, fired by `owner`, as `sight` sees the world.
fn sweep_seen(
    world: &World,
    owner: Entity,
    p: &Projectile,
    sight: ProjectileSight<'_>,
) -> Option<SweepHit> {
    let physics = world.resource::<PhysicsWorld>()?;
    let nearer = |a: Option<SweepHit>, b: Option<SweepHit>| match (a, b) {
        (Some(a), Some(b)) => Some(if b.distance < a.distance { b } else { a }),
        (a, b) => a.or(b),
    };
    match sight {
        ProjectileSight::Live => sweep_skipping(world, owner, p, &[]),
        ProjectileSight::Rewound(view) => {
            let live = sweep_skipping_in(
                world,
                &physics.query(),
                QueryFilter::default().skip_rewound(),
                owner,
                p,
                |_| false,
            );
            let past = sweep_skipping_in(world, view, QueryFilter::default(), owner, p, |_| false);
            nearer(live, past)
        }
        ProjectileSight::Drawn(drawn) => {
            let moved = &drawn.moved;
            let query = physics.query();
            let mut best =
                sweep_skipping_in(world, &query, QueryFilter::default(), owner, p, |h| {
                    moved.iter().any(|(b, _, _)| *b == h.body)
                });
            for (body, sim, at) in moved {
                // The sweep in the body's simulated frame, as `trace_in` moves a ray.
                let back = |v: Vec3| sim.rotation.rotate(at.rotation.inverse().rotate(v));
                let alone = Projectile {
                    from: sim.position.offset(back(p.from.relative_to(at.position))),
                    velocity: back(p.velocity),
                    ..*p
                };
                let filter = QueryFilter::default().only_body(*body);
                if let Some(h) = query.sweep_projectile(&alone, &filter)
                    && best.as_ref().is_none_or(|b| h.distance < b.distance)
                {
                    let ahead = |v: Vec3| at.rotation.rotate(sim.rotation.inverse().rotate(v));
                    best = Some(SweepHit {
                        position: at
                            .position
                            .offset(ahead(h.position.relative_to(sim.position))),
                        normal: ahead(h.normal),
                        ..h
                    });
                }
            }
            best
        }
    }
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

/// What a reported impact does to what it hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImpactAuthority {
    /// Damages what the hit resolves to, and names it on the `ShotImpact`.
    Damage,
    /// A client's cosmetic impact: names the target and damages nothing (GAME-39).
    Cosmetic,
    /// The server's cover rule refused the hit (NETC-07): nothing is damaged and the
    /// `ShotImpact` names no target.
    Refused,
}

/// Damages what `hit` resolves to (with [`ImpactAuthority::Damage`]) and reports the impact.
/// Returns the target the impact names.
fn impact(
    world: &mut World,
    library: &WeaponLibrary,
    shot: ShotRef,
    hit: &SweepHit,
    (dir, distance): (Vec3, f32),
    authority: ImpactAuthority,
) -> Option<Entity> {
    let ShotRef {
        weapon,
        owner,
        def,
        shot_seq,
    } = shot;
    let resolved = hit
        .entity
        .filter(|_| authority != ImpactAuthority::Refused)
        .and_then(|e| resolve_hit(world, e));
    if authority == ImpactAuthority::Damage
        && let (Some((target, zone)), Some(d), Some(damage_type)) =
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

/// What one tick did to a projectile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProjectileFate {
    /// Still flying: its state after the tick.
    Flying(ProjectileShot),
    /// It hit something, along `dir`, `distance` metres from where it was launched.
    Hit {
        hit: SweepHit,
        dir: Vec3,
        distance: f32,
    },
    /// Its lifetime ran out at `position`.
    Expired { position: WorldPos },
}

/// One tick of flight for `shots`, in their order, in one batched sweep; `fates` gets each one's
/// fate, in the same order. It changes nothing in the world: [`run_projectiles`] and the
/// networked projectile step (GAME-39) carry the fates out.
pub fn fly_projectiles(
    world: &World,
    dt: f32,
    shots: &[(Entity, ProjectileShot)],
    fates: &mut Vec<ProjectileFate>,
) {
    fly_projectiles_seen(world, dt, shots, &[], fates);
}

/// [`fly_projectiles`] with each shot swept as its shooter saw the world (NETC-07): `sights[i]`
/// for `shots[i]`, live where `sights` is shorter. Live shots share the batched sweep; the
/// others are swept one by one.
pub fn fly_projectiles_seen(
    world: &World,
    dt: f32,
    shots: &[(Entity, ProjectileShot)],
    sights: &[ProjectileSight<'_>],
    fates: &mut Vec<ProjectileFate>,
) {
    fates.clear();
    if shots.is_empty() {
        return;
    }
    let mut batch = Vec::with_capacity(shots.len());
    let mut next = Vec::with_capacity(shots.len());
    for (_, s) in shots {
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
    // The batch runs on the simulation's jobs when it has workers (PHYS-36); each result is its
    // own sweep's, so the fates are the same at any worker count. Inline jobs take the serial
    // batch, which allocates nothing beyond `hits`.
    match (
        world.resource::<PhysicsWorld>(),
        world.resource::<SimJobs>(),
    ) {
        (Some(physics), Some(jobs)) if jobs.0.worker_count() > 0 => physics
            .query()
            .sweep_projectiles_on(&jobs.0, &batch, &QueryFilter::default(), &mut hits),
        (Some(physics), _) => {
            physics
                .query()
                .sweep_projectiles(&batch, &QueryFilter::default(), &mut hits)
        }
        (None, _) => hits.resize(batch.len(), None),
    }
    for (i, (_, s)) in shots.iter().enumerate() {
        let mut s = *s;
        let (v, d) = next[i];
        // The shared filter cannot exclude each shooter, so a hit on the shooter is swept again
        // on its own without it.
        let hit = match (sights.get(i).copied(), hits[i]) {
            (Some(sight @ (ProjectileSight::Rewound(_) | ProjectileSight::Drawn(_))), _) => {
                sweep_seen(world, s.owner, &batch[i], sight)
            }
            (_, Some(h)) if is_owner(world, s.owner, h.entity) => {
                sweep_skipping(world, s.owner, &batch[i], &[])
            }
            (_, h) => h,
        };
        if let Some(hit) = hit {
            fates.push(ProjectileFate::Hit {
                hit,
                dir: d,
                distance: s.travelled + hit.distance,
            });
            continue;
        }
        s.position = s.position.offset(d);
        s.velocity = v;
        s.travelled += d.length();
        s.ticks_left = s.ticks_left.saturating_sub(1);
        fates.push(if s.ticks_left == 0 {
            ProjectileFate::Expired {
                position: s.position,
            }
        } else {
            ProjectileFate::Flying(s)
        });
    }
}

/// Reports `shot`'s hit with a `ShotImpact`, and with [`ImpactAuthority::Damage`] damages what
/// it hit. Returns the target the impact names. A client predicting a networked projectile
/// reports its hit as [`ImpactAuthority::Cosmetic`] (GAME-39); a hit the server's cover rule
/// refused is [`ImpactAuthority::Refused`] (NETC-07).
pub fn projectile_impact(
    world: &mut World,
    library: &WeaponLibrary,
    shot: &ProjectileShot,
    (hit, dir, distance): (&SweepHit, Vec3, f32),
    authority: ImpactAuthority,
) -> Option<Entity> {
    let r = ShotRef {
        weapon: shot.weapon,
        owner: shot.owner,
        def: shot.def,
        shot_seq: shot.shot_seq,
    };
    impact(world, library, r, hit, (dir, distance), authority)
}

/// One tick of every projectile in flight, in entity order: all of them in one batched sweep. A
/// projectile with [`ExternalStep`](euc_gameplay::ExternalStep) flies elsewhere (a networked
/// one, GAME-39) and is skipped.
pub fn run_projectiles(world: &mut World, library: &WeaponLibrary) {
    let dt = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default()
        .tick_dt;
    let mut shots: Vec<(Entity, ProjectileShot)> = world
        .query::<Entity>()
        .iter(world)
        .filter(|e| world.get::<euc_gameplay::ExternalStep>(*e).is_none())
        .filter_map(|e| world.get::<ProjectileShot>(e).map(|s| (e, *s)))
        .collect();
    if shots.is_empty() {
        return;
    }
    shots.sort_by_key(|(e, _)| e.to_bits());
    let mut fates = Vec::with_capacity(shots.len());
    fly_projectiles(world, dt, &shots, &mut fates);
    for ((entity, s), fate) in shots.into_iter().zip(fates) {
        match fate {
            ProjectileFate::Flying(s) => {
                let _ = world.insert(entity, s);
            }
            ProjectileFate::Hit { hit, dir, distance } => {
                projectile_impact(
                    world,
                    library,
                    &s,
                    (&hit, dir, distance),
                    ImpactAuthority::Damage,
                );
                let _ = world.despawn(entity);
            }
            ProjectileFate::Expired { position } => {
                world.send_event(ProjectileExpired {
                    projectile: entity,
                    position,
                    weapon: s.weapon,
                    shot_seq: s.shot_seq,
                });
                let _ = world.despawn(entity);
            }
        }
    }
}

/// One tick of a swing: updates its window and, while open and with `sweep`, sweeps from the eye
/// with authority. Returns `None` when the swing is over. A client predicting a networked swing
/// runs it without `sweep`: its hits come from the server (GAME-39).
pub fn run_swing(
    world: &mut World,
    library: &WeaponLibrary,
    (def, weapon, owner): (WeaponId, Entity, Entity),
    mut swing: Swing,
    sweep: bool,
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
    if sweep
        && swing.open
        && swing.hit.iter().any(Option::is_none)
        && let Some((eye, dir)) = look_from_eye(world, owner)
    {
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
            let target = impact(
                world,
                library,
                shot,
                &hit,
                (dir, hit.distance),
                ImpactAuthority::Damage,
            );
            if let (Some(t), Some(slot)) = (target, swing.hit.iter_mut().find(|s| s.is_none())) {
                *slot = Some(t);
            }
        }
    }
    swing.ticks += 1;
    (swing.ticks as f32 * dt + 1e-4 < swing_secs).then_some(swing)
}
