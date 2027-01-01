//! The weapon component, its state machine and the fire system.

use euc_ecs::{ChildOf, Component, Entity, Event, With, World};
use euc_gameplay::{
    look_of, may_shoot, resolve_hit, send_damage, Carried, DamageRequest, DamageSource,
    ExternalStep, GameplayClock, PawnActions, PawnInput, Riding, ShotPasses, ViewKick,
};
use euc_math::{Vec3, WorldPos};
use euc_physics::{
    drawn_transform, BodyHandle, PhysicsMaterialId, PhysicsWorld, QueryFilter, Ray, RayHit,
    SceneQuery, VisualOffset, WorldTransform,
};

use crate::ballistics::{run_projectiles, run_swing, spawn_projectile, ShotRef, Swing, SwingHits};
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

/// Where one shooter's hitscan shots are traced instead of the live world: a networked server
/// sets it around that shooter's weapon step to a view rewound to what the shooter saw
/// (NETC-06's lag compensation), and takes it out after. With `query` `None` the shooter's shots
/// are rejected and hit nothing. Other shooters trace the live world. A melee swing of that owner
/// is swept in it too (GAME-86).
#[derive(Clone)]
pub struct HitscanView {
    pub owner: Entity,
    pub query: Option<SceneQuery>,
    /// NETC-07's cover rule, when it applies to these shots: a hit on a target it refuses does
    /// no damage, and its [`HitscanTrace`] is marked `covered`.
    pub cover: Option<CoverTest>,
}

/// Whether a hit on `target` by shot `shot_seq`, traced from `origin`, is refused because the
/// target had been in cover (NETC-07). The server asks it once per shot and target.
pub type CoverTest =
    std::sync::Arc<dyn Fn(&World, Entity, WorldPos, u32) -> bool + Send + Sync + 'static>;

impl euc_ecs::Resource for HitscanView {}

/// One hitscan pellet as the authority traced it: its line's origin and what it hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitscanTrace {
    pub weapon: Entity,
    pub shot_seq: u32,
    pub pellet: u8,
    pub origin: WorldPos,
    pub hit: Option<ShotHit>,
    /// The cover rule refused the hit: no damage was applied.
    pub covered: bool,
}

/// When present, [`apply_weapon_step_with`] records each hitscan pellet it traces here: a
/// networked server sets it around a client's weapon step to judge the client's hit claims
/// against its own trace (NETC-06), and takes it out after.
#[derive(Clone, Debug, Default)]
pub struct HitscanTraces(pub Vec<HitscanTrace>);

impl euc_ecs::Resource for HitscanTraces {}

/// The first thing a hitscan ray from `origin` hits, skipping the shooter's own colliders. A
/// [`HitscanView`] for `owner` replaces the live world.
pub fn trace_hitscan(
    world: &World,
    owner: Entity,
    origin: WorldPos,
    dir: Vec3,
    range: f32,
) -> Option<ShotHit> {
    trace_in(world, owner, &Ray::new(origin, dir, range), None).map(shot_hit)
}

fn shot_hit(h: RayHit) -> ShotHit {
    ShotHit {
        position: h.position,
        normal: h.normal,
        distance: h.distance,
        entity: h.entity,
        material: h.material,
    }
}

/// What a hit on `entity` is a hit on: a hit zone's owner, else the entity.
pub fn hit_owner(world: &World, entity: Entity) -> Entity {
    world
        .get::<euc_gameplay::HitZoneCollider>(entity)
        .map_or(entity, |z| z.owner)
}

/// The bodies a client draws away from where they are simulated, as one shooter sees them
/// (NETC-06): each entity with a `VisualOffset` (a remote entity drawn at render time, or a
/// corrected one being eased) other than the shooter, with its body and its simulated and drawn
/// poses. Only bodies with a hit-relevant collider, which the server rewinds, are kept; any other
/// is traced at its simulated pose, as the server traces it live (NETC-17). Taken once per tick
/// and passed to [`trace_hitscan_drawn_in`] and [`pellet_line_in`].
#[derive(Clone, Debug, Default)]
pub struct DrawnBodies {
    pub(crate) moved: Vec<(BodyHandle, WorldTransform, WorldTransform)>,
}

/// Whether `e` has a `ChildOf` ancestor carrying a `VisualOffset`, and none that is `owner`.
fn drawn_through_ancestor(world: &World, e: Entity, owner: Entity) -> bool {
    let mut at = e;
    let mut drawn = false;
    // As deep as `drawn_transform` climbs.
    for _ in 0..16 {
        let Some(ChildOf(parent)) = world.get::<ChildOf>(at).copied() else {
            return drawn;
        };
        if parent == owner {
            return false;
        }
        drawn |= world.get::<VisualOffset>(parent).is_some();
        at = parent;
    }
    drawn
}

impl DrawnBodies {
    pub fn of(world: &mut World, owner: Entity) -> Self {
        let mut drawn: Vec<Entity> = world
            .query_filtered::<Entity, With<VisualOffset>>()
            .iter(world)
            .filter(|&e| e != owner)
            .collect();
        // Their descendants too: hit-zone colliders on bones are children of the pawn, drawn
        // with it.
        let children: Vec<Entity> = world
            .query_filtered::<Entity, With<ChildOf>>()
            .iter(world)
            .collect();
        let world = &*world;
        let below: Vec<Entity> = children
            .into_iter()
            .filter(|&e| {
                world.get::<VisualOffset>(e).is_none() && drawn_through_ancestor(world, e, owner)
            })
            .collect();
        drawn.extend(below);
        let mut moved = Vec::new();
        let Some(physics) = world.resource::<PhysicsWorld>() else {
            return Self { moved };
        };
        for e in drawn {
            let (Some(body), Some(sim), Some(at)) = (
                physics.body_of(e),
                world.get::<WorldTransform>(e).copied(),
                drawn_transform(world, e),
            ) else {
                continue;
            };
            // Only what the server rewinds is traced where it is drawn: a body with no
            // hit-relevant collider (a door, a prop) is traced live on the server, so the client
            // traces it at its simulated pose, the newest it has (NETC-17).
            let rewound = physics
                .colliders_of(body)
                .into_iter()
                .any(|c| physics.is_hit_relevant(c));
            if rewound && sim != at {
                moved.push((body, sim, at));
            }
        }
        moved.sort_unstable_by_key(|(b, _, _)| *b);
        Self { moved }
    }

    pub fn is_empty(&self) -> bool {
        self.moved.is_empty()
    }
}

/// The first hit along `ray` that a shot of `owner` does not go through: at the drawn poses with `drawn`, else in
/// `owner`'s [`HitscanView`] or the live world.
/// The filter every bullet trace starts from: every layer, solids only. The shooter's own body
/// is excluded per trace. Anti-cheat's line-of-sight sampler re-traces with its layers
/// (ACHT-05), so a weapon that changes it changes both.
pub fn bullet_filter() -> QueryFilter {
    QueryFilter::default()
}

fn trace_in(
    world: &World,
    owner: Entity,
    ray: &Ray,
    drawn: Option<&DrawnBodies>,
) -> Option<RayHit> {
    let physics = world.resource::<PhysicsWorld>()?;
    let mut filter = bullet_filter();
    if let Some(body) = physics.body_of(owner) {
        filter = filter.exclude_body(body);
    }
    let passes = ShotPasses::of(world, owner);
    let mut hits = Vec::new();
    let Some(drawn) = drawn else {
        match world.resource::<HitscanView>().filter(|v| v.owner == owner) {
            Some(HitscanView { query: Some(q), .. }) => q.raycast_all(ray, &filter, &mut hits),
            Some(HitscanView { query: None, .. }) => return None,
            None => physics.query().raycast_all(ray, &filter, &mut hits),
        }
        return hits.into_iter().find(|h| !passes.passes(world, h.entity));
    };
    // The live world once with the drawn bodies left out, then each drawn body alone with the
    // ray moved into its simulated frame; the nearest hit wins, reported at the drawn pose.
    let moved = &drawn.moved;
    let query = physics.query();
    query.raycast_all(ray, &filter, &mut hits);
    let mut best = hits
        .into_iter()
        .find(|h| !passes.passes(world, h.entity) && !moved.iter().any(|(b, _, _)| *b == h.body));
    for (body, sim, at) in moved {
        // The ray in the body's simulated frame: q = at.p + R (p − sim.p), R = at.r · sim.r⁻¹.
        let back = |v: Vec3| sim.rotation.rotate(at.rotation.inverse().rotate(v));
        let local = sim
            .position
            .offset(back(ray.origin.relative_to(at.position)));
        // Cast against this body alone (NETC-06's N3).
        let alone = query.raycast(
            &Ray::new(local, back(ray.dir), ray.max_dist),
            &filter.only_body(*body),
        );
        if let Some(h) = alone
            && !passes.passes(world, h.entity)
            && best.as_ref().is_none_or(|b| h.distance < b.distance)
        {
            let ahead = |v: Vec3| at.rotation.rotate(sim.rotation.inverse().rotate(v));
            best = Some(RayHit {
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

/// [`trace_hitscan`] against the poses the player sees (NETC-06): a body whose entity carries a
/// `VisualOffset` is hit where it is drawn, not where it is simulated. A client's cosmetic hit
/// and its hit claim use it; the server, which draws nothing, uses [`trace_hitscan`].
pub fn trace_hitscan_drawn(
    world: &mut World,
    owner: Entity,
    origin: WorldPos,
    dir: Vec3,
    range: f32,
) -> Option<ShotHit> {
    let drawn = DrawnBodies::of(world, owner);
    trace_hitscan_drawn_in(world, owner, &drawn, origin, dir, range)
}

/// [`trace_hitscan_drawn`] with the drawn bodies already taken.
pub fn trace_hitscan_drawn_in(
    world: &World,
    owner: Entity,
    drawn: &DrawnBodies,
    origin: WorldPos,
    dir: Vec3,
    range: f32,
) -> Option<ShotHit> {
    trace_in(world, owner, &Ray::new(origin, dir, range), Some(drawn)).map(shot_hit)
}

fn reserve_of(world: &World, owner: Entity, item: Option<&str>) -> u32 {
    match item {
        None => u32::MAX,
        Some(item) => world.get::<Carried>(owner).map_or(0, |c| c.count(item)),
    }
}

/// One shot a [`step_weapon`] fired: its sequence number, and the recoil and spread it leaves
/// with (before its own kick), from which [`shot_direction`] gives its direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepShot {
    pub shot_seq: u32,
    pub recoil: RecoilState,
    pub spread_deg: f32,
    pub aiming: bool,
}

/// What one tick of a weapon did, for its caller to carry out in the world: the shots to trace
/// or launch, a melee swing to run, the reserve rounds a finished reload took, and the events.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeaponStep {
    pub shots: Vec<StepShot>,
    /// A melee swing started, with its shot sequence number.
    pub swing_started: Option<u32>,
    pub reload_started: bool,
    /// A reload finished, taking this many rounds from the reserve.
    pub reloaded: Option<u32>,
    /// A trigger pull found the magazine empty.
    pub dry_fire: bool,
}

impl WeaponStep {
    pub fn clear(&mut self) {
        self.shots.clear();
        self.swing_started = None;
        self.reload_started = false;
        self.reloaded = None;
        self.dry_fire = false;
    }
}

/// One tick of `w`'s fire, reload and recoil: a pure function of the weapon's state, its def, the
/// owner's actions this tick (none when it is not the active weapon), the rounds in the owner's
/// reserve and the clock. Recoil and spread draw only from [`shot_rng`](crate::shot_rng)`(seed,
/// shot_seq)`, so a client predicting the owner's input computes the server's shots (GAME-38).
/// What touches the world (the trace, the reserve, events) is `out`'s, for the caller.
pub fn step_weapon(
    w: &mut Weapon,
    def: &crate::WeaponDef,
    actions: PawnActions,
    reserve: u32,
    clock: &GameplayClock,
    out: &mut WeaponStep,
) {
    out.clear();
    let pressed = actions.pressed_since(&w.last);
    w.last = actions;

    if let Delivery::Melee { .. } = def.delivery {
        // A swing needs no ammo: a press starts one, and it runs to its end.
        if w.swing.is_none() && pressed.fire {
            w.swing = Some(Swing {
                shot_seq: w.shot_seq,
                ..Swing::default()
            });
            out.swing_started = Some(w.shot_seq);
            w.shot_seq = w.shot_seq.wrapping_add(1);
        }
        return;
    }

    if let WeaponState::Reloading { left } = w.state {
        if left <= 1 {
            let want = u32::from(def.mag_size - w.ammo_in_mag);
            let got = want.min(reserve);
            w.ammo_in_mag += got as u16;
            w.state = WeaponState::Idle;
            out.reloaded = Some(got);
        } else {
            w.state = WeaponState::Reloading { left: left - 1 };
        }
    }

    let reserve_left = reserve.saturating_sub(out.reloaded.unwrap_or(0));
    let can_reload = w.ammo_in_mag < def.mag_size && reserve_left > 0;
    let wants_reload = pressed.reload || (pressed.fire && w.ammo_in_mag == 0);
    if w.state == WeaponState::Idle && wants_reload && can_reload {
        w.state = WeaponState::Reloading {
            left: clock.ticks_for(def.reload_secs),
        };
        w.burst_left = 0;
        out.reload_started = true;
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
        while w.cooldown <= 1e-4 && trigger(w) {
            if w.ammo_in_mag == 0 {
                if pressed.fire && !fired_this_tick {
                    out.dry_fire = true;
                }
                w.burst_left = 0;
                break;
            }
            out.shots.push(StepShot {
                shot_seq: w.shot_seq,
                recoil: w.recoil,
                spread_deg: w.recoil.spread_deg(&def.spread, actions.aim),
                aiming: actions.aim,
            });
            w.recoil.kick(&def.recoil, &def.spread, w.seed, w.shot_seq);
            w.shot_seq = w.shot_seq.wrapping_add(1);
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
}

/// The actions `w` fires with this tick: its owner's, when it is the owner's [`ActiveWeapon`].
pub fn weapon_actions(world: &World, entity: Entity, w: &Weapon) -> PawnActions {
    let active = world
        .get::<ActiveWeapon>(w.owner)
        .is_some_and(|a| a.0 == entity);
    if active {
        world
            .get::<PawnInput>(w.owner)
            .map(|i| i.0.actions)
            .unwrap_or_default()
    } else {
        PawnActions::default()
    }
}

/// Whether the seat that `owner` is on keeps it from using a weapon of `def` along its look now
/// (GAME-78): [`may_shoot`], and nobody swings in a vehicle.
pub fn seat_holds_fire(world: &World, owner: Entity, def: &crate::WeaponDef) -> bool {
    if world.get::<Riding>(owner).is_none() {
        return false;
    }
    let swings = matches!(def.delivery, Delivery::Melee { .. });
    if swings && ShotPasses::of(world, owner).mount.is_some() {
        return true;
    }
    look_of(world, owner).is_some_and(|look| !may_shoot(world, owner, look))
}

/// Takes the trigger out of `actions`, and ends a burst. A reload and a cooldown go on.
pub fn hold_fire(w: &mut Weapon, actions: &mut PawnActions) {
    (actions.fire, actions.aim) = (false, false);
    w.burst_left = 0;
}

/// The rounds `owner` has in reserve for `def`: unlimited when it takes no ammo item.
pub fn reserve_for(world: &World, owner: Entity, def: &crate::WeaponDef) -> u32 {
    reserve_of(world, owner, def.ammo_item.as_deref())
}

/// Who launches a projectile weapon's projectiles when a step is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// [`apply_weapon_step_with`] spawns them, as `gameplay.weapons` does.
    Spawn,
    /// The caller does, from the shot lines (a networked weapon spawns them under prediction
    /// keys, GAME-39). The shots' `WeaponFired` events are still sent.
    Caller,
}

/// Carries out one [`WeaponStep`] of `entity` with authority: reserve rounds taken, the events
/// sent, each shot traced or launched with its damage, a swing run, and the owner's view kick.
/// `gameplay.weapons` and the server's networked weapon step (GAME-38) both use it.
pub fn apply_weapon_step(
    world: &mut World,
    entity: Entity,
    w: &mut Weapon,
    library: &WeaponLibrary,
    step: &WeaponStep,
) {
    apply_weapon_step_with(world, entity, w, library, step, Launch::Spawn);
}

/// [`apply_weapon_step`], with projectiles launched as `launch` says.
pub fn apply_weapon_step_with(
    world: &mut World,
    entity: Entity,
    w: &mut Weapon,
    library: &WeaponLibrary,
    step: &WeaponStep,
    launch: Launch,
) {
    let Some(def) = library.get(w.def).cloned() else {
        return;
    };
    if let Some(seq) = step.swing_started
        && let Some((origin, dir)) = look_from_eye(world, w.owner)
    {
        world.send_event(WeaponFired {
            weapon: entity,
            owner: w.owner,
            shot_seq: seq,
            origin,
            dir,
            hit: None,
        });
    }
    if let Delivery::Melee { .. } = def.delivery {
        if let Some(swing) = w.swing {
            w.swing = run_swing(
                world,
                library,
                (w.def, entity, w.owner),
                swing,
                SwingHits::Damage,
            );
        }
        return;
    }
    if let Some(got) = step.reloaded {
        if let Some(item) = def.ammo_item.as_deref()
            && got > 0
            && let Some(c) = world.get_mut::<Carried>(w.owner)
        {
            c.take(item, got);
        }
        world.send_event(WeaponEvent::Reloaded {
            weapon: entity,
            ammo_in_mag: w.ammo_in_mag,
        });
    }
    if step.reload_started {
        world.send_event(WeaponEvent::ReloadStarted { weapon: entity });
    }
    for shot in &step.shots {
        for pellet in 0..def.pellets.max(1) {
            fire_one(world, entity, w, library, shot, pellet, launch);
        }
    }
    if step.dry_fire {
        world.send_event(WeaponEvent::DryFire { weapon: entity });
    }
    let _ = world.insert(
        w.owner,
        ViewKick {
            pitch_deg: w.recoil.pitch_deg,
            yaw_deg: w.recoil.yaw_deg,
        },
    );
}

/// The origin and direction of `shot` of `w`: the owner's eye and look with the shot's recoil
/// and spread, converged on the aim solve's target for a pawn with an `AimRig`. Pellet 0's line.
pub fn shot_line(world: &World, w: &Weapon, shot: &StepShot) -> Option<(WorldPos, Vec3)> {
    pellet_line(world, w, shot, 0)
}

/// The line of pellet `pellet` of `shot`: [`shot_line`] with that pellet's spread draw
/// ([`pellet_seed`](crate::pellet_seed)).
pub fn pellet_line(
    world: &World,
    w: &Weapon,
    shot: &StepShot,
    pellet: u8,
) -> Option<(WorldPos, Vec3)> {
    pellet_line_in(world, w, shot, pellet, None)
}

/// [`pellet_line`] with the aim converged on what the shooter sees: with `drawn`, the target
/// point is found at the drawn poses (a client, NETC-06); without, in the shooter's
/// [`HitscanView`] when the server set one, else the live world.
pub fn pellet_line_in(
    world: &World,
    w: &Weapon,
    shot: &StepShot,
    pellet: u8,
    drawn: Option<&DrawnBodies>,
) -> Option<(WorldPos, Vec3)> {
    let seed = crate::pellet_seed(w.seed, pellet);
    let (origin, look) = look_from_eye(world, w.owner)?;
    let dir = if world.get::<euc_gameplay::AimRig>(w.owner).is_some() {
        // Recoil turns the look, the aim converges on the target point, and spread applies
        // to the final direction.
        let kicked = shot_direction(look, &shot.recoil, 0.0, seed, shot.shot_seq);
        let converged = euc_gameplay::solve_aim_with(world, w.owner, kicked, origin, |ray| {
            trace_in(world, w.owner, ray, drawn).map(|h| h.position)
        })
        .map_or(kicked, |s| s.dir);
        shot_direction(
            converged,
            &RecoilState::default(),
            shot.spread_deg,
            seed,
            shot.shot_seq,
        )
    } else {
        shot_direction(look, &shot.recoil, shot.spread_deg, seed, shot.shot_seq)
    };
    Some((origin, dir))
}

/// One tick of every active weapon, in entity order: reloads count down, then triggers fire;
/// then every projectile in flight moves. A weapon with [`ExternalStep`] is stepped elsewhere
/// (networked prediction, GAME-38) and skipped here.
pub fn run_weapons(world: &mut World) {
    let clock = world
        .resource::<GameplayClock>()
        .copied()
        .unwrap_or_default();
    let Some(library) = world.resource::<WeaponLibrary>().cloned() else {
        return;
    };
    let mut weapons: Vec<Entity> = world.query::<Entity>().iter(world).collect();
    weapons
        .retain(|e| world.get::<Weapon>(*e).is_some() && world.get::<ExternalStep>(*e).is_none());
    weapons.sort_by_key(|e| e.to_bits());
    let mut step = WeaponStep::default();
    for entity in weapons {
        let Some(mut w) = world.get::<Weapon>(entity).copied() else {
            continue;
        };
        let Some(def) = library.get(w.def).cloned() else {
            continue;
        };
        let mut actions = weapon_actions(world, entity, &w);
        if seat_holds_fire(world, w.owner, &def) {
            hold_fire(&mut w, &mut actions);
        }
        let reserve = reserve_for(world, w.owner, &def);
        step_weapon(&mut w, &def, actions, reserve, &clock, &mut step);
        apply_weapon_step(world, entity, &mut w, &library, &step);
        let _ = world.insert(entity, w);
    }
    run_projectiles(world, &library);
}

fn fire_one(
    world: &mut World,
    entity: Entity,
    w: &Weapon,
    library: &WeaponLibrary,
    shot: &StepShot,
    pellet: u8,
    launch: Launch,
) {
    let Some(def) = library.get(w.def) else {
        return;
    };
    let Some((origin, dir)) = pellet_line(world, w, shot, pellet) else {
        return;
    };
    let shot_seq = shot.shot_seq;
    let hit = match def.delivery {
        Delivery::Hitscan { range_m } => trace_hitscan(world, w.owner, origin, dir, range_m),
        Delivery::Projectile { .. } => {
            if launch == Launch::Spawn {
                let shot = ShotRef {
                    weapon: entity,
                    owner: w.owner,
                    def: w.def,
                    shot_seq,
                };
                spawn_projectile(world, shot, pellet, origin, dir, library);
            }
            None
        }
        Delivery::Melee { .. } => None,
    };
    let resolved = hit
        .and_then(|h| h.entity)
        .and_then(|e| resolve_hit(world, e));
    // The cover rule runs before damage (NETC-07), on whatever the shot hit: a hit zone's owner
    // or the entity, damageable or not, so its verdict does not hang on damage.
    let covered = matches!(def.delivery, Delivery::Hitscan { .. })
        && hit
            .and_then(|h| h.entity)
            .map(|e| hit_owner(world, e))
            .is_some_and(|target| {
                world
                    .resource::<HitscanView>()
                    .filter(|v| v.owner == w.owner)
                    .and_then(|v| v.cover.clone())
                    .is_some_and(|cover| cover(world, target, origin, shot_seq))
            });
    if matches!(def.delivery, Delivery::Hitscan { .. })
        && let Some(traces) = world.resource_mut::<HitscanTraces>()
    {
        traces.0.push(HitscanTrace {
            weapon: entity,
            shot_seq,
            pellet,
            origin,
            hit,
            covered,
        });
    }
    if let (Some(hit), Some(damage_type), false) = (hit, library.damage_type(w.def), covered)
        && let Some((target, zone)) = resolved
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
