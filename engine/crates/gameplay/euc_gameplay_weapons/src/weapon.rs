//! The weapon component, its state machine and the fire system.

use euc_ecs::{Component, Entity, Event, World};
use euc_gameplay::{
    resolve_hit, send_damage, Carried, DamageRequest, DamageSource, GameplayClock, PawnActions,
    PawnInput, ViewKick,
};
use euc_math::{Vec3, WorldPos};
use euc_physics::{PhysicsMaterialId, PhysicsWorld, QueryFilter, Ray};

use crate::ballistics::{run_projectiles, run_swing, spawn_projectile, ShotRef, Swing};
use crate::{shot_direction, Delivery, FireMode, RecoilState, WeaponId, WeaponLibrary};

/// Where a weapon is in its cycle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WeaponState {
    #[default]
    Idle,
    /// Reloading, with ticks left.
    Reloading { left: u32 },
}

/// A weapon an owner pawn carries. Only the owner's [`ActiveWeapon`] fires, from the owner's
/// [`PawnInput`] actions and view, so players and bots fire the same way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weapon {
    pub def: WeaponId,
    pub owner: Entity,
    pub state: WeaponState,
    pub ammo_in_mag: u16,
    /// Shots fired so far; drives recoil and spread and orders damage.
    pub shot_seq: u32,
    /// Seconds until the next shot may leave. Goes below zero between shots, so a weapon whose
    /// interval is not a whole number of ticks still averages its rate.
    pub cooldown: f32,
    /// Shots left in the current burst.
    pub burst_left: u16,
    /// The owner's actions last tick, for press edges.
    pub last: PawnActions,
    /// Recoil and spread now.
    pub recoil: RecoilState,
    /// Seeds every shot's recoil noise and spread with the shot's sequence number. Both sides of
    /// a networked game give a weapon the same seed, so they agree on every shot.
    pub seed: u64,
    /// The swing in progress, for a melee weapon.
    pub swing: Option<Swing>,
}

impl Component for Weapon {}

impl Weapon {
    /// A weapon for `owner` with a full magazine.
    pub fn new(def: WeaponId, owner: Entity, library: &WeaponLibrary) -> Self {
        Self {
            def,
            owner,
            state: WeaponState::Idle,
            ammo_in_mag: library.get(def).map_or(0, |d| d.mag_size),
            shot_seq: 0,
            cooldown: 0.0,
            burst_left: 0,
            last: PawnActions::default(),
            recoil: RecoilState::default(),
            seed: 0x9E37_79B9_7F4A_7C15 ^ u64::from(def.0),
            swing: None,
        }
    }

    /// The same weapon with its shots seeded by `seed`.
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }
}

/// On a pawn: the weapon entity it fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveWeapon(pub Entity);

impl Component for ActiveWeapon {}

// GAME-26: `AimOrigin` is now the pawn's one eye, `euc_gameplay::PawnEye`, under its old name.
// Every old use (import, struct literal, `get`, `insert`) builds and warns; nothing fails to
// compile. What it does changes without a warning, so a game that set it should check:
// - it now moves the first-person camera too, and drops by `AimRig::crouch_drop` when crouched;
// - `CameraParams::eye_height` no longer applies to pawns: set `PawnEye` instead;
// - bots aim from `PawnEye`, not `Perception::eye_height_m`;
// - `PawnEye` is reflected, so it is in snapshots and state hashes.
// Remove the alias in a later release.
/// The pawn's eye height, now one component the camera reads too (GAME-26).
///
/// ```compile_fail
/// #![deny(deprecated)]
/// let _ = euc_gameplay_weapons::AimOrigin { eye_height_m: 1.6 };
/// ```
#[deprecated(
    since = "0.1.0",
    note = "use euc_gameplay::PawnEye, which the camera reads too"
)]
pub type AimOrigin = euc_gameplay::PawnEye;

/// What a shot hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotHit {
    pub position: WorldPos,
    pub normal: Vec3,
    pub distance: f32,
    pub entity: Option<Entity>,
    pub material: PhysicsMaterialId,
}

/// Sent for every shot, for VFX, audio and UI: muzzle flash, tracer, impact, hit marker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaponFired {
    pub weapon: Entity,
    pub owner: Entity,
    pub shot_seq: u32,
    pub origin: WorldPos,
    pub dir: Vec3,
    /// For hitscan, what it hit; projectiles report their hits later.
    pub hit: Option<ShotHit>,
}

impl Event for WeaponFired {}

/// Sent when a reload starts, finishes, or a trigger pull finds the weapon empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeaponEvent {
    ReloadStarted { weapon: Entity },
    Reloaded { weapon: Entity, ammo_in_mag: u16 },
    DryFire { weapon: Entity },
}

impl Event for WeaponEvent {}

/// The eye and the look of `owner`, before recoil and spread. Melee swings along it.
pub fn look_from_eye(world: &World, owner: Entity) -> Option<(WorldPos, Vec3)> {
    let eye = euc_gameplay::eye_of(world, owner)?;
    let look = euc_gameplay::look_of(world, owner)?;
    Some((eye, look))
}

/// The origin and direction a shot from `owner` starts with, before recoil and spread: from the
/// eye toward the aim solve's target point for a pawn with an `AimRig` (over-the-shoulder aim
/// converges on what the reticle covers), else from the eye along the look.
pub fn aim_of(world: &World, owner: Entity) -> Option<(WorldPos, Vec3)> {
    let (eye, look) = look_from_eye(world, owner)?;
    Some(
        euc_gameplay::solve_aim(world, owner, look, eye).map_or((eye, look), |s| (s.origin, s.dir)),
    )
}

/// The first thing a hitscan ray from `origin` hits, skipping the shooter's own colliders.
pub fn trace_hitscan(
    world: &World,
    owner: Entity,
    origin: WorldPos,
    dir: Vec3,
    range: f32,
) -> Option<ShotHit> {
    let physics = world.resource::<PhysicsWorld>()?;
    let mut filter = QueryFilter::default();
    if let Some(body) = physics.body_of(owner) {
        filter = filter.exclude_body(body);
    }
    let query = physics.query();
    let mut hits = Vec::new();
    query.raycast_all(&Ray::new(origin, dir, range), &filter, &mut hits);
    hits.into_iter()
        .find(|h| {
            // Hit-zone colliders on the shooter's own bones are not targets.
            !matches!(h.entity, Some(e) if e == owner || resolve_hit(world, e).is_some_and(|(o, _)| o == owner))
        })
        .map(|h| ShotHit {
            position: h.position,
            normal: h.normal,
            distance: h.distance,
            entity: h.entity,
            material: h.material,
        })
}

fn reserve_of(world: &World, owner: Entity, item: Option<&str>) -> u32 {
    match item {
        None => u32::MAX,
        Some(item) => world.get::<Carried>(owner).map_or(0, |c| c.count(item)),
    }
}

/// One tick of every active weapon, in entity order: reloads count down, then triggers fire;
/// then every projectile in flight moves.
pub fn run_weapons(world: &mut World) {
    let clock = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default();
    let Some(library) = world.resource::<WeaponLibrary>().cloned() else {
        return;
    };
    let mut weapons: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    weapons.retain(|e| world.get::<Weapon>(*e).is_some());
    weapons.sort_by_key(|e| e.to_bits());
    for entity in weapons {
        let Some(mut w) = world.get::<Weapon>(entity).copied() else {
            continue;
        };
        let Some(def) = library.get(w.def).cloned() else {
            continue;
        };
        let active = world
            .get::<ActiveWeapon>(w.owner)
            .is_some_and(|a| a.0 == entity);
        let actions = world
            .get::<PawnInput>(w.owner)
            .map(|i| i.0.actions)
            .unwrap_or_default();
        let actions = if active {
            actions
        } else {
            PawnActions::default()
        };
        let pressed = actions.pressed_since(&w.last);
        w.last = actions;

        if let Delivery::Melee { .. } = def.delivery {
            // A swing needs no ammo: a press starts one, and it runs to its end.
            if w.swing.is_none()
                && pressed.fire
                && let Some((origin, dir)) = look_from_eye(world, w.owner)
            {
                w.swing = Some(Swing {
                    shot_seq: w.shot_seq,
                    ..Swing::default()
                });
                world.send_event(WeaponFired {
                    weapon: entity,
                    owner: w.owner,
                    shot_seq: w.shot_seq,
                    origin,
                    dir,
                    hit: None,
                });
                w.shot_seq = w.shot_seq.wrapping_add(1);
            }
            if let Some(swing) = w.swing {
                w.swing = run_swing(world, &library, w.def, entity, w.owner, swing);
            }
            let _ = world.insert(entity, w);
            continue;
        }

        if let WeaponState::Reloading { left } = w.state {
            if left <= 1 {
                let item = def.ammo_item.as_deref();
                let want = u32::from(def.mag_size - w.ammo_in_mag);
                let got = match item {
                    None => want,
                    Some(item) => world
                        .get_mut::<Carried>(w.owner)
                        .map_or(0, |c| c.take(item, want)),
                };
                w.ammo_in_mag += got as u16;
                w.state = WeaponState::Idle;
                world.send_event(WeaponEvent::Reloaded {
                    weapon: entity,
                    ammo_in_mag: w.ammo_in_mag,
                });
            } else {
                w.state = WeaponState::Reloading { left: left - 1 };
            }
        }

        let can_reload = w.ammo_in_mag < def.mag_size
            && reserve_of(world, w.owner, def.ammo_item.as_deref()) > 0;
        let wants_reload = pressed.reload || (pressed.fire && w.ammo_in_mag == 0);
        if w.state == WeaponState::Idle && wants_reload && can_reload {
            w.state = WeaponState::Reloading {
                left: clock.ticks_for(def.reload_secs),
            };
            w.burst_left = 0;
            world.send_event(WeaponEvent::ReloadStarted { weapon: entity });
        }

        if w.state == WeaponState::Idle {
            if pressed.fire
                && let FireMode::Burst { count } = def.fire_mode
            {
                w.burst_left = count;
            }
            let trigger = |w: &Weapon| match def.fire_mode {
                FireMode::Single => pressed.fire,
                FireMode::Burst { .. } => w.burst_left > 0,
                FireMode::Auto => actions.fire,
            };
            let mut fired_this_tick = false;
            while w.cooldown <= 1e-4 && trigger(&w) {
                if w.ammo_in_mag == 0 {
                    if pressed.fire && !fired_this_tick {
                        world.send_event(WeaponEvent::DryFire { weapon: entity });
                    }
                    w.burst_left = 0;
                    break;
                }
                fire_one(world, entity, &mut w, &library, actions.aim);
                w.ammo_in_mag -= 1;
                w.cooldown += def.shot_interval();
                w.burst_left = w.burst_left.saturating_sub(1);
                fired_this_tick = true;
                if def.fire_mode == FireMode::Single {
                    break;
                }
            }
        }
        // A held trigger carries the fraction of a tick into the next shot, so the rate averages
        // out; a released one starts the next pull fresh.
        let holding = actions.fire || w.burst_left > 0;
        let floor = if holding { -clock.tick_dt } else { 0.0 };
        w.cooldown = (w.cooldown - clock.tick_dt).max(floor);
        w.recoil
            .recover(&def.recoil, &def.spread, clock.tick_dt, holding);
        let _ = world.insert(
            w.owner,
            ViewKick {
                pitch_deg: w.recoil.pitch_deg,
                yaw_deg: w.recoil.yaw_deg,
            },
        );
        let _ = world.insert(entity, w);
    }
    run_projectiles(world, &library);
}

fn fire_one(
    world: &mut World,
    entity: Entity,
    w: &mut Weapon,
    library: &WeaponLibrary,
    aiming: bool,
) {
    let Some(def) = library.get(w.def) else {
        return;
    };
    let Some((origin, look)) = look_from_eye(world, w.owner) else {
        return;
    };
    let shot_seq = w.shot_seq;
    w.shot_seq = w.shot_seq.wrapping_add(1);
    let spread = w.recoil.spread_deg(&def.spread, aiming);
    let dir = if world.get::<euc_gameplay::AimRig>(w.owner).is_some() {
        // Recoil turns the look, the aim converges on the target point, and spread applies
        // to the final direction.
        let kicked = shot_direction(look, &w.recoil, 0.0, w.seed, shot_seq);
        let converged =
            euc_gameplay::solve_aim(world, w.owner, kicked, origin).map_or(kicked, |s| s.dir);
        shot_direction(converged, &RecoilState::default(), spread, w.seed, shot_seq)
    } else {
        shot_direction(look, &w.recoil, spread, w.seed, shot_seq)
    };
    w.recoil.kick(&def.recoil, &def.spread, w.seed, shot_seq);
    let hit = match def.delivery {
        Delivery::Hitscan { range_m } => trace_hitscan(world, w.owner, origin, dir, range_m),
        Delivery::Projectile { .. } => {
            let shot = ShotRef {
                weapon: entity,
                owner: w.owner,
                def: w.def,
                shot_seq,
            };
            spawn_projectile(world, shot, origin, dir, library);
            None
        }
        Delivery::Melee { .. } => None,
    };
    if let (Some(hit), Some(damage_type)) = (hit, library.damage_type(w.def))
        && let Some((target, zone)) = hit.entity.and_then(|e| resolve_hit(world, e))
    {
        send_damage(
            world,
            DamageRequest {
                instigator: Some(w.owner),
                target,
                amount: def.damage.base * def.damage.falloff_at(hit.distance),
                damage_type,
                hit_zone: zone,
                impulse: dir * def.damage.impulse,
                source: DamageSource::Weapon { shot_seq },
            },
        );
    }
    world.send_event(WeaponFired {
        weapon: entity,
        owner: w.owner,
        shot_seq,
        origin,
        dir,
        hit,
    });
}
