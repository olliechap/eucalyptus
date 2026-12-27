//! GAME-74: races with pawns, vehicles and ridden animals, on physics: the grid, the countdown,
//! the rules, the way back to the last gate, and a load in the middle.

use std::f32::consts::PI;
use std::sync::Arc;

use euc_animation::{AnimationPlugin, RiderSeat};
use euc_asset_db::AssetId;
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, SystemDesc, World, WorldDesc};
use euc_gameplay::harness::{wp, GreyboxBuilder};
use euc_gameplay::{
    change_seat, place_pawn, request_dismount, seats_of, spawn_player, start_mount,
    CharacterMovement, CombatPlugin, ControllerInput, ControllerKind, GameplayPlugin, Interactor,
    MountRefusal, MountSeat, Mountable, MoveIntent, MovementParams, NetworkedSeats, PlayerId,
    RespawnPoint, RespawnRequest, RespawnRules, RidePhase, Riding, SaveParticipant, SeatFit,
};
use euc_math::{Quat, Transform, Vec2, Vec3, WorldPos};
use euc_narrative::challenge::{
    add_challenge_system, start_challenge, ActiveChallenge, ActiveChallengeSaves, Challenge,
    ChallengeRun, ChallengeSource, GateOrder, GateShape, GateSource, GridSlot, OutReason, Racer,
    RacerStatus, RunPhase, Scoring, WinCondition, CHALLENGE_SYSTEM, CHALLENGE_VERSION,
};
use euc_narrative::race::{
    add_race_systems, leave_race, reset_racer, resume_race, start_race, Race, RaceError, RaceRules,
    RaceStart, FALSE_START, GONE, LEFT, RACE_FOLLOW, RACE_HOLD, RACE_HOLD_VEHICLES, WRECK,
};
use euc_physics::{
    drawn_snaps, PhysicsPlugin, PhysicsWorldDesc, PreviousTransform, SimJobs, WorldTransform,
    SYNC_OUT,
};
use euc_reflect::LocKey;
use euc_vehicles::{
    damage_vehicle, examples, place_vehicle, spawn_vehicle, DamageComponentDesc, DamagePart,
    GearRequest, Vehicle, VehicleDesc, VehicleEvent, VehicleInput, VehicleModel, VehicleModels,
    VehiclePlace, VehicleSpawn, VehiclesPlugin, Wheels,
};

const HZ: u32 = 60;

struct Track {
    world: World,
    models: u128,
    players: Vec<(Entity, Entity)>,
}

/// Tiles of 100 m whose top is at 0, but for a hole 30 m long where `gap` begins.
fn road(gap: Option<f64>) -> GreyboxBuilder {
    let mut ground = GreyboxBuilder::new();
    let ends = match gap {
        Some(gap) => vec![(-300.0, gap - 30.0), (gap, 100.0)],
        None => vec![(-300.0, 100.0)],
    };
    for (from, to) in ends {
        ground = ground.block(wp(-100.0, -2.0, from), wp(100.0, 0.0, to), 0);
    }
    ground
}

impl Track {
    fn new() -> Self {
        Self::on(&road(None), 0, true)
    }

    fn on(ground: &GreyboxBuilder, workers: usize, vehicles_first: bool) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Deterministic);
        world.insert_resource(SimJobs::new(workers));
        let physics = PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        };
        PhysicsPlugin::new(physics).install(&mut world).unwrap();
        let respawn = RespawnRules {
            kill_height: -100.0,
        };
        let gameplay = GameplayPlugin { respawn };
        if vehicles_first {
            VehiclesPlugin.install(&mut world).unwrap();
            gameplay.install(&mut world).unwrap();
            add_race_systems(&mut world);
        } else {
            add_race_systems(&mut world);
            gameplay.install(&mut world).unwrap();
            VehiclesPlugin.install(&mut world).unwrap();
        }
        AnimationPlugin::default().install(&mut world);
        CombatPlugin.install(&mut world);
        ground.spawn(&mut world);
        // What is spawned is in the scene from the next tick.
        world.run_schedule();
        Self {
            world,
            models: 0,
            players: Vec::new(),
        }
    }

    fn vehicle(&mut self, desc: &VehicleDesc, x: f64, z: f64) -> Entity {
        self.models += 1;
        let id = AssetId(self.models);
        let models = self.world.resource_mut::<VehicleModels>().unwrap();
        models.insert(id, VehicleModel::new(desc.clone()).unwrap());
        let vehicle = spawn_vehicle(&mut self.world, &VehicleSpawn::at(id, wp(x, 1.0, z))).unwrap();
        let seats = seats_of(desc, &SeatFit::default());
        self.world.insert(vehicle, seats).unwrap();
        vehicle
    }

    fn pawn(&mut self, x: f64, z: f64) -> Entity {
        let id = PlayerId(self.players.len() as u64 + 1);
        let (params, kind) = (MovementParams::default(), ControllerKind::LocalHuman);
        let (controller, pawn) =
            spawn_player(&mut self.world, id, kind, params, wp(x, 0.0, z), 0.0).unwrap();
        self.world.insert(pawn, Interactor::default()).unwrap();
        self.players.push((controller, pawn));
        pawn
    }

    /// A pawn that others ride, without a rig.
    fn horse(&mut self, x: f64, z: f64) -> Entity {
        let horse = self.pawn(x, z);
        self.players.pop();
        let seat = MountSeat {
            drives: true,
            ..MountSeat::on_entity(Transform {
                translation: Vec3::UP,
                ..Transform::IDENTITY
            })
        };
        let exits = vec![Vec3::X * 1.5, Vec3::X * -1.5];
        let mountable = Mountable::new(vec![seat], exits);
        self.world.insert(horse, mountable).unwrap();
        horse
    }

    /// A vehicle or a horse with a driver.
    fn driven(&mut self, steed: Entity) -> Entity {
        let at = self.at(steed).position.0;
        let pawn = self.pawn(at.x - 3.0, at.z);
        let seated = start_mount(&mut self.world, pawn, steed);
        assert_eq!(seated, Ok(RidePhase::Seated));
        self.steps(15);
        pawn
    }

    /// A car and who drives it.
    fn car(&mut self, x: f64, z: f64) -> (Entity, Entity) {
        let car = self.vehicle(&examples::hatchback().unwrap(), x, z);
        self.steps(2);
        (car, self.driven(car))
    }

    fn at(&self, entity: Entity) -> WorldTransform {
        *self.world.get::<WorldTransform>(entity).unwrap()
    }

    fn intent(&mut self, pawn: Entity, intent: MoveIntent) {
        let player = self.players.iter().find(|(_, p)| *p == pawn).unwrap();
        let _ = self.world.insert(player.0, ControllerInput(intent));
    }

    fn input(&mut self, vehicle: Entity, input: VehicleInput) {
        *self.world.get_mut::<VehicleInput>(vehicle).unwrap() = input;
    }

    fn steps(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.world.run_schedule();
        }
    }

    /// Goes to `(x, z)` in one tick, through whatever gates are on the way.
    fn go(&mut self, steed: Entity, x: f64, z: f64) {
        if self.world.get::<VehicleInput>(steed).is_some() {
            let place = VehiclePlace {
                vehicle: steed,
                at: wp(x, 0.0, z),
                yaw: 0.0,
            };
            place_vehicle(&mut self.world, place).unwrap();
        } else {
            place_pawn(&mut self.world, steed, wp(x, 0.0, z), 0.0);
        }
        self.steps(1);
    }

    fn run(&self) -> &ChallengeRun {
        &self.world.resource::<ActiveChallenge>().unwrap().run
    }

    fn start(&mut self, course: &ChallengeSource, racers: &[Entity]) {
        let run = run(course, racers.len() as u16);
        start_race(&mut self.world, run, racers, &RaceRules::default()).unwrap();
    }

    /// Up to "go".
    fn count_down(&mut self) {
        while self.run().phase() == RunPhase::Countdown {
            self.steps(1);
        }
    }

    fn out_by(&self, slot: u16) -> Option<OutReason> {
        match self.run().status(slot) {
            Some(RacerStatus::Out { reason, .. }) => Some(reason),
            _ => None,
        }
    }

    fn off_seat(&self, rider: Entity) -> f32 {
        let riding = self.world.get::<Riding>(rider).expect("rides");
        assert_eq!(riding.phase, RidePhase::Seated);
        let mountable = self.world.get::<Mountable>(riding.mount).unwrap();
        let seat = mountable.seats[usize::from(riding.seat)].offset.translation;
        let at = self.at(riding.mount);
        let seat = at.position.offset(at.rotation.rotate(seat));
        self.at(rider).position.relative_to(seat).length()
    }
}

fn gate(x: f64, z: f64) -> GateSource {
    GateSource {
        position: [x, 2.0, z],
        shape: GateShape::Plane {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            half_width_m: 8.0,
            half_height_m: 3.0,
        },
        bonus_s: 0.0,
        next: Vec::new(),
        points: 0,
    }
}

fn round(x: f64, z: f64) -> GateSource {
    GateSource {
        shape: GateShape::Cylinder {
            radius_m: 5.0,
            half_height_m: 3.0,
        },
        ..gate(x, z)
    }
}

/// Eight slots in two rows, the even ones to the left, 8 m apart.
fn course(gates: Vec<GateSource>) -> ChallengeSource {
    let slot = |i: usize| GridSlot {
        position: [
            if i.is_multiple_of(2) { -3.0 } else { 3.0 },
            0.0,
            8.0 * (i / 2) as f64,
        ],
        yaw_deg: 0.0,
    };
    ChallengeSource {
        version: CHALLENGE_VERSION,
        name: "test.race".into(),
        title: LocKey(9),
        order: GateOrder::Sequential,
        laps: 1,
        gates,
        grid: (0..8).map(slot).collect(),
        countdown_s: 1.0,
        time_limit_s: None,
        leash: None,
        win: WinCondition::Finish,
        tiers: Vec::new(),
        rewards: Vec::new(),
        on_win: None,
        on_lose: None,
        scoring: Scoring::Time,
        pickups: Vec::new(),
    }
}

/// Three gates, 40 m apart, straight ahead.
fn straight() -> ChallengeSource {
    course((1..=3).map(|i| gate(0.0, -40.0 * f64::from(i))).collect())
}

fn run(course: &ChallengeSource, racers: u16) -> ChallengeRun {
    ChallengeRun::new(Arc::new(course.cook().unwrap()), racers, 0, HZ).unwrap()
}

fn level(a: WorldPos, b: WorldPos) -> f32 {
    let away = a.relative_to(b);
    (away.x * away.x + away.z * away.z).sqrt()
}

fn yaw(turned: Quat) -> f32 {
    let ahead = turned.rotate(-Vec3::Z);
    (-ahead.x).atan2(-ahead.z)
}

fn flat_out() -> VehicleInput {
    VehicleInput {
        throttle: 1.0,
        ..VehicleInput::default()
    }
}

#[test]
fn the_names_and_the_order_hold() {
    let track = Track::new();
    let order = track.world.planned_order(ScheduleLabel::Tick);
    let at = |name: &str| order.iter().position(|n| *n == name).expect(name);
    let before = [
        ("gameplay.controllers", RACE_HOLD),
        (RACE_HOLD, "gameplay.riders"),
        ("gameplay.vehicle_seats", RACE_HOLD_VEHICLES),
        ("gameplay.warped_starts", RACE_HOLD_VEHICLES),
        (RACE_HOLD_VEHICLES, "vehicles.lod"),
        (SYNC_OUT, RACE_FOLLOW),
        ("vehicles.damage", RACE_FOLLOW),
        ("gameplay.respawn", RACE_FOLLOW),
        (RACE_FOLLOW, CHALLENGE_SYSTEM),
        (CHALLENGE_SYSTEM, "gameplay.saves"),
    ];
    for (first, second) in before {
        assert!(at(first) < at(second), "{first} before {second}");
    }
    // A game that added the challenge alone, before physics, gets this tick's places too.
    let mut world = World::new(WorldDesc::default());
    add_challenge_system(&mut world);
    let physics = PhysicsPlugin::new(PhysicsWorldDesc::default());
    physics.install(&mut world).unwrap();
    let order = world.planned_order(ScheduleLabel::Tick);
    let at = |name: &str| order.iter().position(|n| *n == name).expect(name);
    assert!(at(SYNC_OUT) < at(CHALLENGE_SYSTEM));
}

#[test]
fn everybody_stands_on_the_grid_at_once() {
    let mut track = Track::new();
    let mut source = straight();
    for (slot, degrees) in source.grid.iter_mut().zip([0.0, 10.0, -20.0, 0.0, 170.0]) {
        slot.yaw_deg = degrees;
    }
    // The first two change places; the third lies on its side.
    let first = track.vehicle(&examples::hatchback().unwrap(), 3.0, 0.0);
    let second = track.vehicle(&examples::sports_car().unwrap(), -3.0, 0.0);
    let bike = track.vehicle(&examples::motorbike().unwrap(), 40.0, 0.0);
    let suv = track.vehicle(&examples::suv().unwrap(), 50.0, 0.0);
    let bicycle = track.vehicle(&examples::bicycle().unwrap(), 60.0, 0.0);
    let horse = track.horse(70.0, 0.0);
    track.steps(2);
    let mut racers = Vec::new();
    for steed in [first, second, bike, suv, bicycle, horse] {
        racers.push((track.driven(steed), steed));
    }
    let passenger = track.pawn(53.0, 0.0);
    start_mount(&mut track.world, passenger, suv).unwrap();
    track.steps(15);
    let foot = track.pawn(75.0, 0.0);
    // Without a driver: the game's own.
    let truck = track.vehicle(&examples::hatchback().unwrap(), 80.0, 0.0);
    racers.extend([(foot, foot), (truck, truck)]);
    track.steps(5);
    for (racer, steed) in &racers {
        PreviousTransform::track(&mut track.world, *racer);
        PreviousTransform::track(&mut track.world, *steed);
    }
    let cuts: Vec<u32> = racers
        .iter()
        .map(|(_, steed)| drawn_snaps(&track.world, *steed))
        .collect();
    let names: Vec<Entity> = racers.iter().map(|(racer, _)| *racer).collect();
    track.start(&source, &names);
    let challenge = track.run().challenge().clone();
    for ticks in [0, 1, 30] {
        track.steps(ticks);
        for (slot, (racer, steed)) in (0u16..).zip(&racers) {
            let (at, faces) = challenge.grid_pose(slot).unwrap();
            let is = track.at(*steed);
            let off = level(is.position, at);
            assert!(off < 0.05, "slot {slot} after {ticks}: {off} m off");
            let turned = (yaw(is.rotation) - faces).abs() % (2.0 * PI);
            assert!(turned.min(2.0 * PI - turned) < 0.02, "slot {slot}");
            let snaps = drawn_snaps(&track.world, *steed);
            assert_eq!(snaps, cuts[usize::from(slot)] + 1, "one cut, slot {slot}");
            if racer != steed {
                assert!(track.off_seat(*racer) < 0.02, "slot {slot} in its seat");
                let seat = track.world.get::<RiderSeat>(*racer).unwrap();
                assert_eq!(seat.blend_s, 0.0, "slot {slot} does not ease on");
            }
        }
        assert!(track.off_seat(passenger) < 0.02, "the passenger came along");
    }
    let race = track.world.resource::<Race>().unwrap();
    assert_eq!(
        (race.racer(0), race.steed(0)),
        (Some(names[0]), Some(first))
    );
    assert_eq!(race.racer(8), None);
}

#[test]
fn nobody_moves_before_go_and_everybody_after() {
    let mut track = Track::new();
    let mut source = straight();
    source.countdown_s = 3.0;
    let (car, driver) = track.car(0.0, 0.0);
    let bike = track.vehicle(&examples::motorbike().unwrap(), 10.0, 0.0);
    let bot = track.vehicle(&examples::hatchback().unwrap(), 20.0, 0.0);
    let horse = track.horse(30.0, 0.0);
    track.steps(2);
    let biker = track.driven(bike);
    let rider = track.driven(horse);
    let foot = track.pawn(40.0, 0.0);
    // A driver of the game's own that writes as late as it can.
    let desc = SystemDesc {
        name: "test.bot",
        reads: &[],
        writes: &[],
    };
    let writes = move |world: &mut World| {
        *world.get_mut::<VehicleInput>(bot).unwrap() = flat_out();
    };
    track
        .world
        .add_system_between("gameplay.vehicle_seats", RACE_HOLD_VEHICLES, desc, writes);
    let racers = [driver, biker, bot, rider, foot];
    let steeds = [car, bike, bot, horse, foot];
    track.start(&source, &racers);
    let stood: Vec<WorldPos> = steeds.iter().map(|s| track.at(*s).position).collect();
    let mut pushes = MoveIntent {
        move_axis: Vec2::new(0.0, 1.0),
        look_yaw: 0.3,
        sprint: true,
        ..MoveIntent::default()
    };
    pushes.actions.use_ = true;
    let first_gear = VehicleInput {
        gear_request: GearRequest::Set(1),
        ..flat_out()
    };
    let mut ticks = 0;
    let mut go = 0;
    let mut moved = [0; 5];
    while ticks < go + 60 {
        for pawn in [driver, biker, rider, foot] {
            track.intent(pawn, pushes);
        }
        track.input(car, flat_out());
        track.input(bike, first_gear);
        track.steps(1);
        ticks += 1;
        if track.run().phase() == RunPhase::Countdown {
            go = ticks + 1;
        }
        for (i, steed) in steeds.iter().enumerate() {
            let way = level(track.at(*steed).position, stood[i]);
            if ticks <= go {
                assert!(way < 0.05, "racer {i} moved {way} m at tick {ticks}");
            } else if moved[i] == 0 && way > 0.05 {
                moved[i] = ticks - go;
            }
        }
    }
    assert_eq!(go, 181, "3 s and the tick of go");
    for pawn in [driver, biker, rider] {
        let seated = track.world.get::<Riding>(pawn).map(|r| r.phase);
        assert_eq!(
            seated,
            Some(RidePhase::Seated),
            "a held use gets nobody off"
        );
    }
    assert!(moved.iter().all(|at| (1..=30).contains(at)), "{moved:?}");
    // Let go and pressed again, it does.
    track.intent(rider, MoveIntent::default());
    track.steps(2);
    let mut press = MoveIntent::default();
    press.actions.use_ = true;
    track.intent(rider, press);
    track.steps(2);
    assert!(
        track.world.get::<Riding>(rider).is_none(),
        "off by a new use"
    );
}

#[test]
fn a_held_car_goes_as_soon_as_one_that_stood() {
    let goes_after = |held: bool| {
        let mut track = Track::new();
        let (car, driver) = track.car(0.0, 0.0);
        track.start(&straight(), &[driver]);
        if held {
            while track.run().phase() == RunPhase::Countdown {
                track.input(car, flat_out());
                track.steps(1);
            }
        } else {
            track.count_down();
            track.input(car, VehicleInput::default());
            track.steps(5);
        }
        let from = track.at(car).position;
        (1..100)
            .find(|_| {
                track.input(car, flat_out());
                track.steps(1);
                level(track.at(car).position, from) > 0.1
            })
            .unwrap()
    };
    let (held, stood): (i32, i32) = (goes_after(true), goes_after(false));
    assert!(held <= stood + 1, "{held} ticks against {stood}");
}

#[test]
fn a_false_start_is_out_and_a_jump_on_the_spot_is_not() {
    let mut track = Track::new();
    let (foot, stands) = (track.pawn(20.0, 0.0), track.pawn(30.0, 0.0));
    let rules = RaceRules {
        start: RaceStart::Free { false_start_m: 2.0 },
        ..RaceRules::default()
    };
    let start = run(&straight(), 2);
    start_race(&mut track.world, start, &[foot, stands], &rules).unwrap();
    track.go(foot, -3.0, -1.9);
    track.go(stands, 3.0, 0.0);
    let up = track.at(stands).position.offset(Vec3::UP * 3.0);
    place_pawn(&mut track.world, stands, up, 0.0);
    track.steps(1);
    assert_eq!(track.out_by(0), None);
    track.go(foot, -3.0, -2.5);
    assert_eq!(track.out_by(0), Some(OutReason::Rule(FALSE_START)));
    track.count_down();
    track.go(stands, 3.0, -20.0);
    assert_eq!(track.out_by(1), None, "after go everybody may go");
}

/// Two bots steer for their next gates to the end; the bytes of the result.
fn bots_race(workers: usize, vehicles_first: bool) -> (Vec<u8>, Vec<u16>) {
    let mut track = Track::on(&road(None), workers, vehicles_first);
    let cars = [
        track.vehicle(&examples::hatchback().unwrap(), 30.0, 0.0),
        track.vehicle(&examples::sports_car().unwrap(), 40.0, 0.0),
    ];
    track.steps(2);
    let source = course(vec![gate(0.0, -40.0), gate(6.0, -80.0), gate(0.0, -130.0)]);
    track.start(&source, &cars);
    for _ in 0..1500 {
        for (slot, car) in (0u16..).zip(cars) {
            let Some(next) = track.run().next_gate(slot) else {
                continue;
            };
            let [x, _, z] = track.run().challenge().gates()[next as usize].centre;
            let is = track.at(car);
            let to = is
                .rotation
                .inverse()
                .rotate(wp(x, 0.0, z).relative_to(is.position));
            let input = VehicleInput {
                throttle: 0.5,
                steer: (2.0 * to.x / to.length()).clamp(-1.0, 1.0),
                ..VehicleInput::default()
            };
            track.input(car, input);
        }
        track.steps(1);
        if track.run().phase() == RunPhase::Ended {
            break;
        }
    }
    let result = track.run().result().expect("everybody gets there");
    let mut places: Vec<(u32, u16)> = (0..2)
        .map(|slot| match track.run().status(slot) {
            Some(RacerStatus::Finished { place, .. }) => (place, slot),
            other => panic!("slot {slot}: {other:?}"),
        })
        .collect();
    places.sort_unstable();
    (
        result.to_bytes(),
        places.into_iter().map(|(_, s)| s).collect(),
    )
}

#[test]
fn a_race_ends_the_same_on_any_workers_and_in_any_order_of_plugins() {
    let (bytes, places) = bots_race(0, true);
    assert_eq!(places, [1, 0], "the sports car first");
    for (workers, vehicles_first) in [(1, true), (4, true), (14, true), (4, false)] {
        assert_eq!(bots_race(workers, vehicles_first).0, bytes, "{workers}");
    }
}

/// Its tank burns, and it blows up 8 s later.
fn burn(world: &mut World, vehicle: Entity) {
    let model = world.get::<Vehicle>(vehicle).unwrap().model;
    let model = world.resource::<VehicleModels>().unwrap().get(model);
    let tank = model.unwrap().damage_component("fuel_tank").unwrap();
    damage_vehicle(world, vehicle, tank, 1.0e6, None).unwrap();
}

#[test]
fn wrecks_and_whoever_is_gone_are_out() {
    let mut track = Track::new();
    let (wrecked, a) = track.car(20.0, 0.0);
    let (taken, b) = track.car(30.0, 0.0);
    let (_, c) = track.car(40.0, 0.0);
    let (_, d) = track.car(50.0, 0.0);
    track.start(&straight(), &[a, b, c, d]);
    track.count_down();
    burn(&mut track.world, wrecked);
    track.steps(600);
    track.world.despawn(taken).unwrap();
    track.world.despawn(c).unwrap();
    track.steps(2);
    assert_eq!(track.out_by(0), Some(OutReason::Rule(WRECK)));
    assert_eq!(track.out_by(1), Some(OutReason::Rule(WRECK)));
    assert_eq!(track.out_by(2), Some(OutReason::Rule(GONE)));
    assert_eq!(track.out_by(3), None);
    assert_eq!(track.run().phase(), RunPhase::Running);
}

#[test]
fn whoever_is_off_too_long_is_out_and_the_last_one_ends_it() {
    let mut track = Track::new();
    let (car, driver) = track.car(20.0, 0.0);
    let (_, other) = track.car(30.0, 0.0);
    let mut source = straight();
    source.countdown_s = 60.0;
    track.start(&source, &[driver, other]);
    track.steps(1);
    request_dismount(&mut track.world, driver, None).unwrap();
    track.steps(9 * HZ as usize);
    assert_eq!(track.out_by(0), None, "9 s off");
    start_mount(&mut track.world, driver, car).unwrap();
    track.steps(HZ as usize);
    request_dismount(&mut track.world, driver, None).unwrap();
    track.steps(9 * HZ as usize);
    assert_eq!(track.out_by(0), None, "and 9 s again");
    track.steps(2 * HZ as usize);
    assert_eq!(track.out_by(0), Some(OutReason::Rule(LEFT)));
    assert_eq!(track.run().phase(), RunPhase::Countdown);
    request_dismount(&mut track.world, other, None).unwrap();
    track.steps(11 * HZ as usize);
    assert_eq!(track.out_by(1), Some(OutReason::Rule(LEFT)));
    assert_eq!(track.run().phase(), RunPhase::Ended, "nobody is left");
}

#[test]
fn a_reset_goes_back_to_the_last_gate_and_takes_none() {
    let mut track = Track::new();
    let bike = track.vehicle(&examples::motorbike().unwrap(), 20.0, 0.0);
    track.steps(2);
    let biker = track.driven(bike);
    let mut source = straight();
    source.laps = 2;
    track.start(&source, &[biker]);
    track.count_down();
    // Before the first gate: the grid.
    track.go(bike, 0.0, -20.0);
    reset_racer(&mut track.world, 0).unwrap();
    assert!(level(track.at(bike).position, wp(-3.0, 0.0, 0.0)) < 0.05);
    track.go(bike, 0.0, -20.0);
    track.go(bike, 0.0, -50.0);
    track.go(bike, 0.0, -90.0);
    assert_eq!(track.run().route(0), [0, 1]);
    // Its rider is off, and it lies on its side beyond the next gate's line, beside the gate.
    request_dismount(&mut track.world, biker, None).unwrap();
    let lies = WorldTransform {
        position: wp(20.0, 0.5, -150.0),
        rotation: Quat::from_axis_angle(Vec3::Z, 1.5),
    };
    track.world.insert(bike, lies).unwrap();
    track.steps(120);
    assert!(track.world.get::<Wheels>(bike).unwrap().has_fallen());
    PreviousTransform::track(&mut track.world, bike);
    let cuts = drawn_snaps(&track.world, bike);
    reset_racer(&mut track.world, 0).unwrap();
    track.input(
        bike,
        VehicleInput {
            brake: 1.0,
            ..VehicleInput::default()
        },
    );
    track.steps(30);
    let is = track.at(bike);
    assert!(is.position.0.z < -80.45, "past the gate: {:?}", is.position);
    assert!(level(is.position, wp(0.0, 0.0, -80.5)) < 0.1);
    assert!(yaw(is.rotation).abs() < 0.02);
    assert!(is.rotation.rotate(Vec3::Y).y > 0.99, "it stands");
    assert_eq!(drawn_snaps(&track.world, bike), cuts + 1);
    assert!(track.off_seat(biker) < 0.05, "its rider sits on it");
    assert_eq!(track.run().route(0), [0, 1], "no gate on the way");
    track.go(bike, 0.0, -130.0);
    assert_eq!(track.run().route(0), [0, 1, 2], "the next still counts");
    // The lap is closed. Back at the last gate, and round again.
    track.go(bike, 30.0, 10.0);
    reset_racer(&mut track.world, 0).unwrap();
    assert!(level(track.at(bike).position, wp(0.0, 0.0, -120.5)) < 0.05);
    track.steps(1);
    track.go(bike, 30.0, 10.0);
    track.go(bike, 0.0, 10.0);
    track.go(bike, 0.0, -130.0);
    assert!(track.run().phase() == RunPhase::Ended, "both laps");
}

#[test]
fn a_reset_finds_its_way_on_every_course() {
    // One gate, twice.
    let mut track = Track::new();
    let foot = track.pawn(20.0, 0.0);
    let mut one = course(vec![round(0.0, -40.0)]);
    one.laps = 2;
    track.start(&one, &[foot]);
    track.count_down();
    track.go(foot, 0.0, -40.0);
    track.go(foot, 0.0, -60.0);
    reset_racer(&mut track.world, 0).unwrap();
    track.steps(2);
    assert!(level(track.at(foot).position, wp(0.0, 0.0, -40.0)) < 0.05);
    assert_eq!(track.run().route(0), [0], "it stands in the gate");
    // A branch: back at the one it took, facing on.
    let mut fork = course(vec![
        round(0.0, -40.0),
        round(-30.0, -80.0),
        round(30.0, -80.0),
        round(60.0, -80.0),
    ]);
    fork.gates[0].next = vec![1, 2];
    fork.gates[1].next = vec![3];
    track.start(&fork, &[foot]);
    track.count_down();
    track.go(foot, 0.0, -40.0);
    track.go(foot, 30.0, -80.0);
    track.go(foot, 30.0, -120.0);
    reset_racer(&mut track.world, 0).unwrap();
    track.steps(2);
    let is = track.at(foot);
    assert!(level(is.position, wp(30.0, 0.0, -80.0)) < 0.05);
    assert!((yaw(is.rotation) + 0.5 * PI).abs() < 0.02, "towards gate 3");
    assert_eq!(track.run().route(0), [0, 2]);
    // Any order: the gates already taken do not count again.
    let mut any = course(vec![gate(0.0, -40.0), gate(0.0, -80.0), gate(0.0, -120.0)]);
    any.order = GateOrder::AnyOrder;
    track.start(&any, &[foot]);
    track.count_down();
    track.go(foot, 20.0, -70.0);
    track.go(foot, 0.0, -70.0);
    track.go(foot, 0.0, -90.0);
    track.go(foot, 20.0, 5.0);
    reset_racer(&mut track.world, 0).unwrap();
    track.steps(2);
    assert!(level(track.at(foot).position, wp(0.0, 0.0, -80.5)) < 0.05);
    assert_eq!(track.run().route(0), [1]);
}

#[test]
fn where_there_is_no_ground_or_no_room_it_is_put_elsewhere() {
    // The second gate is over a hole 30 m long.
    let mut track = Track::on(&road(Some(-65.0)), 0, true);
    let (car, driver) = track.car(20.0, 0.0);
    let (block, other) = track.car(30.0, 0.0);
    let source = course(vec![gate(0.0, -40.0), gate(0.0, -80.0), gate(0.0, -120.0)]);
    track.start(&source, &[driver, other]);
    track.count_down();
    track.go(car, 0.0, -50.0);
    let over = WorldTransform {
        position: wp(0.0, 1.0, -82.0),
        rotation: Quat::IDENTITY,
    };
    track.world.insert(car, over).unwrap();
    track.steps(1);
    assert_eq!(track.run().route(0), [0, 1]);
    track.steps(30);
    reset_racer(&mut track.world, 0).unwrap();
    track.steps(1);
    let at = track.at(car).position;
    assert!(level(at, wp(0.0, 0.0, -40.5)) < 0.05, "{at:?}");
    assert_eq!(
        track.run().route(0),
        [0, 1],
        "the gate it lost still counts"
    );
    // Another stands there.
    track.go(car, 20.0, -50.0);
    track.go(block, 0.0, -40.5);
    reset_racer(&mut track.world, 0).unwrap();
    let at = track.at(car).position;
    assert!(level(at, wp(3.0, 0.0, -40.5)) < 0.05, "{at:?}");
}

#[test]
fn with_no_room_anywhere_nothing_changes() {
    let mut track = Track::new();
    let foot = track.pawn(20.0, 0.0);
    let mut source = straight();
    source.grid.truncate(1);
    track.start(&source, &[foot]);
    track.count_down();
    track.go(foot, 30.0, 0.0);
    let wall = GreyboxBuilder::new().block(wp(-10.0, 0.0, -5.0), wp(0.0, 6.0, 5.0), 0);
    wall.spawn(&mut track.world);
    track.steps(2);
    let before = track.at(foot);
    let refused = reset_racer(&mut track.world, 0);
    assert_eq!(refused, Err(RaceError::NoRoom(0)));
    assert_eq!(track.at(foot), before);
}

#[test]
fn a_respawn_takes_no_gate_on_the_way() {
    let mut track = Track::new();
    let foot = track.pawn(20.0, 0.0);
    track.start(&straight(), &[foot]);
    track.count_down();
    track.go(foot, 0.0, -10.0);
    let point = track.world.get_mut::<RespawnPoint>(foot).unwrap();
    point.position = wp(0.0, 0.0, -60.0);
    track.world.insert(foot, RespawnRequest).unwrap();
    track.steps(2);
    assert!(level(track.at(foot).position, wp(0.0, 0.0, -60.0)) < 0.05);
    assert!(
        track.run().route(0).is_empty(),
        "past gate 0, and not through"
    );
    // From there on it walks: back, and through.
    track.go(foot, 20.0, -60.0);
    track.go(foot, 20.0, -20.0);
    track.go(foot, 0.0, -20.0);
    track.go(foot, 0.0, -50.0);
    assert_eq!(track.run().route(0), [0]);
}

#[test]
fn a_ghost_of_a_run_with_resets_has_its_splits() {
    let mut track = Track::new();
    let foot = track.pawn(20.0, 0.0);
    let source = straight();
    let mut recorded = run(&source, 1);
    recorded.record_ghost(0).unwrap();
    let rules = RaceRules::default();
    start_race(&mut track.world, recorded, &[foot], &rules).unwrap();
    track.count_down();
    track.go(foot, 0.0, -30.0);
    track.go(foot, 0.0, -50.0);
    // Past the other gates, beside them.
    track.go(foot, 30.0, -50.0);
    track.go(foot, 30.0, -200.0);
    reset_racer(&mut track.world, 0).unwrap();
    track.steps(3);
    track.go(foot, 0.0, -90.0);
    track.go(foot, 30.0, -130.0);
    reset_racer(&mut track.world, 0).unwrap();
    track.steps(3);
    track.go(foot, 0.0, -130.0);
    assert_eq!(track.run().phase(), RunPhase::Ended);
    let result = track.run().result().unwrap();
    let ghost = track.run().ghost(0).unwrap();
    assert_eq!(track.run().route(0), [0, 1, 2]);
    let mut again = run(&source, 2);
    again.race_ghost(1, Arc::new(ghost)).unwrap();
    start_race(&mut track.world, again, &[foot], &rules).unwrap();
    track.count_down();
    while track.run().status(1) == Some(RacerStatus::Racing) {
        track.steps(1);
    }
    track
        .world
        .resource_mut::<ActiveChallenge>()
        .unwrap()
        .run
        .end();
    let raced = track.run().result().unwrap();
    assert_eq!(raced.racers[1].splits, result.racers[0].splits);
}

#[test]
fn two_put_back_in_one_tick_stand_beside_each_other() {
    let mut track = Track::new();
    let (first, a) = track.car(20.0, 0.0);
    let (second, b) = track.car(30.0, 0.0);
    let foot = track.pawn(40.0, 0.0);
    track.start(&straight(), &[a, b, foot]);
    track.count_down();
    for steed in [first, second, foot] {
        track.go(steed, 0.0, -30.0);
        track.go(steed, 0.0, -50.0);
        track.go(steed, 30.0 + track.at(steed).position.0.x, -50.0);
        let aside = 30.0 + 10.0 * f64::from(u8::from(steed == second));
        track.go(
            steed,
            aside + 10.0 * f64::from(u8::from(steed == foot)),
            20.0,
        );
    }
    for slot in 0..3 {
        reset_racer(&mut track.world, slot).unwrap();
    }
    let at = [first, second, foot].map(|steed| track.at(steed).position);
    assert!(level(at[0], wp(0.0, 0.0, -40.5)) < 0.05);
    assert!(level(at[1], wp(3.0, 0.0, -40.5)) < 0.05, "{at:?}");
    assert!(level(at[2], wp(-3.0, 0.0, -40.5)) < 0.05, "{at:?}");
    track.steps(30);
    for (steed, at) in [first, second, foot].iter().zip(at) {
        assert!(
            level(track.at(*steed).position, at) < 0.05,
            "nobody is pushed"
        );
    }
}

#[test]
fn a_bike_put_back_as_it_falls_keeps_its_rider() {
    let mut track = Track::new();
    let bike = track.vehicle(&examples::motorbike().unwrap(), 20.0, 0.0);
    track.steps(2);
    let biker = track.driven(bike);
    track.start(&straight(), &[biker]);
    track.count_down();
    let lies = WorldTransform {
        position: wp(20.0, 0.5, 0.0),
        rotation: Quat::from_axis_angle(Vec3::Z, 1.5),
    };
    track.world.insert(bike, lies).unwrap();
    let thrown = |world: &World| {
        let mut events = world.events::<VehicleEvent>();
        events.any(|e| matches!(e, VehicleEvent::RiderEjected { .. }))
    };
    let falls = (0..200).find(|_| {
        track.steps(1);
        thrown(&track.world)
    });
    assert!(falls.is_some(), "it throws its rider off");
    reset_racer(&mut track.world, 0).unwrap();
    track.steps(30);
    assert!(track.off_seat(biker) < 0.05, "on it, and it stands");
    assert!(!track.world.get::<Wheels>(bike).unwrap().has_fallen());
}

#[test]
fn a_race_that_is_over_leaves_the_next_challenge_alone() {
    let source = straight();
    for loaded in [false, true] {
        let mut track = Track::new();
        let (car, driver) = track.car(20.0, 0.0);
        track.start(&source, &[driver]);
        let challenge = track.run().challenge().clone();
        track.steps(5);
        if loaded {
            let blob = saves(&challenge).save(&track.world).unwrap();
            let version = saves(&challenge).version();
            let saves = saves(&challenge);
            saves.load(&mut track.world, version, &blob).unwrap();
        } else {
            track.count_down();
            track
                .world
                .resource_mut::<ActiveChallenge>()
                .unwrap()
                .run
                .end();
            track.steps(1);
            start_challenge(&mut track.world, run(&source, 1));
        }
        // The game's own, somewhere else.
        let position = wp(1.0, 0.0, 2.0);
        let racer = Racer { slot: 0, position };
        track.world.insert(driver, racer).unwrap();
        assert_eq!(reset_racer(&mut track.world, 0), Err(RaceError::NoRace));
        let from = track.at(car).position;
        for _ in 0..50 {
            track.input(car, flat_out());
            track.steps(1);
        }
        assert!(level(track.at(car).position, from) > 0.5, "not held");
        assert_eq!(track.world.get::<Racer>(driver), Some(&racer));
        leave_race(&mut track.world);
        assert!(track.world.resource::<ActiveChallenge>().is_some());
        assert!(track.world.resource::<Race>().is_none());
    }
}

#[test]
fn a_car_without_a_wheel_says_so() {
    let mut track = Track::new();
    let mut desc = examples::hatchback().unwrap();
    desc.damage.components.push(DamageComponentDesc {
        name: "wheel".into(),
        part: DamagePart::Wheel(0),
        reach_m: 0.5,
        ..DamageComponentDesc::default()
    });
    let car = track.vehicle(&desc, 20.0, 0.0);
    track.steps(2);
    let driver = track.driven(car);
    track.start(&straight(), &[driver]);
    track.count_down();
    let model = track.world.get::<Vehicle>(car).unwrap().model;
    let models = track.world.resource::<VehicleModels>().unwrap();
    let wheel = models.get(model).unwrap().damage_component("wheel");
    damage_vehicle(&mut track.world, car, wheel.unwrap(), 1.0e6, None).unwrap();
    track.steps(2);
    let refused = reset_racer(&mut track.world, 0).unwrap_err();
    assert!(matches!(refused, RaceError::Vehicle(_)), "{refused:?}");
}

#[test]
fn a_loaded_race_does_not_ask_for_whoever_is_out() {
    let source = straight();
    let challenge = Arc::new(source.cook().unwrap());
    let mut track = Track::new();
    let (car, driver) = track.car(20.0, 0.0);
    let gone = [track.pawn(30.0, 0.0), track.pawn(33.0, 0.0)];
    track.start(&source, &[driver, gone[0], gone[1]]);
    track.steps(2);
    for pawn in gone {
        track.world.despawn(pawn).unwrap();
    }
    track.steps(2);
    assert_eq!(track.out_by(1), Some(OutReason::Rule(GONE)));
    let saves = saves(&challenge);
    let blob = saves.save(&track.world).unwrap();
    // The driver sits beside the wheel, and is put at it when they are put back.
    change_seat(&mut track.world, driver, 1).unwrap();
    saves
        .load(&mut track.world, saves.version(), &blob)
        .unwrap();
    let racers = [
        (driver, Some(car)),
        (gone[0], Some(gone[1])),
        (gone[0], None),
    ];
    resume_race(&mut track.world, &racers, &RaceRules::default()).unwrap();
    reset_racer(&mut track.world, 0).unwrap();
    assert_eq!(track.world.get::<Riding>(driver).unwrap().seat, 0);
    track.steps(2);
    assert_eq!(track.out_by(0), None);
}

fn saves(challenge: &Arc<Challenge>) -> ActiveChallengeSaves {
    ActiveChallengeSaves::from_challenges(vec![challenge.clone()])
}

#[test]
fn a_loaded_race_goes_on() {
    let source = straight();
    let challenge = Arc::new(source.cook().unwrap());
    let rules = RaceRules::default();
    for in_countdown in [true, false] {
        let mut track = Track::new();
        let (car, driver) = track.car(20.0, 0.0);
        track.start(&source, &[driver]);
        track.steps(20);
        if !in_countdown {
            track.count_down();
            track.go(car, 0.0, -50.0);
            track.go(car, 30.0, -100.0);
            // Saved before the next tick.
            reset_racer(&mut track.world, 0).unwrap();
        }
        let blob = saves(&challenge).save(&track.world).unwrap();
        let at = track.at(car).position.0;
        // The world of the load.
        let mut track = Track::new();
        let (car, driver) = track.car(at.x, at.z);
        let version = saves(&challenge).version();
        let refused = resume_race(&mut track.world, &[(driver, Some(car))], &rules);
        assert_eq!(refused, Err(RaceError::NoRace));
        saves(&challenge)
            .load(&mut track.world, version, &blob)
            .unwrap();
        resume_race(&mut track.world, &[(driver, Some(car))], &rules).unwrap();
        for _ in 0..15 {
            track.input(car, flat_out());
            track.steps(1);
        }
        let gone = level(track.at(car).position, WorldPos(at));
        if in_countdown {
            assert_eq!(track.run().phase(), RunPhase::Countdown);
            assert!(gone < 0.05, "still held: {gone}");
            track.count_down();
        } else {
            assert_eq!(track.run().route(0), [0], "no gate on the way");
            reset_racer(&mut track.world, 0).unwrap();
            assert!(level(track.at(car).position, wp(0.0, 0.0, -40.5)) < 0.05);
        }
    }
}

#[test]
fn bad_calls_say_so_and_change_nothing() {
    let mut track = Track::new();
    let (car, driver) = track.car(20.0, 0.0);
    let foot = track.pawn(40.0, 0.0);
    let thing = track.world.spawn();
    let rules = RaceRules::default();
    let source = straight();
    let try_ = |track: &mut Track, run: ChallengeRun, racers: &[Entity], rules: &RaceRules| {
        let before = (track.at(car), track.at(foot));
        let refused = start_race(&mut track.world, run, racers, rules).unwrap_err();
        assert_eq!((track.at(car), track.at(foot)), before);
        assert!(track.world.resource::<ActiveChallenge>().is_none());
        assert!(track.world.resource::<Race>().is_none());
        assert!(track.world.get::<Racer>(foot).is_none());
        refused
    };
    let two = || run(&source, 2);
    let t = &mut track;
    assert_eq!(
        try_(t, run(&source, 1), &[foot, driver], &rules),
        RaceError::TooMany(2)
    );
    assert_eq!(try_(t, two(), &[foot], &rules), RaceError::Empty(1));
    assert_eq!(
        try_(t, two(), &[foot, foot], &rules),
        RaceError::Twice(foot)
    );
    assert_eq!(
        try_(t, two(), &[car, driver], &rules),
        RaceError::Twice(car)
    );
    assert_eq!(
        try_(t, two(), &[foot, thing], &rules),
        RaceError::NotARacer(thing)
    );
    let bad = RaceRules {
        off_for_s: Some(f64::NAN),
        ..rules
    };
    assert_eq!(try_(t, two(), &[foot, driver], &bad), RaceError::BadRules);
    let mut ticked = two();
    ticked.tick(&[WorldPos::ORIGIN; 2]).unwrap();
    assert_eq!(try_(t, ticked, &[foot, driver], &rules), RaceError::BadRun);
    let slow = ChallengeRun::new(Arc::new(source.cook().unwrap()), 2, 0, 30).unwrap();
    assert_eq!(try_(t, slow, &[foot, driver], &rules), RaceError::BadRun);
    let mut gridless = source.clone();
    gridless.grid.clear();
    assert_eq!(
        try_(t, run(&gridless, 2), &[foot, driver], &rules),
        RaceError::NoGrid(0)
    );
    // No ground for the second.
    let mut far = source.clone();
    far.grid[1].position[0] = 500.0;
    let refused = try_(t, run(&far, 2), &[foot, driver], &rules);
    assert!(matches!(refused, RaceError::Vehicle(_)), "{refused:?}");
    let refused = try_(t, run(&far, 2), &[driver, foot], &rules);
    assert_eq!(refused, RaceError::NoPlace(foot));
    // One on foot where a car goes.
    let mut near = source.clone();
    near.grid[1].position[0] = -2.0;
    let refused = try_(t, run(&near, 2), &[driver, foot], &rules);
    assert_eq!(refused, RaceError::NoPlace(foot));
    // A network's, and one that climbs.
    track.world.insert(car, NetworkedSeats::default()).unwrap();
    let refused = try_(&mut track, two(), &[foot, driver], &rules);
    assert_eq!(refused, RaceError::Networked(car));
    let sits = track.world.get::<Riding>(driver).unwrap().clone();
    let mut climbs = sits.clone();
    climbs.phase = RidePhase::Mounting;
    track.world.insert(driver, climbs).unwrap();
    let refused = try_(&mut track, two(), &[foot, driver], &rules);
    assert_eq!(refused, RaceError::Busy(driver));
    track.world.insert(driver, sits).unwrap();
    let mut ghost = run(&source, 1);
    ghost.record_ghost(0).unwrap();
    ghost.tick(&[WorldPos::ORIGIN]).unwrap();
    let mut haunted = two();
    let ghost = Arc::new(ghost.ghost(0).unwrap());
    haunted.race_ghost(1, ghost).unwrap();
    let refused = try_(&mut track, haunted, &[foot, driver], &rules);
    assert_eq!(refused, RaceError::Ghost(1));
    track.world.remove::<NetworkedSeats>(car).unwrap();
    // Beside the driver.
    let passenger = track.pawn(23.0, 0.0);
    start_mount(&mut track.world, passenger, car).unwrap();
    let refused = try_(&mut track, two(), &[foot, passenger], &rules);
    assert_eq!(refused, RaceError::NotDriving(passenger));
    assert_eq!(reset_racer(&mut track.world, 0), Err(RaceError::NoRace));
    leave_race(&mut track.world);
    // Without the systems nothing would follow it.
    let mut bare = World::new(WorldDesc::default());
    let refused = start_race(&mut bare, two(), &[], &rules);
    assert_eq!(refused, Err(RaceError::NoSystems));
    // Somebody else has the seat.
    track.start(&source, &[driver, foot]);
    track.count_down();
    request_dismount(&mut track.world, driver, None).unwrap();
    change_seat(&mut track.world, passenger, 0).unwrap();
    let refused = reset_racer(&mut track.world, 0);
    let taken = RaceError::Seat(driver, MountRefusal::SeatTaken);
    assert_eq!(refused, Err(taken));
    assert_eq!(
        reset_racer(&mut track.world, 7),
        Err(RaceError::NotRacing(7))
    );
    // Left, it is no race any more, and everybody goes where they like.
    leave_race(&mut track.world);
    assert!(track.world.resource::<ActiveChallenge>().is_none());
    assert!(track.world.get::<Racer>(foot).is_none());
    let walks = MoveIntent {
        move_axis: Vec2::new(0.0, 1.0),
        ..MoveIntent::default()
    };
    let from = track.at(foot).position;
    track.intent(foot, walks);
    track.steps(30);
    assert!(level(track.at(foot).position, from) > 0.5);
    assert!(track.world.get::<CharacterMovement>(foot).unwrap().grounded);
}
