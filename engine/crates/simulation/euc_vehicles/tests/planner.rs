//! VEH-11: where `predict_path` says that inputs take a vehicle, against where they take it.

mod support;

use euc_ecs::Entity;
use euc_math::quant::quat_angle_degrees;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, MassProps, PhysicsWorld, QueryFilter, RigidBody, ShapeRef, Velocity, WorldTransform,
};
use euc_vehicles::{
    examples, predict_path, predict_vehicle, AssistMask, CarriedGround, ExternalVehicle, Fidelity,
    GearRequest, MovingGround, SurfaceGripTable, TyreModelKind, Vehicle, VehicleClass, VehicleDesc,
    VehicleInput, VehicleRules, VehicleSettings, VehicleStepContext,
};
use support::{Drive, Ground, DT};

/// Two seconds.
const TICKS: usize = 120;
/// The gate of the spec's task slicing, step 12.
const MOST_M: f32 = 1.0;
const GROUNDS: [Ground; 5] = [
    Ground::Slabs,
    Ground::Rolling,
    Ground::Ice,
    Ground::Patches,
    Ground::Loose,
];

fn input(throttle: f32, brake: f32, steer: f32, handbrake: bool) -> VehicleInput {
    VehicleInput {
        throttle,
        brake,
        steer,
        handbrake,
        ..VehicleInput::default()
    }
}

/// What a vehicle does for a second before the prediction, and what it is predicted to do.
fn changes() -> [(&'static str, VehicleInput, VehicleInput); 7] {
    let rolls = input(0.3, 0.0, 0.0, false);
    [
        ("coasts", VehicleInput::default(), VehicleInput::default()),
        (
            "pulls",
            input(1.0, 0.0, 0.0, false),
            input(1.0, 0.0, 0.0, false),
        ),
        ("brakes", rolls, input(0.0, 1.0, 0.0, false)),
        (
            "bends",
            input(0.5, 0.0, 0.0, false),
            input(0.5, 0.0, 0.15, false),
        ),
        ("turns", rolls, input(0.3, 0.0, 1.0, false)),
        (
            "swerves",
            input(0.3, 0.0, 1.0, false),
            input(0.3, 0.0, -1.0, false),
        ),
        (
            "slides",
            VehicleInput::default(),
            input(0.0, 0.0, 0.5, true),
        ),
    ]
}

fn predicted(drive: &Drive, inputs: &[VehicleInput], ticks: u32) -> Vec<WorldTransform> {
    let mut out = Vec::new();
    let found = predict_vehicle(&drive.world, drive.vehicle, inputs, ticks, &mut out);
    assert!(found);
    assert_eq!(out.len(), inputs.len());
    out
}

/// How far a prediction is off where the vehicle came to: in metres and in degrees.
fn off(said: &WorldTransform, drive: &Drive) -> (f32, f32) {
    let is = drive.chassis();
    (
        said.position.relative_to(is.position).length(),
        quat_angle_degrees(said.rotation, is.rotation),
    )
}

/// Predicts two seconds in steps of one tick and of two, drives them, and says how far each is off.
fn compare(drive: &mut Drive, now: VehicleInput, mut each: impl FnMut(&mut Drive)) -> [f32; 4] {
    let [one, two] = [1u32, 2].map(|ticks| {
        let path = predicted(drive, &vec![now; TICKS / ticks as usize], ticks);
        *path.last().unwrap()
    });
    for _ in 0..TICKS {
        each(drive);
        drive.step(now);
    }
    let ((a, b), (c, d)) = (off(&one, drive), off(&two, drive));
    [a, b, c, d]
}

/// Every change on one ground at these speeds: the worst.
fn battery(name: &str, desc: &VehicleDesc, ground: Ground, speeds: &[f32]) -> f32 {
    let mut worst = 0.0f32;
    for speed in speeds {
        for (what, before, now) in changes() {
            let mut drive = Drive::new(desc, ground, *speed);
            for _ in 0..60 {
                drive.step(before);
            }
            let [m1, deg1, m2, deg2] = compare(&mut drive, now, |_| {});
            println!(
                "{name} on {ground:?} at {speed} m/s {what}: {m1:.3} m, {deg1:.2} degrees; \
                 in twos {m2:.3} m, {deg2:.2} degrees"
            );
            worst = worst.max(m1).max(m2);
        }
    }
    worst
}

fn every() -> [(&'static str, VehicleDesc); 8] {
    [
        ("motorbike", examples::motorbike().unwrap()),
        ("car", examples::car().unwrap()),
        ("cart", examples::gravity_cart().unwrap()),
        ("hatchback", examples::hatchback().unwrap()),
        ("sports car", examples::sports_car().unwrap()),
        ("suv", examples::suv().unwrap()),
        ("truck", examples::truck().unwrap()),
        ("bicycle", examples::bicycle().unwrap()),
    ]
}

/// A bicycle's own: legs take it to 12 m/s.
fn speeds<'a>(desc: &VehicleDesc, usual: &'a [f32]) -> &'a [f32] {
    if desc.class == VehicleClass::Bicycle {
        &[0.0, 6.0, 11.0]
    } else {
        usual
    }
}

/// Every case.
#[test]
#[ignore = "takes a minute in debug; the tests below run the worst of it"]
fn every_change_on_every_ground() {
    for (name, desc) in every() {
        for ground in GROUNDS {
            let worst = battery(name, &desc, ground, speeds(&desc, &[0.0, 10.0, 20.0, 35.0]));
            assert!(worst <= MOST_M, "{name} on {ground:?}: {worst} m off");
        }
    }
}

/// The speeds at which the predictions are worst.
fn fast(ground: Ground) {
    for (name, desc) in every() {
        let worst = battery(name, &desc, ground, speeds(&desc, &[20.0, 35.0]));
        assert!(worst <= MOST_M, "{name} on {ground:?}: {worst} m off");
    }
}

#[test]
fn on_slabs() {
    fast(Ground::Slabs);
}

#[test]
fn on_rolling_ground() {
    fast(Ground::Rolling);
}

#[test]
fn on_ice() {
    fast(Ground::Ice);
}

#[test]
fn on_strips_of_ice() {
    fast(Ground::Patches);
}

#[test]
fn on_a_loose_slab() {
    fast(Ground::Loose);
}

#[test]
fn with_the_magic_formula() {
    for (what, before, now) in changes() {
        let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 20.0);
        drive.tyres(TyreModelKind::MagicFormula);
        for _ in 0..60 {
            drive.step(before);
        }
        let off = compare(&mut drive, now, |_| {});
        println!("{what}: {off:?}");
        assert!(off[0].max(off[2]) <= MOST_M, "{what}: {off:?}");
    }
}

#[test]
fn a_damaged_car() {
    for (part, share) in [("tyre_front_left", 1.0), ("steering", 0.6), ("engine", 1.0)] {
        for (what, before, now) in changes() {
            let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 20.0);
            drive.step(before);
            drive.hurt(part, share);
            for _ in 0..60 {
                drive.step(before);
            }
            let off = compare(&mut drive, now, |_| {});
            println!("{part}, {what}: {off:?}");
            assert!(off[0].max(off[2]) <= MOST_M, "{part}, {what}: {off:?}");
        }
    }
}

/// A Reduced vehicle is as well predicted between the two ticks of its step as before the first.
#[test]
fn a_reduced_car_from_either_tick_of_a_step() {
    for (what, before, now) in changes() {
        for ticks in [90, 91] {
            let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 20.0);
            drive.fidelity(Fidelity::Reduced);
            for _ in 0..ticks {
                drive.step(before);
            }
            let first = predicted(&drive, &[now; 1], 1)[0];
            let off = compare(&mut drive, now, |_| {});
            println!("{what} from tick {ticks}: {off:?}");
            assert!(off[0].max(off[2]) <= MOST_M, "{what} from {ticks}: {off:?}");
            // The next tick is known to two millimetres.
            let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 20.0);
            drive.fidelity(Fidelity::Reduced);
            for _ in 0..ticks {
                drive.step(before);
            }
            drive.step(now);
            let (metres, _) = self::off(&first, &drive);
            assert!(
                metres < 0.002,
                "{what} from {ticks}: {metres} m after a tick"
            );
        }
    }
}

/// Where something that moves is after a time.
type Motion = fn(f32) -> WorldTransform;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

fn placed(x: f32, y: f32, z: f32, turn: Vec3) -> WorldTransform {
    let angle = turn.length();
    WorldTransform {
        position: at(x, y, z),
        rotation: if angle > 0.0 {
            Quat::from_axis_angle(turn * (1.0 / angle), angle)
        } else {
            Quat::IDENTITY
        },
    }
}

/// At 10 m/s.
fn straight(t: f32) -> WorldTransform {
    placed(0.0, 9.0, -10.0 * t, Vec3::ZERO)
}

/// At 10 m/s round 50 m, to the left.
fn round(t: f32) -> WorldTransform {
    let turn = 0.2 * t;
    let (sin, cos) = turn.sin_cos();
    placed(50.0 * cos - 50.0, 9.0, -50.0 * sin, Vec3::Y * turn)
}

fn lifted(t: f32) -> WorldTransform {
    placed(t, 9.0 + 3.0 * t, 0.0, Vec3::ZERO)
}

/// The car stands 5 m from its pivot.
fn turntable(t: f32) -> WorldTransform {
    let turn = 0.5 * t;
    let (sin, cos) = turn.sin_cos();
    placed(5.0 * cos - 5.0, 9.0, -5.0 * sin, Vec3::Y * turn)
}

/// 3 m/s² from the time of the prediction on.
fn braking(t: f32) -> WorldTransform {
    let since = (t - 2.0).max(0.0);
    placed(0.0, 9.0, -10.0 * t + 1.5 * since * since, Vec3::ZERO)
}

/// 0.3 m up and down and 3 degrees to each side, every 4 s.
fn raft(t: f32) -> WorldTransform {
    let (sin, cos) = (std::f32::consts::FRAC_PI_2 * t).sin_cos();
    placed(0.0, 9.0 + 0.3 * sin, 0.0, Vec3::Z * (0.052 * cos))
}

/// A deck of 60 m by 60 m that goes as `motion` says, above the ground, with the car on it.
/// By itself, or as a body of 30 t whose engine and wheels give it that speed.
fn on_deck(desc: &VehicleDesc, motion: Motion, dynamic: bool) -> (Drive, Entity) {
    let mut drive = Drive::new(desc, Ground::Slabs, 0.0);
    let ride = drive.chassis().position.0.y as f32;
    let deck = drive.world.spawn();
    let half = Vec3::new(30.0, 0.5, 30.0);
    let shape = ShapeRef::cuboid(half);
    drive.world.insert(deck, motion(0.0)).unwrap();
    drive.world.insert(deck, Collider::new(shape)).unwrap();
    let body = if dynamic {
        let turns = Vec3::new(1.0, 2.0, 1.0) * (30_000.0 * 300.0);
        RigidBody {
            mass: MassProps::Explicit {
                mass: 30_000.0,
                center_of_mass: Vec3::ZERO,
                inertia: turns,
            },
            ..RigidBody::dynamic()
        }
    } else {
        RigidBody::kinematic()
    };
    drive.world.insert(deck, body).unwrap();
    drive.world.insert(deck, Velocity::default()).unwrap();
    let on = motion(0.0);
    let speed = motion(DT).position.relative_to(on.position) * (1.0 / DT);
    let up = on.rotation.rotate(Vec3::Y);
    *drive
        .world
        .get_mut::<WorldTransform>(drive.vehicle)
        .unwrap() = WorldTransform {
        position: on.position.offset(up * (0.5 + ride)),
        rotation: on.rotation,
    };
    let velocity = drive.world.get_mut::<Velocity>(drive.vehicle).unwrap();
    velocity.linear = speed;
    (drive, deck)
}

fn carry(drive: &mut Drive, deck: Entity, motion: Motion, dynamic: bool, tick: usize) {
    let (now, next) = (tick as f32 * DT, (tick + 1) as f32 * DT);
    if !dynamic {
        drive.world.insert(deck, motion(next)).unwrap();
        return;
    }
    // It goes where its engine takes it, whatever the car does to it.
    let (from, to) = (motion(now), motion(next));
    let physics = drive.world.resource_mut::<PhysicsWorld>().unwrap();
    let Some(body) = physics.body_of(deck) else {
        return;
    };
    let turn = to.rotation * from.rotation.inverse();
    let spin = Vec3::new(turn.x, turn.y, turn.z) * (2.0 / DT);
    let against_gravity = Vec3::Y * (9.81 * DT);
    let speed = to.position.relative_to(from.position) * (1.0 / DT) + against_gravity;
    physics.set_velocity(body, speed, spin).unwrap();
}

fn carried(name: &str, motion: Motion, dynamic: bool, assists: bool) -> f32 {
    let mut worst = 0.0f32;
    for (what, now) in [
        ("stands", input(0.0, 1.0, 0.0, true)),
        ("drives off", input(0.4, 0.0, 0.0, false)),
        ("drives round", input(0.3, 0.0, 0.6, false)),
    ] {
        let (mut drive, deck) = on_deck(&examples::car().unwrap(), motion, dynamic);
        if !assists {
            let settings = drive.world.resource_mut::<VehicleSettings>().unwrap();
            settings.assists = AssistMask::NONE;
        }
        let mut tick = 0;
        for _ in 0..TICKS {
            carry(&mut drive, deck, motion, dynamic, tick);
            drive.step(input(0.0, 1.0, 0.0, true));
            tick += 1;
        }
        let off = compare(&mut drive, now, |drive| {
            carry(drive, deck, motion, dynamic, tick);
            tick += 1;
        });
        println!("{name}, dynamic {dynamic}, {what}: {off:?}");
        worst = worst.max(off[0]).max(off[2]);
    }
    worst
}

const CARRIERS: [(&str, Motion); 4] = [
    ("a truck", straight),
    ("a truck that turns", round),
    ("a lift", lifted),
    ("a turntable", turntable),
];

/// What carries a vehicle carries its path along: straight on, round, up and about a pivot.
#[test]
fn on_what_moves() {
    for (name, motion) in CARRIERS {
        for (dynamic, assists) in [(true, true), (false, false), (false, true)] {
            let worst = carried(name, motion, dynamic, assists);
            assert!(worst <= 0.2, "on {name}: {worst} m off");
        }
    }
}

/// Parked for 10 s on a deck that moves, also with its state rounded on every tick, a vehicle stays
/// where it is on the deck.
#[test]
fn a_parked_vehicle_rides_along() {
    let parked = input(0.0, 1.0, 0.0, true);
    for desc in [examples::car().unwrap(), examples::motorbike().unwrap()] {
        for (name, motion) in CARRIERS {
            for rounded in [false, true] {
                let (mut drive, deck) = on_deck(&desc, motion, false);
                let mut place = Vec3::ZERO;
                let mut most = [0.0f32; 2];
                for tick in 0..600 {
                    carry(&mut drive, deck, motion, false, tick);
                    if rounded && tick > 0 {
                        drive.round_trip();
                    }
                    drive.step(parked);
                    let (on, chassis) = (motion((tick + 1) as f32 * DT), drive.chassis());
                    let back = on.rotation.inverse();
                    let now = back.rotate(chassis.position.relative_to(on.position));
                    let up = back.rotate(chassis.rotation.rotate(Vec3::Y));
                    if tick < 120 {
                        place = now;
                    } else {
                        most[0] = most[0].max((now - place).length());
                        most[1] = most[1].max(up.y.clamp(-1.0, 1.0).acos().to_degrees());
                    }
                }
                println!("{} on {name}, rounded {rounded}: {most:?}", desc.name);
                let [slid, leant] = most;
                // Rounded by up to a millimetre each tick it wanders, by 55 mm from some starts on either step.
                assert!(slid < if rounded { 0.07 } else { 0.02 } && leant < 1.5);
                assert!(!drive.wheels().has_fallen());
            }
        }
    }
}

/// A state that came over the network does not say what the vehicle stood on, and the step finds it
/// again: driven round with its state rounded on every tick, it goes where it goes without that.
#[test]
fn a_rounded_state_still_knows_its_deck() {
    for desc in [examples::car().unwrap(), examples::motorbike().unwrap()] {
        for (name, motion) in CARRIERS {
            let ends = [false, true].map(|rounded| {
                let (mut drive, deck) = on_deck(&desc, motion, false);
                for tick in 0..240 {
                    carry(&mut drive, deck, motion, false, tick);
                    if rounded && tick > 0 {
                        drive.round_trip();
                    }
                    drive.step(match tick {
                        0..60 => input(0.0, 1.0, 0.0, true),
                        60 => VehicleInput {
                            gear_request: GearRequest::Up,
                            ..input(0.4, 0.0, 0.0, false)
                        },
                        61..120 => input(0.4, 0.0, 0.0, false),
                        _ => input(0.3, 0.0, 0.5, false),
                    });
                }
                assert!(!drive.wheels().has_fallen(), "{} on {name}", desc.name);
                let on = motion(240.0 * DT);
                let went = drive.chassis().position.relative_to(on.position);
                on.rotation.inverse().rotate(went)
            });
            let off = (ends[0] - ends[1]).length();
            println!("{} on {name}: {off} m, at {:?}", desc.name, ends[0]);
            assert!(off < 0.15 && ends[0].length() > 3.0);
        }
    }
}

/// What the prediction does not know: that what carries the vehicle will brake, or rock back. The
/// figures are the build spec's.
#[test]
fn on_what_does_not_go_on_as_it_does() {
    let brakes = carried("a truck that brakes", braking, false, false);
    // It is 6 m short of where it was going.
    assert!((5.0..7.0).contains(&brakes), "{brakes}");
    let rocks = carried("a raft that rocks", raft, false, false);
    assert!(rocks < 1.5, "{rocks}");
}

/// A tumbling chassis in the air goes round as physics turns it, its momentum kept.
#[test]
fn a_car_that_tumbles() {
    let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 10.0);
    drive.step(VehicleInput::default());
    drive.lift(60.0);
    let mut chassis = drive.chassis();
    chassis.angular = Vec3::new(3.0, 1.0, 2.0);
    drive.put(chassis, drive.wheels());
    let off = compare(&mut drive, VehicleInput::default(), |_| {});
    println!("tumbling: {off:?}");
    assert!(off[0] < 0.1 && off[2] < 0.1, "{off:?}");
    assert!(off[1] < 5.0 && off[3] < 5.0, "{off:?}");
}

/// A gear asked for with an input that is held for two ticks is asked for once.
#[test]
fn a_gear_is_asked_for_once() {
    let mut manual = examples::car().unwrap();
    manual.gearbox.as_mut().unwrap().automatic = false;
    let mut up = input(0.4, 0.0, 0.0, false);
    let mut drive = Drive::new(&manual, Ground::Slabs, 5.0);
    drive.step(VehicleInput {
        gear_request: GearRequest::Set(1),
        ..up
    });
    for _ in 0..60 {
        drive.step(up);
    }
    let held = up;
    up.gear_request = GearRequest::Up;
    let mut inputs = vec![held; 60];
    inputs[0] = up;
    let said = *predicted(&drive, &inputs, 2).last().unwrap();
    drive.step(up);
    for _ in 1..TICKS {
        drive.step(held);
    }
    assert_eq!(drive.wheels().drivetrain().gear, 2);
    let (metres, _) = off(&said, &drive);
    assert!(metres < 0.1, "{metres}");
}

/// It answers the same twice and leaves the world as it was.
#[test]
fn it_changes_nothing() {
    let mut drive = Drive::new(&examples::car().unwrap(), Ground::Rolling, 15.0);
    for _ in 0..60 {
        drive.step(input(0.4, 0.0, 0.1, false));
    }
    let hashes = |drive: &Drive| {
        let physics = drive.world.resource::<PhysicsWorld>().unwrap();
        (drive.world.state_hash().unwrap(), physics.state_hash())
    };
    let before = hashes(&drive);
    let inputs = [input(0.6, 0.0, -0.3, false); 60];
    let first = predicted(&drive, &inputs, 2);
    assert_eq!(first, predicted(&drive, &inputs, 2));
    assert_eq!(hashes(&drive), before);
}

fn by_hand_inputs() -> [VehicleInput; 10] {
    [input(0.5, 0.0, 0.1, false); 10]
}

/// The same path through the pure function, which a planner of its own may call.
fn by_hand(
    drive: &Drive,
    change: impl Fn(&mut VehicleStepContext<'_>, &mut [Vec3; 2]),
) -> Vec<WorldTransform> {
    by_hand_on(drive, None, change)
}

/// The same on ground that is said to go as `carried`, if it is.
fn by_hand_on(
    drive: &Drive,
    carried: Option<&[CarriedGround]>,
    change: impl Fn(&mut VehicleStepContext<'_>, &mut [Vec3; 2]),
) -> Vec<WorldTransform> {
    let physics = drive.world.resource::<PhysicsWorld>().unwrap();
    let rules = VehicleRules::of(drive.world.resource::<VehicleSettings>().unwrap());
    let desc = physics.desc();
    let query = physics.query();
    let mut ctx = VehicleStepContext {
        query: &query,
        filter: QueryFilter::default(),
        materials: &desc.materials,
        surfaces: drive.world.resource::<SurfaceGripTable>().unwrap(),
        tyres: rules.tyre_model,
        wetness: rules.wetness,
        substeps: rules.substeps,
        assists: rules.assists,
        damage: drive.effects(),
        ground: Some(match carried {
            Some(carried) => MovingGround::carried(physics, carried),
            None => MovingGround::new(physics, &[]),
        }),
        water: None,
        dt: 2.0 * DT,
        tick_dt: DT,
    };
    let mut chassis = drive.chassis();
    let mut numbers = [desc.gravity, chassis.linear];
    change(&mut ctx, &mut numbers);
    chassis.linear = numbers[1];
    // What was there does not stay.
    let mut out = vec![WorldTransform::at(WorldPos::ORIGIN); 3];
    let inputs = by_hand_inputs();
    let (model, wheels) = (&drive.model, drive.wheels());
    let mut desc = desc.clone();
    desc.gravity = numbers[0];
    predict_path(&ctx, model, &desc, &chassis, &wheels, &inputs, &mut out);
    out
}

#[test]
fn what_it_cannot_predict_it_leaves_empty() {
    let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 15.0);
    drive.step(VehicleInput::default());
    let by_the_world = predicted(&drive, &by_hand_inputs(), 2);
    assert_eq!(by_the_world.len(), 10);
    assert_eq!(by_hand(&drive, |_, _| {}), by_the_world);
    let long: [fn(&mut VehicleStepContext<'_>); 7] = [
        |ctx| ctx.dt = 3.0 * DT,
        |ctx| ctx.dt = 1.5 * DT,
        |ctx| ctx.dt = 0.0,
        |ctx| ctx.dt = 1e30,
        |ctx| ctx.dt = f32::NAN,
        |ctx| (ctx.dt, ctx.tick_dt) = (0.0, 0.0),
        |ctx| (ctx.dt, ctx.tick_dt) = (f32::INFINITY, f32::INFINITY),
    ];
    for change in long {
        assert!(by_hand(&drive, |ctx, _| change(ctx)).is_empty());
    }
    for at in [0, 1] {
        for bad in [f32::NAN, f32::INFINITY] {
            assert!(by_hand(&drive, |_, numbers| numbers[at].x = bad).is_empty());
        }
    }
    // A bad input is read as no input, and no input makes no path.
    let nan = input(f32::NAN, f32::INFINITY, f32::NAN, false);
    assert_eq!(
        predicted(&drive, &[nan; 5], 1),
        predicted(&drive, &[VehicleInput::default(); 5], 1)
    );
    assert!(predicted(&drive, &[], 1).is_empty());
}

#[test]
fn what_no_step_moves_has_no_path() {
    let none = |drive: &Drive, ticks: u32| {
        let mut out = vec![WorldTransform::at(WorldPos::ORIGIN); 3];
        let inputs = [VehicleInput::default(); 2];
        let found = predict_vehicle(&drive.world, drive.vehicle, &inputs, ticks, &mut out);
        !found && out.is_empty()
    };
    let car = examples::car().unwrap();
    // Without a body yet.
    let mut drive = Drive::new(&car, Ground::Slabs, 5.0);
    assert!(none(&drive, 1));
    drive.step(VehicleInput::default());
    assert!(!none(&drive, 1));
    assert!(none(&drive, 0) && none(&drive, 3) && none(&drive, u32::MAX));
    let body = drive.body();
    let physics = drive.world.resource_mut::<PhysicsWorld>().unwrap();
    physics.hold_body(body);
    assert!(none(&drive, 1));

    let mut drive = Drive::new(&car, Ground::Slabs, 5.0);
    drive.step(VehicleInput::default());
    let external = ExternalVehicle::Followed;
    drive.world.insert(drive.vehicle, external).unwrap();
    assert!(none(&drive, 1));
    let external = ExternalVehicle::Stepped;
    drive.world.insert(drive.vehicle, external).unwrap();
    assert!(!none(&drive, 1));

    let mut drive = Drive::new(&car, Ground::Slabs, 5.0);
    drive.step(VehicleInput::default());
    drive
        .world
        .get_mut::<Vehicle>(drive.vehicle)
        .unwrap()
        .fidelity = Fidelity::Kinematic;
    assert!(none(&drive, 1));
}

/// A game whose own code moves the bodies says how each goes, and the path is the same as over the
/// dynamic body that does.
#[test]
fn on_ground_that_is_carried() {
    for (name, motion) in CARRIERS {
        let (mut drive, deck) = on_deck(&examples::car().unwrap(), motion, true);
        for tick in 0..30 {
            carry(&mut drive, deck, motion, true, tick);
            drive.step(input(0.3, 0.0, 0.3, false));
        }
        let physics = drive.world.resource::<PhysicsWorld>().unwrap();
        let body = physics.body_of(deck).unwrap();
        let moves = physics.body_motion(body).unwrap();
        let carried = [CarriedGround {
            body,
            linear: moves.linear,
            angular: moves.angular,
            centre: moves.centre_of_mass,
        }];
        let told = by_hand_on(&drive, Some(&carried), |_, _| {});
        assert_eq!(told, predicted(&drive, &by_hand_inputs(), 2), "{name}");
        // It goes by what it is told: on ground that stands still the way is another.
        let still = by_hand(&drive, |ctx, _| ctx.ground = None);
        assert_ne!(still, told, "{name}");
    }
}

/// Rules of its own count before the world's.
#[test]
fn by_the_rules_it_is_stepped_with() {
    let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 20.0);
    drive.step(VehicleInput::default());
    let inputs = [input(0.0, 1.0, 0.0, false); 60];
    let dry = *predicted(&drive, &inputs, 2).last().unwrap();
    let mut rules = VehicleRules::of(drive.world.resource::<VehicleSettings>().unwrap());
    rules.wetness = 1.0;
    drive.world.insert(drive.vehicle, rules).unwrap();
    let wet = *predicted(&drive, &inputs, 2).last().unwrap();
    // It brakes for longer.
    let further = dry.position.relative_to(wet.position).z;
    assert!(further > 3.0, "{further}");
}
