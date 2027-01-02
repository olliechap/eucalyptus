//! Projectiles and melee swings (GAME-09). Both go through `euc_physics` sweeps, the same code on
//! a client and a server: projectiles in one batched `sweep_projectiles` a tick, swings as a
//! sphere swept from the eye while the hit window is open.

use euc_animation::{AnimNotifies, AnimNotify};
use euc_ecs::{Component, Entity, Event, World};
use euc_gameplay::{
    resolve_hit, seat_velocity, send_damage, DamageRequest, DamageSource, GameplayClock, ShotPasses,
};
use euc_math::{Vec3, WorldPos};
use euc_physics::{
    BodyHandle, PhysicsWorld, Projectile, QueryFilter, SceneQuery, SimJobs, SweepHit,
};

use crate::{
    hit_owner, look_from_eye, Delivery, DrawnBodies, HitscanView, ShotHit, WeaponId, WeaponLibrary,
};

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
    /// What it goes through, as of when it was fired.
    pub passes: ShotPasses,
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
    /// Damage targets this swing has hit, each once; at most the weapon's `max_targets`.
    pub hit: [Option<Entity>; MAX_SWING_TARGETS as usize],
    /// It has met something that takes no damage, a wall say. That is reported once.
    pub struck: bool,
}

/// The most targets that one swing can hit: the limit of a melee weapon's `max_targets`.
pub const MAX_SWING_TARGETS: u8 = 16;

/// What a tick of a swing does with what its blade meets ([`run_swing`]).
#[derive(Clone, Copy)]
pub enum SwingHits<'a> {
    /// It is not swept: a client runs a tick again that it has shown already.
    Unswept,
    /// The authority: damage, swept in the owner's [`HitscanView`] when there
    /// is one (a networked server rewinds to what the attacker saw), else in the live world.
    Damage,
    /// A client's first prediction of its own swing: what it meets where the bodies are drawn is
    /// reported and nothing is damaged.
    Cosmetic(&'a DrawnBodies),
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
        inherits,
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
    let mut velocity = dir * speed_mps;
    if inherits != 0.0 {
        velocity += seat_velocity(world, owner) * inherits;
    }
    Some(ProjectileShot {
        weapon,
        owner,
        def,
        shot_seq,
        pellet,
        position: origin,
        velocity,
        radius: radius_m,
        gravity: gravity * gravity_scale,
        drag,
        ticks_left: clock.ticks_for(lifetime_s).max(1),
        travelled: 0.0,
        passes: ShotPasses::of(world, owner),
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

/// The first hit of `p` that is not one of `passes` nor of `also`, as `sight` sees the world.
fn sweep_seen(
    world: &World,
    passes: ShotPasses,
    p: &Projectile,
    sight: ProjectileSight<'_>,
    also: &[Option<Entity>],
) -> Option<SweepHit> {
    let physics = world.resource::<PhysicsWorld>()?;
    let nearer = |a: Option<SweepHit>, b: Option<SweepHit>| match (a, b) {
        (Some(a), Some(b)) => Some(if b.distance < a.distance { b } else { a }),
        (a, b) => a.or(b),
    };
    match sight {
        ProjectileSight::Live => passes.sweep(
            world,
            &physics.query(),
            QueryFilter::default(),
            p,
            &[],
            also,
        ),
        ProjectileSight::Rewound(view) => {
            let solid = QueryFilter::default().skip_rewound();
            let live = passes.sweep(world, &physics.query(), solid, p, &[], also);
            let past = passes.sweep(world, view, QueryFilter::default(), p, &[], also);
            nearer(live, past)
        }
        ProjectileSight::Drawn(drawn) => {
            let moved = &drawn.moved;
            let query = physics.query();
            let bodies: Vec<BodyHandle> = moved.iter().map(|(body, _, _)| *body).collect();
            let mut best = passes.sweep(world, &query, QueryFilter::default(), p, &bodies, also);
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
                    && !passes.passes(world, h.entity)
                    && !h
                        .entity
                        .is_some_and(|e| also.contains(&Some(hit_owner(world, e))))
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
        // The shared filter cannot leave out what each shot passes, so one that met that is swept
        // again by itself.
        let hit = match (sights.get(i).copied(), hits[i]) {
            (Some(sight @ (ProjectileSight::Rewound(_) | ProjectileSight::Drawn(_))), _) => {
                sweep_seen(world, s.passes, &batch[i], sight, &[])
            }
            (_, Some(h)) if s.passes.passes(world, h.entity) => {
                sweep_seen(world, s.passes, &batch[i], ProjectileSight::Live, &[])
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

/// Whether `swing` of a weapon that delivers `delivery`, in `owner`'s hands, has its hit window
/// open this tick: by the owner's animation notifies when it has them, else by the weapon's
/// times. Always false for a weapon that does not swing. A window shorter than a tick, or between
/// two, is open for one, so no tick rate turns a weapon off.
pub fn swing_is_open(world: &World, delivery: &Delivery, owner: Entity, swing: &Swing) -> bool {
    swing_window(world, delivery, owner, swing).0
}

/// Whether the window is open at some time of this tick, and whether it still is at its end.
fn swing_window(world: &World, delivery: &Delivery, owner: Entity, swing: &Swing) -> (bool, bool) {
    let Delivery::Melee {
        window_s: (open_s, close_s),
        ..
    } = *delivery
    else {
        return (false, false);
    };
    let Some(notifies) = world.get::<AnimNotifies>(owner) else {
        let dt = tick_dt(world);
        let elapsed = swing.ticks as f32 * dt + 1e-4;
        let first = elapsed - dt < open_s;
        let open = elapsed >= open_s && (elapsed < close_s || first);
        return (open, open);
    };
    let (open, close) = (
        AnimNotify::cue_id(MELEE_OPEN),
        AnimNotify::cue_id(MELEE_CLOSE),
    );
    let mut opened = false;
    let is = notifies.0.iter().fold(swing.open, |is, n| match *n {
        AnimNotify::Generic { id } if id == open => {
            opened = true;
            true
        }
        AnimNotify::Generic { id } if id == close => false,
        _ => is,
    });
    (is || opened, is)
}

fn tick_dt(world: &World) -> f32 {
    world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default()
        .tick_dt
}

/// One tick of a swing: updates its window and, while it is open, sweeps from the eye as `hits`
/// says. Everybody the blade meets is hit, each once in a swing and at most the weapon's
/// `max_targets`, up to the first thing that takes no damage. Returns `None` when the swing is
/// over.
pub fn run_swing(
    world: &mut World,
    library: &WeaponLibrary,
    (def, weapon, owner): (WeaponId, Entity, Entity),
    mut swing: Swing,
    hits: SwingHits<'_>,
) -> Option<Swing> {
    let delivery = library.get(def).map(|d| d.delivery)?;
    let Delivery::Melee {
        reach_m,
        radius_m,
        swing_secs,
        window_s: (open_s, _),
        max_targets,
    } = delivery
    else {
        return None;
    };
    let (sweeps, open) = swing_window(world, &delivery, owner, &swing);
    swing.open = open;
    if sweeps
        && !matches!(hits, SwingHits::Unswept)
        && let Some((eye, dir)) = look_from_eye(world, owner)
    {
        let blade = Projectile {
            from: eye,
            velocity: dir * reach_m,
            radius: radius_m,
            dt: 1.0,
        };
        let shot = ShotRef {
            weapon,
            owner,
            def,
            shot_seq: swing.shot_seq,
        };
        sweep_swing(world, library, shot, &blade, &mut swing, max_targets, hits);
    }
    let at = |ticks: u32| ticks as f32 * tick_dt(world) + 1e-4;
    // A window inside the swing's last tick gets its tick too.
    let waits = at(swing.ticks) < open_s && world.get::<AnimNotifies>(owner).is_none();
    swing.ticks += 1;
    (at(swing.ticks) < swing_secs || waits).then_some(swing)
}

/// Hits everybody `blade` meets that `swing` has not hit, nearest first.
fn sweep_swing(
    world: &mut World,
    library: &WeaponLibrary,
    shot: ShotRef,
    blade: &Projectile,
    swing: &mut Swing,
    max_targets: u8,
    hits: SwingHits<'_>,
) {
    let view = world
        .resource::<HitscanView>()
        .filter(|v| v.owner == shot.owner)
        .cloned();
    let sight = match (hits, &view) {
        (SwingHits::Unswept, _) => return,
        (SwingHits::Cosmetic(drawn), _) => ProjectileSight::Drawn(drawn),
        (SwingHits::Damage, None) => ProjectileSight::Live,
        (SwingHits::Damage, Some(v)) => match &v.query {
            Some(query) => ProjectileSight::Rewound(query),
            None => return,
        },
    };
    let passes = ShotPasses::of(world, shot.owner);
    for slot in 0..usize::from(max_targets.min(MAX_SWING_TARGETS)) {
        if swing.hit[slot].is_some() {
            continue;
        }
        let Some(hit) = sweep_seen(world, passes, blade, sight, &swing.hit) else {
            return;
        };
        // Who takes damage is the server's to know. To a client, whoever can be shot does.
        let target = match hits {
            SwingHits::Cosmetic(_) => world
                .resource::<PhysicsWorld>()
                .filter(|physics| physics.is_hit_relevant(hit.collider))
                .and(hit.entity)
                .map(|e| hit_owner(world, e)),
            _ => hit
                .entity
                .and_then(|e| resolve_hit(world, e))
                .map(|(target, _)| target),
        };
        if target.is_none() && std::mem::replace(&mut swing.struck, true) {
            return;
        }
        let covered = || {
            let cover = view.as_ref().and_then(|v| v.cover.as_ref());
            cover
                .zip(target)
                .is_some_and(|(cover, target)| cover(world, target, blade.from, shot.shot_seq))
        };
        let authority = match hits {
            SwingHits::Cosmetic(_) => ImpactAuthority::Cosmetic,
            _ if covered() => ImpactAuthority::Refused,
            _ => ImpactAuthority::Damage,
        };
        let dir = blade.velocity.normalize_or_zero();
        impact(world, library, shot, &hit, (dir, hit.distance), authority);
        let Some(target) = target else {
            return;
        };
        swing.hit[slot] = Some(target);
    }
}
