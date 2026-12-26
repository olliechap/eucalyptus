//! VEH-08: a vehicle's step runs again from its state, bit for bit from the whole of it and
//! within centimetres from what the network carries.

mod support;

use euc_physics::{PhysicsSnapshotFilter, PhysicsWorld, PhysicsWorldDesc};
use euc_vehicles::{
    examples, GearRequest, TyreModelKind, VehicleClass, VehicleDesc, VehicleError, VehicleInput,
    VehicleModel, VehicleNetState, Wheels,
};
use serde_json::Value;
use support::*;

/// 5 s of hard driving for any vehicle: a launch, both ways round, a stop in a turn, reverse, and
/// the handbrake.
fn hard(tick: usize) -> VehicleInput {
    let t = tick as f32 * DT;
    let steer = 0.6 * (t * 2.3).sin();
    let phase = tick % 300;
    VehicleInput {
        throttle: if phase % 140 < 90 { 1.0 } else { 0.0 },
        brake: if (110..135).contains(&(phase % 140)) {
            0.9
        } else {
            0.0
        },
        steer,
        handbrake: (200..215).contains(&phase),
        gear_request: if phase == 40 {
            GearRequest::Up
        } else {
            GearRequest::None
        },
        ..VehicleInput::default()
    }
}

fn every() -> [VehicleDesc; 8] {
    [
        examples::car().unwrap(),
        examples::gravity_cart().unwrap(),
        examples::motorbike().unwrap(),
        examples::hatchback().unwrap(),
        examples::sports_car().unwrap(),
        examples::suv().unwrap(),
        examples::truck().unwrap(),
        examples::bicycle().unwrap(),
    ]
}

/// Speed the drive starts at: the cart has no engine to reach one with, and legs reach less.
fn start_mps(desc: &VehicleDesc) -> f32 {
    if desc.engine.is_some() && desc.class != VehicleClass::Bicycle {
        15.0
    } else {
        8.0
    }
}

#[test]
fn a_drive_runs_again_bit_for_bit_from_any_tick() {
    for (desc, ground) in [
        (examples::car().unwrap(), Ground::Slabs),
        (examples::car().unwrap(), Ground::Rolling),
        (examples::gravity_cart().unwrap(), Ground::Rolling),
        (examples::motorbike().unwrap(), Ground::Rolling),
        (examples::hatchback().unwrap(), Ground::Rolling),
        (examples::sports_car().unwrap(), Ground::Slabs),
        (examples::suv().unwrap(), Ground::Rolling),
        (examples::truck().unwrap(), Ground::Rolling),
        (examples::bicycle().unwrap(), Ground::Rolling),
    ] {
        let mut drive = Drive::new(&desc, ground, start_mps(&desc));
        let mut saved = Vec::new();
        for tick in 0..300 {
            if tick % 37 == 5 {
                let physics = drive.world.resource::<PhysicsWorld>().unwrap();
                saved.push((tick, physics.snapshot(), drive.wheels()));
            }
            drive.step(hard(tick));
        }
        let end = drive.state();
        for (tick, physics, wheels) in saved {
            drive.restore(&physics, wheels);
            for tick in tick..300 {
                drive.step(hard(tick));
            }
            assert!(drive.state() == end, "{} from tick {tick}", desc.name);
        }
    }
}

/// `wheels` with one of its numbers, or lists of them, at 0. A path's `*` is every wheel.
fn without(wheels: &Wheels, path: &[&str]) -> Wheels {
    fn clear(at: &mut Value, path: &[&str]) {
        match (path, at) {
            ([], Value::Array(list)) => list.iter_mut().for_each(|v| clear(v, &[])),
            ([], Value::Bool(on)) => *on = false,
            ([], at) => *at = Value::from(0),
            (["*", rest @ ..], Value::Array(list)) => {
                list.iter_mut().for_each(|v| clear(v, rest));
            }
            // `fallen` is left out where it is false already.
            (["fallen"], at) if at.get("fallen").is_none() => {}
            ([name, rest @ ..], at) => clear(at.get_mut(name).unwrap(), rest),
        }
    }
    let mut value = serde_json::to_value(wheels).unwrap();
    clear(&mut value, path);
    serde_json::from_value(value).unwrap()
}

/// What a net state leaves out, a step does not read; what it carries, one does. How fast a
/// suspension closed is left out of it: that says what a bump stop does to a tyre, which is the
/// server's to know, and moves nothing.
#[test]
fn a_step_reads_what_a_net_state_carries_and_nothing_else() {
    let found: [&[&str]; 12] = [
        &["states", "*", "steer_rad"],
        &["states", "*", "compression_m"],
        &["states", "*", "closing_mps"],
        &["states", "*", "load_n"],
        &["states", "*", "force_n"],
        &["states", "*", "slip"],
        &["states", "*", "skid"],
        &["states", "*", "slide_mps"],
        &["states", "*", "point"],
        &["states", "*", "normal"],
        &["drivetrain", "load"],
        &["velocity"],
    ];
    let carried: [&[&str]; 12] = [
        &["states", "*", "deflection_m"],
        &["states", "*", "spin_rad_s"],
        &["states", "*", "grounded"],
        &["states", "*", "surface"],
        &["drivetrain", "engine_rad_s"],
        &["drivetrain", "gear"],
        &["drivetrain", "shift_left_s"],
        &["drivetrain", "letting_go_nm"],
        &["drivetrain", "clutch_nm"],
        &["expected_rad_s"],
        &["last", "position"],
        &["fallen"],
    ];
    let mut read = [false; 12];
    for desc in [examples::car().unwrap(), examples::motorbike().unwrap()] {
        // On ice, which only its surface tells from road.
        let mut drive = Drive::new(&desc, Ground::Ice, 15.0);
        for tick in 0..300 {
            if tick == 250 {
                drive.kick(1000.0, 0.4);
            }
            drive.step(hard(tick));
            let input = hard(tick + 1);
            let whole = drive.wheels();
            let answer = |mut wheels: Wheels| {
                let forces = drive.step_alone(&input, &mut wheels);
                let moves = (forces.impulses().to_vec(), forces.grounds().to_vec());
                (moves, without(&wheels, &["states", "*", "closing_mps"]))
            };
            let expected = answer(whole);
            for path in found {
                assert!(
                    answer(without(&whole, path)) == expected,
                    "{} at tick {tick}: {path:?}",
                    desc.name
                );
            }
            for (read, path) in read.iter_mut().zip(carried) {
                *read |= answer(without(&whole, path)) != expected;
            }
        }
    }
    for (read, path) in read.iter().zip(carried) {
        assert!(read, "nothing reads {path:?}");
    }
}

/// What prediction does: the server's state arrives rounded, and the client simulates on from it.
#[test]
fn a_second_from_a_net_state_ends_where_the_server_does() {
    let mut worst = (0.0f32, 0.0f32);
    for desc in every() {
        for tyres in TyreModelKind::ALL {
            for from in (30..300).step_by(45) {
                let mut server = Drive::new(&desc, Ground::Rolling, start_mps(&desc));
                server.tyres(tyres);
                for tick in 0..from {
                    server.step(hard(tick));
                }
                let mut client = Drive::new(&desc, Ground::Rolling, start_mps(&desc));
                client.tyres(tyres);
                client.step(hard(0));
                client.put(server.chassis(), server.wheels());
                client.round_trip();
                for tick in from..from + 60 {
                    server.step(hard(tick));
                    client.step(hard(tick));
                }
                let (metres, degrees) = server.apart(&client);
                println!(
                    "{} {tyres:?} from {from}: {:.1} mm, {degrees:.3} degrees",
                    desc.name,
                    1e3 * metres
                );
                worst = (worst.0.max(metres), worst.1.max(degrees));
            }
        }
    }
    assert!(worst.0 < 0.05 && worst.1 < 0.5, "{worst:?}");
}

/// The module spec's gate: the state rounded on every tick for a second of hard driving. At Full:
/// a predicted vehicle always is, and a Reduced one is between two halves on every other tick.
#[test]
fn net_roundtrip_drift() {
    let (mut far, mut worst) = (0, (0.0f32, 0.0f32));
    for desc in every() {
        for tyres in TyreModelKind::ALL {
            for from in (0..300).step_by(50) {
                let mut whole = Drive::new(&desc, Ground::Rolling, start_mps(&desc));
                let mut rounded = Drive::new(&desc, Ground::Rolling, start_mps(&desc));
                for drive in [&mut whole, &mut rounded] {
                    drive.tyres(tyres);
                    for tick in 0..from {
                        drive.step(hard(tick));
                    }
                }
                for tick in from..from + 60 {
                    whole.step(hard(tick));
                    rounded.round_trip();
                    rounded.step(hard(tick));
                }
                let (metres, degrees) = whole.apart(&rounded);
                println!(
                    "{} {tyres:?} each tick from {from}: {:.1} mm, {degrees:.3} degrees",
                    desc.name,
                    1e3 * metres
                );
                let gears = [&whole, &rounded].map(|d| d.wheels().drivetrain().gear);
                if metres >= 0.05 || degrees >= 0.5 {
                    far += 1;
                    assert_ne!(gears[0], gears[1], "{metres} m, {degrees}");
                }
                worst = (worst.0.max(metres), worst.1.max(degrees));
            }
        }
    }
    // A gearbox shifts at a bare threshold, so half a millimetre can decide a gear. On the in-house step it does in one of these.
    let few = usize::from(PhysicsWorldDesc::default().in_house_step);
    assert!(
        far <= few && worst.0 < 0.1 && worst.1 < 1.0,
        "{far}, {worst:?}"
    );
}

/// Rounded on every tick for a minute, a parked vehicle still holds a slope.
#[test]
fn a_parked_vehicle_does_not_creep_on_rounded_state() {
    for desc in every() {
        let mut drive = Drive::on_slope(&desc, 20.0);
        let parked = VehicleInput {
            brake: 1.0,
            handbrake: true,
            ..VehicleInput::default()
        };
        for _ in 0..180 {
            drive.step(parked);
        }
        let from = drive.chassis().position;
        for _ in 0..3600 {
            drive.round_trip();
            drive.step(parked);
        }
        let crept = drive.chassis().position.relative_to(from).length();
        println!("{} crept {:.2} mm", desc.name, 1e3 * crept);
        assert!(crept < 0.01, "{} crept {crept} m", desc.name);
    }
}

/// Every tick of a drive: its size, and that bytes and rounding give back the same state.
#[test]
fn a_net_state_is_small_and_whole() {
    let (car, bike) = (examples::car().unwrap(), examples::motorbike().unwrap());
    let (truck, bicycle) = (examples::truck().unwrap(), examples::bicycle().unwrap());
    for (desc, ground, expected) in [
        (&car, Ground::Rolling, (32, 34)),
        (&car, Ground::Ice, (34, 36)),
        (&car, Ground::Patches, (40, 42)),
        (&bike, Ground::Rolling, (22, 24)),
        (&bicycle, Ground::Rolling, (22, 24)),
        (&truck, Ground::Rolling, (41, 43)),
        // Six wheels on grounds of their own: over the limit, and accepted (VEH-25).
        (&truck, Ground::Patches, (54, 56)),
    ] {
        let name = &desc.name;
        let mut drive = Drive::new(desc, ground, start_mps(desc));
        assert_eq!(drive.net_state(), VehicleNetState::default());
        assert_eq!(size(&drive.net_state()), 1, "nothing before the first step");
        let (mut largest, mut shifting) = (0, 0);
        for tick in 0..600 {
            drive.step(hard(tick));
            let net = drive.net_state();
            let mut bytes = Vec::new();
            net.to_bytes(&mut bytes);
            assert_eq!(VehicleNetState::from_bytes(&bytes).unwrap(), net);
            if drive.wheels().drivetrain().shift_left_s > 0.0 {
                shifting = shifting.max(bytes.len());
            } else {
                largest = largest.max(bytes.len());
            }
            let chassis = drive.chassis();
            let unpacked = net.unpack(&drive.model, &chassis, DT).unwrap();
            let again = VehicleNetState::pack(&drive.model, &chassis, DT, &unpacked);
            assert_eq!(again, net, "tick {tick}: rounding twice is rounding once");
        }
        println!("{name} on {ground:?}: {largest} bytes, {shifting} in a shift");
        assert_eq!((largest, shifting), expected, "{name} on {ground:?}");
        let six_grounds = desc.wheel_count() == 6 && ground == Ground::Patches;
        assert!(shifting <= 48 || six_grounds, "the hard limit");
    }
}

/// A motorbike that moves, but by less than a step of the drift, in the finer form of that.
#[test]
fn a_crawl_takes_two_bits_more() {
    let mut drive = Drive::on_slope(&examples::motorbike().unwrap(), 20.0);
    let mut largest = [0, 0];
    for tick in 0..240 {
        drive.step(VehicleInput {
            brake: 1.0,
            handbrake: true,
            gear_request: match tick {
                120 => GearRequest::Set(1),
                150 => GearRequest::Set(2),
                _ => GearRequest::None,
            },
            ..VehicleInput::default()
        });
        let net = drive.net_state();
        if format!("{net:?}").contains("Crawl(") {
            let shifts = drive.wheels().drivetrain().shift_left_s > 0.0;
            let largest = &mut largest[usize::from(shifts)];
            *largest = size(&net).max(*largest);
        }
    }
    assert_eq!(largest, [23, 25]);
}

/// Whether nobody holds it any more is the last bit of a two-wheeler's count.
#[test]
fn a_fallen_motorbike_is_fallen_over_the_network() {
    let mut drive = Drive::new(&examples::motorbike().unwrap(), Ground::Slabs, 15.0);
    for tick in 0..10 {
        drive.step(hard(tick));
    }
    drive.kick(1000.0, 0.4);
    for tick in 10..90 {
        drive.step(hard(tick));
    }
    assert!(drive.wheels().has_fallen());
    let lies = drive.net_state();
    let mut bytes = Vec::new();
    lies.to_bytes(&mut bytes);
    assert_eq!(VehicleNetState::from_bytes(&bytes).unwrap(), lies);
    let held = without(&drive.wheels(), &["fallen"]);
    let held = VehicleNetState::pack(&drive.model, &drive.chassis(), DT, &held);
    assert!(!lies.is_near(&held));
    drive.round_trip();
    assert!(drive.wheels().has_fallen());
}

/// A landing bends the tyres and compresses the springs further than any driving does.
#[test]
fn a_landing_survives_rounding() {
    for desc in every() {
        for (tyres, height) in TyreModelKind::ALL.map(|t| [(t, 0.5), (t, 1.0)]).concat() {
            let mut whole = Drive::new(&desc, Ground::Rolling, start_mps(&desc));
            let mut rounded = Drive::new(&desc, Ground::Rolling, start_mps(&desc));
            for drive in [&mut whole, &mut rounded] {
                drive.tyres(tyres);
                for tick in 0..20 {
                    drive.step(hard(tick));
                }
                drive.lift(height);
            }
            let (mut flew, mut landed) = (false, false);
            for tick in 20..80 {
                whole.step(hard(tick));
                rounded.round_trip();
                rounded.step(hard(tick));
                let down = whole.wheels().grounded();
                flew |= down == 0;
                landed |= flew && down > 0;
            }
            assert!(landed, "{} landed", desc.name);
            let (metres, degrees) = whole.apart(&rounded);
            println!(
                "{} {tyres:?} landing from {height} m: {:.1} mm, {degrees:.3} degrees",
                desc.name,
                1e3 * metres
            );
            // The cart bounces off its landing, and comes down on one wheel a tick sooner or not. From other heights it does on the
            // backend too, and by more.
            let in_house = PhysicsWorldDesc::default().in_house_step;
            let tilts = if in_house && desc.name == examples::gravity_cart().unwrap().name {
                2.0
            } else {
                0.5
            };
            assert!(metres < 0.05 && degrees < tilts, "{metres} m, {degrees}");
        }
    }
}

/// A gear asked for in the last tick of a shift is still to be taken when the shift is over.
#[test]
fn a_gear_asked_for_as_a_shift_ends_is_not_lost() {
    let desc = examples::car().unwrap();
    let mut drive = Drive::new(&desc, Ground::Slabs, 15.0);
    let ask = |gear_request| VehicleInput {
        throttle: 0.5,
        gear_request,
        ..VehicleInput::default()
    };
    // Out of neutral there is no shift.
    drive.step(ask(GearRequest::Set(2)));
    drive.step(ask(GearRequest::Set(3)));
    while drive.wheels().drivetrain().shift_left_s > 0.0 {
        drive.step(ask(GearRequest::Up));
    }
    let waits = *drive.wheels().drivetrain();
    assert_eq!((waits.gear, waits.asked), (3, GearRequest::Up));
    let net = drive.net_state();
    let mut bytes = Vec::new();
    net.to_bytes(&mut bytes);
    assert_eq!(VehicleNetState::from_bytes(&bytes).unwrap(), net);
    // Nothing left of a shift and no gear to take is no state: of the six bits of what is asked
    // for, only clearing the one that is set is refused. They follow the start, the wheels' count,
    // the engine, the gear, the shift's flag, what is left of it and its torque.
    let asked = 1 + 5 + 14 + 6 + 1 + 10 + 10;
    let refused = (asked..asked + 6).filter(|bit| {
        let mut bytes = bytes.clone();
        bytes[bit / 8] ^= 1 << (bit % 8);
        VehicleNetState::from_bytes(&bytes).is_err()
    });
    assert_eq!(refused.collect::<Vec<_>>(), [asked]);
    drive.round_trip();
    assert_eq!(drive.wheels().drivetrain().asked, GearRequest::Up);
    drive.step(ask(GearRequest::None));
    assert_eq!(drive.wheels().drivetrain().gear, 4);
}

/// A model reloaded in mid-shift with a gearbox that shifts at once still reads its own state.
#[test]
fn a_model_reloaded_in_mid_shift_reads_its_own_state() {
    let mut car = examples::car().unwrap();
    let mut drive = Drive::new(&car, Ground::Slabs, 15.0);
    let mut tick = 0;
    while drive.wheels().drivetrain().shift_left_s <= 0.0 {
        drive.step(hard(tick));
        tick += 1;
        assert!(tick < 600, "it shifts");
    }
    car.gearbox.as_mut().unwrap().shift_time_s = 0.0;
    drive.reload(&car);
    let net = drive.net_state();
    let wheels = net.unpack(&drive.model, &drive.chassis(), DT).unwrap();
    assert_eq!(wheels.drivetrain().shift_left_s, 0.0);
}

fn size(net: &VehicleNetState) -> usize {
    let mut bytes = Vec::new();
    net.to_bytes(&mut bytes);
    bytes.len()
}

#[test]
fn a_state_of_another_vehicle_is_refused() {
    let mut car = Drive::new(&examples::car().unwrap(), Ground::Slabs, 15.0);
    for tick in 0..60 {
        car.step(hard(tick));
    }
    let net = car.net_state();
    let bike = VehicleModel::new(examples::motorbike().unwrap()).unwrap();
    let mut geared = examples::car().unwrap();
    geared.gearbox.as_mut().unwrap().ratios.truncate(1);
    let geared = VehicleModel::new(geared).unwrap();
    assert!(car.wheels().drivetrain().gear > 1);
    for model in [bike, geared] {
        assert_eq!(
            net.unpack(&model, &car.chassis(), DT),
            Err(VehicleError::NetStateMismatch)
        );
    }
    // Before its first step a vehicle has nothing to send, and starts as a new one does.
    let new = VehicleNetState::default();
    assert_eq!(
        new.unpack(&car.model, &car.chassis(), DT),
        Ok(Wheels::default())
    );
    let mut bytes = Vec::new();
    net.to_bytes(&mut bytes);
    for cut in 0..bytes.len() {
        assert!(VehicleNetState::from_bytes(&bytes[..cut]).is_err());
    }
    bytes.push(0);
    assert!(VehicleNetState::from_bytes(&bytes).is_err());
}

/// A body held out of its first step (NETC-22) has its wheels from the step that first moves it.
#[test]
fn a_held_vehicles_second_step_is_another_ones_first() {
    let desc = examples::car().unwrap();
    let mut held = Drive::new(&desc, Ground::Slabs, 10.0);
    let mut free = Drive::new(&desc, Ground::Slabs, 10.0);
    let vehicle = held.vehicle;
    let physics = held.world.resource_mut::<PhysicsWorld>().unwrap();
    physics.hold_first_step(vehicle);
    held.step(hard(0));
    assert_eq!(held.wheels(), Wheels::default(), "no wheels while held");
    for tick in 0..30 {
        held.step(hard(tick));
        free.step(hard(tick));
        assert_eq!(held.state(), free.state(), "tick {tick}");
    }
    assert!(free.wheels().grounded() > 0);
}

/// Prediction's own way back: the body's state alone, without physics' contact cache, and one
/// vehicle stepped among others.
#[test]
fn one_vehicle_steps_again_alone() {
    let desc = examples::car().unwrap();
    let mut drive = Drive::new(&desc, Ground::Rolling, 15.0);
    for tick in 0..100 {
        drive.step(hard(tick));
    }
    let body = drive.body();
    let physics = drive.world.resource::<PhysicsWorld>().unwrap();
    let filter = PhysicsSnapshotFilter::only([body]);
    let (saved, wheels) = (physics.snapshot_filtered(&filter).unwrap(), drive.wheels());
    for tick in 100..116 {
        drive.step(hard(tick));
    }
    let end = (drive.chassis(), drive.wheels());
    drive.restore(&saved, wheels);
    for tick in 100..116 {
        drive.resimulate(&hard(tick));
    }
    assert_eq!((drive.chassis(), drive.wheels()), end);
}
