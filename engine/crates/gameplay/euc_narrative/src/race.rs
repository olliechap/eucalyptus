//! Races with pawns, vehicles and ridden animals (GAME-74; the feature `race`): [`start_race`] puts
//! everybody on the grid of a [`crate::challenge`], holds them through the countdown and follows
//! them through the course; [`reset_racer`] puts one back at the last gate it took. The
//! [`ChallengeRun`] goes on judging: who is where, and who has won.
//!
//! - What a racer starts on, its vehicle or its animal, is what races: that takes the gates.
//! - [`RACE_HOLD`] and [`RACE_HOLD_VEHICLES`] keep everybody still until "go"
//!   ([`RaceStart::Held`]). A pawn may look round; a vehicle has its brakes on.
//! - [`RACE_FOLLOW`] writes each [`Racer`]'s place and puts out by the [`RaceRules`], under the
//!   names [`FALSE_START`], [`WRECK`], [`LEFT`] and [`GONE`]. A game's own rules are its own
//!   `run.fail`.
//!
//! A race is not saved, but its run is: [`resume_race`] goes on after a load. A race
//! runs on one machine: it takes no networked vehicle.

use euc_ecs::{Entity, Resource, ScheduleLabel, SystemDesc, World};
use euc_gameplay::{
    may_sit, place_pawn, riders_of, seat_at_once, standing_place, CharacterMovement, DamageTaker,
    ExternalStep, LifeState, MountRefusal, Mountable, MoveIntent, MovementParams, NetworkedSeats,
    PawnInput, RidePhase, Riding, WarpedMove, CHECKPOINTS, CONTROLLERS, GAMEPLAY_ACCESS, LOUDNESS,
    RESPAWN, RIDERS, SAVES, VEHICLE_SEATS, WARPED_MOVES, WARPED_STARTS,
};
use euc_math::{det, Quat, Vec3, WorldPos};
use euc_physics::{
    BodyKind, PhysicsWorld, QueryFilter, Ray, RigidBody, WorldTransform, PHYSICS_ACCESS, SYNC_OUT,
    TRANSFORM_ACCESS,
};
use euc_vehicles::{
    may_place_vehicle, place_vehicles, DamagePhase, ExternalVehicle, GearRequest, Vehicle,
    VehicleDamage, VehicleDesc, VehicleError, VehicleInput, VehicleModel, VehicleModels,
    VehiclePlace, VehicleSet,
};
use thiserror::Error;

use crate::challenge::{
    add_challenge_system, start_challenge, ActiveChallenge, Challenge, ChallengeRun, Gate,
    GateKind, Racer, RacerStatus, RunPhase, CHALLENGE_SYSTEM,
};
use crate::quest::QuestKey;
use crate::NarrativeError;

/// Keeps pawns still until "go". After `gameplay.controllers`, before `gameplay.riders`.
pub const RACE_HOLD: &str = "race.hold";
/// Keeps vehicles still until "go". After the vehicles' seats and before their own systems.
pub const RACE_HOLD_VEHICLES: &str = "race.hold_vehicles";
/// Follows the racers: after this tick's movement and respawns, before `narrative.challenge`.
pub const RACE_FOLLOW: &str = "race.follow";
/// Notes where everybody is before `gameplay.respawn` moves them.
const BEFORE_RESPAWN: &str = "race.before_respawn";

/// Out: too far from the grid before "go", in a race with a [`RaceStart::Free`].
pub const FALSE_START: QuestKey = QuestKey::from_name("race.false_start");
/// Out: what the racer started on blew up, died or is gone.
pub const WRECK: QuestKey = QuestKey::from_name("race.wreck");
/// Out: off what it started on for longer than [`RaceRules::off_for_s`].
pub const LEFT: QuestKey = QuestKey::from_name("race.left");
/// Out: the racer itself is no more.
pub const GONE: QuestKey = QuestKey::from_name("race.gone");

/// Past a gate's plane a racer is put this far.
const PAST_M: f64 = 0.5;
/// How far above the ground the middle of a racer may be: a gate that leans is passed at any height
/// up to this.
const TALL_M: f64 = 2.0;
/// Where a racer is tried beside the middle of a gate, to its right.
const BESIDE_M: [f64; 5] = [0.0, 3.0, -3.0, 6.0, -6.0];
/// Racers stand further apart than this.
const APART_M: f32 = 0.05;

/// What racers may do before "go".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RaceStart {
    /// Nobody moves.
    #[default]
    Held,
    /// Everybody may. Whoever is further than this from its grid slot along the ground is out.
    Free { false_start_m: f64 },
}

/// How a race puts racers out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaceRules {
    pub start: RaceStart,
    /// Out after so many seconds off what one started on; back on it in time they count from
    /// nothing. `None` never.
    pub off_for_s: Option<f64>,
    /// Out when what one started on blew up, died or is gone.
    pub wreck_is_out: bool,
}

impl Default for RaceRules {
    /// Held until "go", out after 10 s off, and with a wreck.
    fn default() -> Self {
        Self {
            start: RaceStart::Held,
            off_for_s: Some(10.0),
            wreck_is_out: true,
        }
    }
}

/// Why a race did not start, or a racer was not put back. Then nothing has changed.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum RaceError {
    #[error("add_race_systems was not called on this world")]
    NoSystems,
    #[error("a rule is not a number, or below 0")]
    BadRules,
    #[error("the run has begun, or has another tick rate than the world")]
    BadRun,
    #[error("{0} racers are more than the run has")]
    TooMany(usize),
    #[error("slot {0} is a ghost's")]
    Ghost(u16),
    #[error("nobody races in slot {0}, and it is no ghost's")]
    Empty(u16),
    #[error("slot {0} has no place on the grid")]
    NoGrid(u16),
    #[error("{0:?} is there twice")]
    Twice(Entity),
    #[error("{0:?} is neither a pawn nor a vehicle, or is no more")]
    NotARacer(Entity),
    #[error("{0:?} does not sit where one drives")]
    NotDriving(Entity),
    #[error("{0:?} is getting on or off something")]
    Busy(Entity),
    #[error("a network steps {0:?}")]
    Networked(Entity),
    #[error("racer {0:?} has no ground, or no room")]
    NoPlace(Entity),
    #[error("{0}")]
    Vehicle(#[from] VehicleError),
    #[error("racer {0:?} cannot sit there: {1:?}")]
    Seat(Entity, MountRefusal),
    #[error("there is no race")]
    NoRace,
    #[error("slot {0} is not racing")]
    NotRacing(u16),
    #[error("there is no room for slot {0} at its last gates or on the grid")]
    NoRoom(u16),
}

/// One who races, by slot.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Entrant {
    racer: Entity,
    /// What it started on, and the seat.
    mount: Option<(Entity, u8)>,
    /// Ticks off it.
    off: u64,
    /// It has held `use` since before "go".
    use_held: bool,
    /// Where it was before this tick's respawns.
    was: Option<WorldPos>,
}

impl Entrant {
    fn new(racer: Entity, mount: Option<(Entity, u8)>) -> Self {
        Self {
            racer,
            mount,
            off: 0,
            use_held: false,
            was: None,
        }
    }

    /// What takes the gates.
    fn steed(&self) -> Entity {
        self.mount.map_or(self.racer, |(mount, _)| mount)
    }
}

/// The race that is on: its rules, and by slot who races on what. The run is the
/// [`ActiveChallenge`]'s.
#[derive(Clone, Debug, PartialEq)]
pub struct Race {
    rules: RaceRules,
    entrants: Vec<Entrant>,
}

impl Resource for Race {}

impl Race {
    pub fn rules(&self) -> &RaceRules {
        &self.rules
    }

    /// Who races in `slot`; `None` for a ghost's.
    pub fn racer(&self, slot: u16) -> Option<Entity> {
        self.entrants.get(usize::from(slot)).map(|e| e.racer)
    }

    /// The vehicle or animal that `slot` started on; the racer itself without one.
    pub fn steed(&self, slot: u16) -> Option<Entity> {
        self.entrants.get(usize::from(slot)).map(Entrant::steed)
    }
}

/// Puts `racers` on the grid of `run`'s challenge, each in the slot of its place in the list, and
/// starts the run as the [`ActiveChallenge`], in place of any other race. A racer is a pawn, on
/// foot or in a seat that drives, or a vehicle that the game steers itself. The slots left over
/// are the run's ghosts. The grid's heights are those of the ground, or the water, to 2 m.
///
/// Call it between ticks, a tick or more after the ground and the vehicles were spawned.
pub fn start_race(
    world: &mut World,
    run: ChallengeRun,
    racers: &[Entity],
    rules: &RaceRules,
) -> Result<(), RaceError> {
    may_race(world, &run, racers.len(), rules)?;
    if run.frame() != 0 {
        return Err(RaceError::BadRun);
    }
    let mut entrants = Vec::with_capacity(racers.len());
    for racer in racers {
        entrants.push(enter(world, *racer)?);
    }
    nobody_twice(&entrants)?;
    let mut poses = Vec::with_capacity(entrants.len());
    for slot in 0..entrants.len() as u16 {
        let pose = run.challenge().grid_pose(slot);
        poses.push(pose.ok_or(RaceError::NoGrid(slot))?);
    }
    put_on_grid(world, &entrants, &poses)?;
    take_racers(world);
    start_challenge(world, run);
    begin(world, entrants, rules);
    Ok(())
}

/// Goes on with the [`ActiveChallenge`] that a save brought back: `racers` are who races in each
/// slot and what they started on. Of a slot that is out, or through, any entity will do, also one that
/// is no more. Nobody is moved. A vehicle goes on from rest, as every loaded one
/// does, and the time one is off what it started on counts from nothing.
pub fn resume_race(
    world: &mut World,
    racers: &[(Entity, Option<Entity>)],
    rules: &RaceRules,
) -> Result<(), RaceError> {
    let active = world.resource::<ActiveChallenge>();
    let run = &active.ok_or(RaceError::NoRace)?.run;
    may_race(world, run, racers.len(), rules)?;
    let mut racing = Vec::with_capacity(racers.len());
    let mut entrants = Vec::with_capacity(racers.len());
    for (slot, (racer, mount)) in (0u16..).zip(racers) {
        // Whoever is out already may be gone.
        if run.status(slot) != Some(RacerStatus::Racing) {
            entrants.push(Entrant::new(*racer, mount.map(|mount| (mount, 0))));
            continue;
        }
        let entrant = match mount {
            Some(mount) => Entrant::new(*racer, Some((*mount, seat_on(world, *racer, *mount)?))),
            None => Entrant::new(*racer, None),
        };
        known(world, &entrant)?;
        entrants.push(entrant);
        racing.push(entrant);
    }
    nobody_twice(&racing)?;
    take_racers(world);
    begin(world, entrants, rules);
    Ok(())
}

/// Ends the race without a result: its run is gone, and everybody may go where they like.
pub fn leave_race(world: &mut World) {
    if race_of(world).is_some() {
        take_racers(world);
        let _ = world.remove_resource::<ActiveChallenge>();
    }
    let _ = world.remove_resource::<Race>();
}

/// Puts who races in `slot` back at the last gate it took, facing on along the course, on what it
/// started on: also from off it, and a bike that fell stands again. Nothing is repaired. Where there
/// is no ground or no room it is put beside the gate, up to 6 m; then at the gate it took before;
/// then on its grid slot. It takes no gate on the way, and the clock goes on.
///
/// A vehicle that lost a wheel or blew up is refused until it is repaired.
///
/// Call it between ticks, or from a system that runs before [`VehicleSet::PREPARE`].
pub fn reset_racer(world: &mut World, slot: u16) -> Result<(), RaceError> {
    let (Some(race), Some(active)) = (race_of(world), active(world)) else {
        return Err(RaceError::NoRace);
    };
    let run = &active.run;
    let entrant = race.entrants.get(usize::from(slot)).copied();
    let racing = run.phase() != RunPhase::Ended && run.status(slot) == Some(RacerStatus::Racing);
    let entrant = entrant.filter(|_| racing);
    let entrant = entrant.ok_or(RaceError::NotRacing(slot))?;
    known(world, &entrant)?;
    if let Some((mount, seat)) = entrant.mount {
        may_sit(world, entrant.racer, mount, seat)
            .map_err(|why| RaceError::Seat(entrant.racer, why))?;
    }
    let steed = entrant.steed();
    if world.get::<Vehicle>(steed).is_some() {
        may_place_vehicle(world, steed)?;
    }
    let places = ways_back(world, run, slot, steed);
    let going = [entrant.racer, steed];
    let place = |world: &mut World, (at, yaw): (WorldPos, f32)| -> Option<()> {
        if world.get::<Vehicle>(steed).is_some() {
            let place = VehiclePlace {
                vehicle: steed,
                at,
                yaw,
            };
            place_vehicles(world, &[place], &going).ok()
        } else {
            let feet = standing_place(world, steed, at, &going)?;
            place_pawn(world, steed, feet, yaw);
            Some(())
        }
    };
    let found = places.into_iter().find_map(|at| place(world, at));
    found.ok_or(RaceError::NoRoom(slot))?;
    sit_again(world, steed);
    if let Some((mount, seat)) = entrant.mount {
        let _ = seat_at_once(world, entrant.racer, mount, seat);
    }
    let now = position_of(world, steed);
    if let Some(race) = world.resource_mut::<Race>() {
        let entrant = &mut race.entrants[usize::from(slot)];
        (entrant.off, entrant.was) = (0, now);
    }
    if let Some(now) = now {
        jumped(world, slot, now);
        write_racer(world, entrant.racer, slot, now);
    }
    Ok(())
}

/// Adds the race's systems and [`add_challenge_system`]. Install `GameplayPlugin` and
/// `VehiclesPlugin` too, in any order.
pub fn add_race_systems(world: &mut World) {
    let desc = |name| SystemDesc {
        name,
        reads: &[],
        writes: &[PHYSICS_ACCESS, TRANSFORM_ACCESS, GAMEPLAY_ACCESS],
    };
    add_challenge_system(world);
    world.add_system_between(CONTROLLERS, RIDERS, desc(RACE_HOLD), hold);
    world.add_system_between(
        VEHICLE_SEATS,
        euc_vehicles::LOD,
        desc(RACE_HOLD_VEHICLES),
        hold_vehicles,
    );
    world.add_to_set(ScheduleLabel::Tick, RACE_HOLD_VEHICLES, VehicleSet::PREPARE);
    world.add_system_between(CHECKPOINTS, RESPAWN, desc(BEFORE_RESPAWN), before_respawn);
    world.add_system_between(RESPAWN, CHALLENGE_SYSTEM, desc(RACE_FOLLOW), follow);
    world.chain(
        ScheduleLabel::Tick,
        &[CONTROLLERS, RACE_HOLD, WARPED_MOVES, RIDERS],
    );
    world.chain(
        ScheduleLabel::Tick,
        &[
            VEHICLE_SEATS,
            WARPED_STARTS,
            RACE_HOLD_VEHICLES,
            euc_vehicles::LOD,
        ],
    );
    world.chain(
        ScheduleLabel::Tick,
        &[
            SYNC_OUT,
            euc_vehicles::TELEMETRY,
            euc_vehicles::DAMAGE,
            CHECKPOINTS,
            BEFORE_RESPAWN,
            RESPAWN,
            RACE_FOLLOW,
            CHALLENGE_SYSTEM,
            SAVES,
        ],
    );
    world.chain(ScheduleLabel::Tick, &[RACE_FOLLOW, LOUDNESS]);
}

/// The race that is on. One that is over with its run, as another challenge began or was loaded, is
/// none.
fn race_of(world: &World) -> Option<&Race> {
    active(world).and_then(|_| world.resource::<Race>())
}

/// The run of the race that is on.
fn active(world: &World) -> Option<&ActiveChallenge> {
    world
        .resource::<ActiveChallenge>()
        .filter(|active| active.raced)
}

fn may_race(
    world: &World,
    run: &ChallengeRun,
    racers: usize,
    rules: &RaceRules,
) -> Result<(), RaceError> {
    if !world.system_names().any(|name| name == RACE_FOLLOW) {
        return Err(RaceError::NoSystems);
    }
    let number = |v: f64| v.is_finite() && v >= 0.0;
    let start = match rules.start {
        RaceStart::Held => true,
        RaceStart::Free { false_start_m } => number(false_start_m),
    };
    if !start || !rules.off_for_s.is_none_or(number) {
        return Err(RaceError::BadRules);
    }
    let tick_s = world
        .resource::<PhysicsWorld>()
        .map_or(0.0, |physics| f64::from(physics.desc().tick_dt()));
    if (f64::from(run.tick_hz()) * tick_s - 1.0).abs() > 1e-3 {
        return Err(RaceError::BadRun);
    }
    if racers > usize::from(run.racer_count()) {
        return Err(RaceError::TooMany(racers));
    }
    for slot in 0..run.racer_count() {
        match (usize::from(slot) < racers, run.is_ghost(slot)) {
            (true, true) => return Err(RaceError::Ghost(slot)),
            (false, false) => return Err(RaceError::Empty(slot)),
            _ => {}
        }
    }
    Ok(())
}

/// `racer` with what it sits on, checked.
fn enter(world: &World, racer: Entity) -> Result<Entrant, RaceError> {
    let mut entrant = Entrant::new(racer, None);
    if let Some(riding) = world.get::<Riding>(racer) {
        if riding.phase != RidePhase::Seated || riding.thrown() {
            return Err(RaceError::Busy(racer));
        }
        let mountable = world.get::<Mountable>(riding.mount);
        let seat = mountable.and_then(|m| m.seats.get(usize::from(riding.seat)));
        if !seat.is_some_and(|seat| seat.drives) {
            return Err(RaceError::NotDriving(racer));
        }
        entrant.mount = Some((riding.mount, riding.seat));
    }
    known(world, &entrant)?;
    for entity in [racer, entrant.steed()] {
        if world.get::<WarpedMove>(entity).is_some() {
            return Err(RaceError::Busy(entity));
        }
    }
    if let Some((mount, seat)) = entrant.mount {
        may_sit(world, racer, mount, seat).map_err(|why| RaceError::Seat(racer, why))?;
    }
    Ok(entrant)
}

/// The two are there, can race, and no network has them.
fn known(world: &World, entrant: &Entrant) -> Result<(), RaceError> {
    for entity in [entrant.racer, entrant.steed()] {
        let moves = world.get::<Vehicle>(entity).is_some()
            || world.get::<CharacterMovement>(entity).is_some();
        if !moves || world.get::<WorldTransform>(entity).is_none() {
            return Err(RaceError::NotARacer(entity));
        }
        if world.get::<ExternalStep>(entity).is_some()
            || world.get::<ExternalVehicle>(entity).is_some()
            || world.get::<NetworkedSeats>(entity).is_some()
        {
            return Err(RaceError::Networked(entity));
        }
    }
    Ok(())
}

/// The seat of `mount` that `racer` drives from, or else the first that drives.
fn seat_on(world: &World, racer: Entity, mount: Entity) -> Result<u8, RaceError> {
    let has = world.get::<Riding>(racer).filter(|r| r.mount == mount);
    let has = has.map(|riding| riding.seat);
    let seats = world.get::<Mountable>(mount).map(|m| m.seats.as_slice());
    let mut seats = seats.unwrap_or_default().iter().zip(0u8..);
    let drives = seats
        .clone()
        .find(|(s, seat)| s.drives && Some(*seat) == has);
    drives
        .or_else(|| seats.find(|(seat, _)| seat.drives))
        .map(|(_, seat)| seat)
        .ok_or(RaceError::NotDriving(racer))
}

fn nobody_twice(entrants: &[Entrant]) -> Result<(), RaceError> {
    let mut all: Vec<Entity> = Vec::with_capacity(2 * entrants.len());
    for entrant in entrants {
        all.push(entrant.racer);
        all.extend(entrant.mount.map(|(mount, _)| mount));
    }
    all.sort_unstable_by_key(|entity| entity.to_bits());
    match all.windows(2).find(|two| two[0] == two[1]) {
        Some(two) => Err(RaceError::Twice(two[0])),
        None => Ok(()),
    }
}

/// The ground one takes up: its middle, its yaw and half its width and length. A pawn is round.
struct Footprint {
    at: WorldPos,
    yaw: f32,
    half: Option<(f32, f32)>,
    radius: f32,
}

fn footprint(world: &World, steed: Entity, (at, yaw): (WorldPos, f32)) -> Footprint {
    let half = desc_of(world, steed).map(|desc| {
        let half = desc.chassis.half_extents_m;
        (half[0], half[2])
    });
    let params = world.get::<MovementParams>(steed);
    let radius = params.map_or_else(|| MovementParams::default().radius, |params| params.radius);
    Footprint {
        at,
        yaw,
        half,
        radius: if half.is_some() { 0.0 } else { radius },
    }
}

/// Whether a round `pawn` and whatever stands there, round or not, are too near each other.
fn too_near(pawn: &Footprint, other: &Footprint) -> bool {
    let away = pawn.at.relative_to(other.at);
    let turned = Quat::from_axis_angle(Vec3::UP, -other.yaw).rotate(away);
    let (x, z) = other.half.unwrap_or((0.0, 0.0));
    let (x, z) = ((turned.x.abs() - x).max(0.0), (turned.z.abs() - z).max(0.0));
    let reach = pawn.radius + other.radius + APART_M;
    x * x + z * z < reach * reach && away.y.abs() < TALL_M as f32
}

/// Everybody on their slots, or nobody.
fn put_on_grid(
    world: &mut World,
    entrants: &[Entrant],
    poses: &[(WorldPos, f32)],
) -> Result<(), RaceError> {
    let going: Vec<Entity> = entrants
        .iter()
        .flat_map(|entrant| [entrant.racer, entrant.steed()])
        .collect();
    let mut cars = Vec::new();
    let mut pawns = Vec::new();
    for (entrant, pose) in entrants.iter().zip(poses) {
        let steed = entrant.steed();
        let (at, yaw) = *pose;
        if world.get::<Vehicle>(steed).is_some() {
            cars.push(VehiclePlace {
                vehicle: steed,
                at,
                yaw,
            });
            continue;
        }
        let feet =
            standing_place(world, steed, at, &going).ok_or(RaceError::NoPlace(entrant.racer))?;
        let own = footprint(world, steed, (feet, yaw));
        for (other, pose) in entrants.iter().zip(poses) {
            let other = other.steed();
            if other != steed && too_near(&own, &footprint(world, other, *pose)) {
                return Err(RaceError::NoPlace(entrant.racer));
            }
        }
        pawns.push((steed, feet, yaw));
    }
    place_vehicles(world, &cars, &going)?;
    for (pawn, feet, yaw) in pawns {
        place_pawn(world, pawn, feet, yaw);
    }
    for entrant in entrants {
        sit_again(world, entrant.steed());
    }
    Ok(())
}

/// Whoever sits on `steed`, or is getting on it, sits there again now that it is somewhere else.
fn sit_again(world: &mut World, steed: Entity) {
    for (rider, seat) in riders_of(world, steed) {
        let riding = world.get::<Riding>(rider);
        if riding.is_some_and(|r| r.phase != RidePhase::Dismounting && !r.thrown()) {
            let _ = seat_at_once(world, rider, steed, seat);
        }
    }
}

/// The racers of the race before are none any more.
fn take_racers(world: &mut World) {
    let mut before = world.query::<(Entity, &Racer)>();
    let racers: Vec<Entity> = before.iter(world).map(|(entity, _)| entity).collect();
    for racer in racers {
        let _ = world.remove::<Racer>(racer);
    }
}

fn begin(world: &mut World, entrants: Vec<Entrant>, rules: &RaceRules) {
    let runs = |slot| {
        let active = world.resource::<ActiveChallenge>();
        active.is_some_and(|active| active.run.status(slot) == Some(RacerStatus::Racing))
    };
    let racing: Vec<bool> = (0..entrants.len() as u16).map(runs).collect();
    for ((slot, entrant), _) in (0u16..)
        .zip(&entrants)
        .zip(racing)
        .filter(|(_, racing)| *racing)
    {
        if let Some(position) = position_of(world, entrant.steed()) {
            write_racer(world, entrant.racer, slot, position);
        }
    }
    world.insert_resource(Race {
        rules: *rules,
        entrants,
    });
    if let Some(active) = world.resource_mut::<ActiveChallenge>() {
        active.raced = true;
    }
}

fn position_of(world: &World, entity: Entity) -> Option<WorldPos> {
    world.get::<WorldTransform>(entity).map(|t| t.position)
}

fn write_racer(world: &mut World, racer: Entity, slot: u16, position: WorldPos) {
    if let Some(racer) = world.get_mut::<Racer>(racer) {
        *racer = Racer { slot, position };
    } else {
        let _ = world.insert(racer, Racer { slot, position });
    }
}

/// `slot` was put at `position` and did not go there. Only a place that is no number is refused,
/// which the run does not take either.
fn jumped(world: &mut World, slot: u16, position: WorldPos) {
    if let Some(active) = world.resource_mut::<ActiveChallenge>() {
        let _: Result<(), NarrativeError> = active.run.moved(slot, position);
    }
}

fn model_of(world: &World, vehicle: Entity) -> Option<&VehicleModel> {
    let model = world.get::<Vehicle>(vehicle)?.model;
    world.resource::<VehicleModels>()?.get(model)
}

fn desc_of(world: &World, vehicle: Entity) -> Option<&VehicleDesc> {
    model_of(world, vehicle).map(|model| &**model.desc())
}

/// Where `slot` may be put back, the best first.
fn ways_back(world: &World, run: &ChallengeRun, slot: u16, steed: Entity) -> Vec<(WorldPos, f32)> {
    let challenge: &Challenge = run.challenge();
    let route = run.route(slot);
    let turned = world.get::<WorldTransform>(steed).map(|t| t.rotation);
    let ahead = turned.map(|turned| turned.rotate(-Vec3::Z));
    let now = ahead.and_then(|ahead| yaw_along(ahead.x, ahead.z));
    let mut places = Vec::with_capacity(2 * BESIDE_M.len() + 1);
    let mut next = run.next_gate(slot);
    for index in route.iter().rev().take(2) {
        let gate = &challenge.gates()[*index as usize];
        let next_at = next.map(|next| challenge.gates()[next as usize].centre);
        let yaw = facing(gate, next_at).or(now).unwrap_or(0.0);
        for beside in BESIDE_M {
            let at = past(gate, yaw, beside);
            places.push((ground_at(world, steed, gate, at), yaw));
        }
        next = Some(*index);
    }
    places.extend(challenge.grid_pose(slot));
    places
}

/// Which way a vector points along the ground, if it does.
fn yaw_along(x: f32, z: f32) -> Option<f32> {
    (x * x + z * z > 1e-4).then(|| det::atan2(-x, -z))
}

/// The way one goes on from `gate`: as its plane faces, or towards `next`.
fn facing(gate: &Gate, next: Option<[f64; 3]>) -> Option<f32> {
    let along = match (gate.kind, next) {
        (GateKind::Plane { forward, .. }, _) => forward,
        (GateKind::Cylinder { .. }, Some(next)) => {
            let [x, y, z] = gate.centre;
            [next[0] - x, next[1] - y, next[2] - z]
        }
        (GateKind::Cylinder { .. }, None) => return None,
    };
    yaw_along(along[0] as f32, along[2] as f32)
}

/// In the middle of a round gate, or past the plane of another, and so far to the right of that.
fn past(gate: &Gate, yaw: f32, beside: f64) -> WorldPos {
    let mut at = gate.centre;
    if let GateKind::Plane { forward, .. } = gate.kind {
        let level = forward[0] * forward[0] + forward[2] * forward[2];
        // One that leans is passed at the ground, and a racer's height above it. One that lies flat
        // is passed by falling through.
        if level > 0.01 {
            let along = (PAST_M + TALL_M * forward[1].abs()) / level;
            at[0] += forward[0] * along;
            at[2] += forward[2] * along;
        }
    }
    let right = Quat::from_axis_angle(Vec3::UP, yaw).rotate(Vec3::X);
    at[0] += f64::from(right.x) * beside;
    at[2] += f64::from(right.z) * beside;
    WorldPos(euc_math::DVec3::new(at[0], at[1], at[2]))
}

/// The ground under `at`, which is as high as the middle of `gate`; `at` for a boat, or where there
/// is none. Racers, vehicles and what lies about are no ground.
fn ground_at(world: &World, steed: Entity, gate: &Gate, at: WorldPos) -> WorldPos {
    let floats = desc_of(world, steed).is_some_and(|desc| desc.wheel_count() == 0);
    let Some(physics) = world.resource::<PhysicsWorld>().filter(|_| !floats) else {
        return at;
    };
    let layer = model_of(world, steed).map(|model| model.collider().layer);
    let filter = match (layer, world.get::<MovementParams>(steed)) {
        (Some(layer), _) => QueryFilter::default().layers(physics.desc().matrix.row(layer)),
        (None, Some(params)) => params.pawn_filter(physics.body_of(steed)),
        (None, None) => QueryFilter::default(),
    };
    let half_height_m = match gate.kind {
        GateKind::Plane { half_height_m, .. } | GateKind::Cylinder { half_height_m, .. } => {
            half_height_m
        }
    };
    let loose = |entity: Option<Entity>| {
        entity.is_some_and(|entity| {
            let body = world.get::<RigidBody>(entity).map(|body| body.kind);
            world.get::<Vehicle>(entity).is_some()
                || world.get::<CharacterMovement>(entity).is_some()
                || body == Some(BodyKind::Dynamic)
        })
    };
    let mut hits = Vec::new();
    let mut under = |up: f64| {
        let down = up + half_height_m.min(100.0) + TALL_M;
        let ray = Ray::new(at.offset(Vec3::UP * up as f32), -Vec3::UP, down as f32);
        physics.query().raycast_all(&ray, &filter, &mut hits);
        let first = hits.iter().find(|hit| !loose(hit.entity));
        first
            .filter(|hit| hit.distance > 0.0)
            .map(|hit| hit.position)
    };
    under(0.1).or_else(|| under(TALL_M)).unwrap_or(at)
}

/// `race.hold`: see [`RACE_HOLD`].
fn hold(world: &mut World) {
    let Some((countdown, held)) = held(world) else {
        return;
    };
    let entrants = world
        .resource::<Race>()
        .map_or(0, |race| race.entrants.len());
    for slot in 0..entrants as u16 {
        let index = usize::from(slot);
        let Some(entrant) = race_of(world).map(|race| race.entrants[index]) else {
            return;
        };
        let stays = countdown && held && racing(world, slot);
        if !stays && !entrant.use_held {
            continue;
        }
        let Some(input) = world.get_mut::<PawnInput>(entrant.racer) else {
            continue;
        };
        let uses = input.0.actions.use_;
        if stays {
            input.0 = MoveIntent {
                look_yaw: input.0.look_yaw,
                look_pitch: input.0.look_pitch,
                ..MoveIntent::default()
            };
        } else {
            // The press that began before "go" gets nobody off.
            input.0.actions.use_ = false;
        }
        if let Some(race) = world.resource_mut::<Race>() {
            race.entrants[index].use_held = uses;
        }
    }
}

/// `race.hold_vehicles`: see [`RACE_HOLD_VEHICLES`].
fn hold_vehicles(world: &mut World) {
    if held(world) != Some((true, true)) {
        return;
    }
    let entrants = world
        .resource::<Race>()
        .map_or(0, |race| race.entrants.len());
    for slot in 0..entrants as u16 {
        let Some(steed) = race_of(world).and_then(|race| race.steed(slot)) else {
            continue;
        };
        if !racing(world, slot) {
            continue;
        }
        let gearbox = desc_of(world, steed).and_then(|desc| desc.gearbox.as_ref());
        let shifts = gearbox.is_some_and(|gearbox| !gearbox.automatic);
        if let Some(input) = world.get_mut::<VehicleInput>(steed) {
            let asked = *input;
            // Who shifts by hand may have a gear in by "go".
            let (clutch, gear_request) = if shifts {
                (asked.clutch, asked.gear_request)
            } else {
                (0.0, GearRequest::None)
            };
            *input = VehicleInput {
                brake: 1.0,
                handbrake: true,
                steer: asked.steer,
                clutch,
                gear_request,
                assists_override: asked.assists_override,
                ..VehicleInput::default()
            };
        }
    }
}

/// Whether the countdown is on, and whether the race holds its racers in it; `None` without a race.
fn held(world: &World) -> Option<(bool, bool)> {
    let race = race_of(world)?;
    let countdown = active(world)?.run.phase() == RunPhase::Countdown;
    Some((countdown, race.rules.start == RaceStart::Held))
}

fn racing(world: &World, slot: u16) -> bool {
    let active = active(world);
    active.is_some_and(|active| active.run.status(slot) == Some(RacerStatus::Racing))
}

fn before_respawn(world: &mut World) {
    let entrants = world
        .resource::<Race>()
        .map_or(0, |race| race.entrants.len());
    for slot in 0..entrants as u16 {
        let steed = race_of(world).and_then(|race| race.steed(slot));
        let was = steed.and_then(|steed| position_of(world, steed));
        if let Some(race) = world.resource_mut::<Race>() {
            race.entrants[usize::from(slot)].was = was;
        }
    }
}

/// `race.follow`: see [`RACE_FOLLOW`].
fn follow(world: &mut World) {
    let Some(rules) = race_of(world).map(|race| race.rules) else {
        return;
    };
    let entrants = world
        .resource::<Race>()
        .map_or(0, |race| race.entrants.len());
    for slot in 0..entrants as u16 {
        let index = usize::from(slot);
        let Some(mut entrant) = race_of(world).map(|race| race.entrants[index]) else {
            return;
        };
        if !racing(world, slot) {
            continue;
        }
        let now = position_of(world, entrant.steed());
        if let Some(now) = now {
            if entrant.was.is_some_and(|was| was != now) {
                jumped(world, slot, now);
            }
            if position_of(world, entrant.racer).is_some() {
                write_racer(world, entrant.racer, slot, now);
            }
        }
        entrant.off = if off(world, &entrant) {
            entrant.off + 1
        } else {
            0
        };
        if let Some(race) = world.resource_mut::<Race>() {
            race.entrants[index] = entrant;
        }
        if let Some(rule) = out_by(world, &rules, slot, &entrant, now)
            && let Some(active) = world.resource_mut::<ActiveChallenge>()
        {
            active.run.fail(slot, rule);
        }
    }
}

/// Not on what it started on; for one on foot, on anything.
fn off(world: &World, entrant: &Entrant) -> bool {
    let riding = world.get::<Riding>(entrant.racer);
    let on = riding.filter(|r| r.phase == RidePhase::Seated && !r.thrown());
    on.map(|riding| riding.mount) != entrant.mount.map(|(mount, _)| mount)
}

fn out_by(
    world: &World,
    rules: &RaceRules,
    slot: u16,
    entrant: &Entrant,
    now: Option<WorldPos>,
) -> Option<QuestKey> {
    if position_of(world, entrant.racer).is_none() {
        return Some(GONE);
    }
    if rules.wreck_is_out && is_wreck(world, entrant) {
        return Some(WRECK);
    }
    let run = &active(world)?.run;
    let hz = f64::from(run.tick_hz());
    if rules
        .off_for_s
        .is_some_and(|most| entrant.off as f64 > most * hz)
    {
        return Some(LEFT);
    }
    let RaceStart::Free { false_start_m } = rules.start else {
        return None;
    };
    let (slot_at, _) = run.challenge().grid_pose(slot)?;
    let (now, slot_at) = (now?.0, slot_at.0);
    let (x, z) = (now.x - slot_at.x, now.z - slot_at.z);
    let early = run.phase() == RunPhase::Countdown && x * x + z * z > false_start_m * false_start_m;
    early.then_some(FALSE_START)
}

/// Its vehicle blew up, or its mount died or is gone.
fn is_wreck(world: &World, entrant: &Entrant) -> bool {
    let steed = entrant.steed();
    let damage = world.get::<VehicleDamage>(steed);
    let life = world.get::<DamageTaker>(steed);
    let died = life.is_some_and(|taker| taker.state == LifeState::Dead);
    position_of(world, steed).is_none()
        || damage.is_some_and(|damage| damage.phase() == DamagePhase::Exploded)
        || (entrant.mount.is_some() && died)
}
