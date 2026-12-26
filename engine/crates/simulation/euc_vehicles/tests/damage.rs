//! VEH-12: what a vehicle's damage does to how it drives, and how it comes to it.

mod support;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, Resource, SystemDesc, World, WorldDesc};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, RigidBody, ShapeRef, SimJobs,
    Velocity, WorldTransform,
};
use euc_vehicles::{
    damage_vehicle, examples, repair_vehicle, sample_curve, spawn_vehicle, AssistMask,
    BumpStopDamageDesc, ChassisKinematics, DamageComponentDesc, DamageComponentId, DamageEffects,
    DamagePart, DamagePhase, Fidelity, GearRequest, KinematicPath, StruckSide, TyreModelKind,
    Vehicle, VehicleDamage, VehicleDamageNetState, VehicleDesc, VehicleError, VehicleEvent,
    VehicleFocus, VehicleInput, VehicleLod, VehicleModel, VehicleModels, VehicleSettings,
    VehicleSpawn, VehicleTelemetry, VehiclesPlugin, Wheels, DAMAGE,
};
use support::*;

const CAR: AssetId = AssetId(1);
const G: f32 = 9.81;
const RAD_S_PER_RPM: f32 = std::f32::consts::TAU / 60.0;

/// The example car, with wheels that can come off as well.
fn car() -> VehicleDesc {
    let mut desc = examples::car().unwrap();
    for wheel in 0..4 {
        desc.damage.components.push(DamageComponentDesc {
            name: format!("wheel_{wheel}"),
            part: DamagePart::Wheel(wheel),
            reach_m: 0.5,
            ..DamageComponentDesc::default()
        });
    }
    desc
}

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

fn assists(drive: &mut Drive, assists: AssistMask) {
    let settings = drive.world.resource_mut::<VehicleSettings>().unwrap();
    settings.assists = assists;
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn throttle(throttle: f32) -> VehicleInput {
    VehicleInput {
        throttle,
        ..VehicleInput::default()
    }
}

/// Every vehicle event, for a test to read.
#[derive(Default)]
struct Told(Vec<VehicleEvent>);
impl Resource for Told {}

fn listen(world: &mut World) {
    world.insert_resource(Told::default());
    world.add_system_after(
        DAMAGE,
        SystemDesc {
            name: "test.told",
            reads: &[],
            writes: &[],
        },
        move |world| {
            let events: Vec<VehicleEvent> = world.read_events();
            world.resource_mut::<Told>().unwrap().0.extend(events);
        },
    );
}

fn told(world: &World) -> &[VehicleEvent] {
    &world.resource::<Told>().unwrap().0
}

/// The energy of the chassis and of what turns.
fn energy(drive: &Drive) -> f32 {
    let desc = drive.model.desc();
    let chassis = drive.chassis();
    let [cx, cy, cz] = desc.chassis.com_offset;
    let com = chassis
        .position
        .offset(chassis.rotation.rotate(Vec3::new(cx, cy, cz)));
    let spin = chassis.rotation.inverse().rotate(chassis.angular);
    let [ix, iy, iz] = desc.chassis.inertia;
    let turning = ix * spin.x * spin.x + iy * spin.y * spin.y + iz * spin.z * spin.z;
    let wheels: f32 = drive
        .wheels()
        .states()
        .iter()
        .enumerate()
        .map(|(index, w)| desc.axles[index / 2].wheel.inertia * w.spin_rad_s * w.spin_rad_s)
        .sum();
    desc.chassis.mass_kg * (G * com.0.y as f32 + 0.5 * chassis.linear.dot(chassis.linear))
        + 0.5 * (turning + wheels)
}

/// A whole vehicle's step does not know that there is such a thing as damage.
#[test]
fn a_whole_car_drives_as_one_that_cannot_be_damaged() {
    let mut without = car();
    without.damage.components.clear();
    without.damage.can_burn = false;
    let mut drives = [car(), without].map(|desc| Drive::new(&desc, Ground::Rolling, 12.0));
    for tick in 0..400 {
        for drive in &mut drives {
            let t = tick as f32 * DT;
            drive.step(VehicleInput {
                steer: 0.5 * (2.0 * t).sin(),
                brake: f32::from(u8::from(tick % 100 > 80)),
                ..throttle(f32::from(u8::from(tick % 100 < 60)))
            });
        }
    }
    assert!(drives[0].state() == drives[1].state());
    let has = |drive: &Drive| drive.world.get::<VehicleDamage>(drive.vehicle).is_some();
    assert!(has(&drives[0]) && !has(&drives[1]));
}

/// The engine at half its function pulls half as hard in every gear, by hand.
#[test]
fn a_damaged_engine_pulls_less() {
    let mut desc = car();
    desc.gearbox.as_mut().unwrap().automatic = false;
    desc.aero.drag_coefficient = 0.0;
    desc.aero.lift_by_speed.clear();
    let engine = desc.engine.clone().unwrap();
    let gearbox = desc.gearbox.clone().unwrap();
    let radius = desc.axles[1].wheel.radius_m;
    for gear in [2usize, 3, 4, 5, 6] {
        for works in [1.0, 0.5, 0.25] {
            let ratio = gearbox.ratios[gear - 1] * gearbox.final_drive;
            let start = 3_000.0 * RAD_S_PER_RPM / ratio * radius;
            let mut drive = Drive::new(&desc, Ground::Slabs, start);
            assists(&mut drive, AssistMask::NONE);
            drive.step(throttle(0.0));
            drive.hurt("engine", 1.0 - works);
            drive.step(VehicleInput {
                gear_request: GearRequest::Set(gear as i32),
                ..throttle(0.0)
            });
            for _ in 0..75 {
                drive.step(throttle(0.8));
            }
            let now = |drive: &Drive| {
                let speed = -drive.chassis().linear.z;
                (speed, drive.wheels().drivetrain().engine_rpm())
            };
            let (from, rpm) = now(&drive);
            for _ in 0..30 {
                drive.step(throttle(0.8));
            }
            let (to, after) = now(&drive);
            let gained = (to - from) / 0.5;
            let rpm = 0.5 * (rpm + after);
            // Health is felt in 256 steps.
            let works = drive.effects().engine();
            let nm = 0.8 * works * sample_curve(&engine.torque_curve, rpm)
                - 0.2 * engine.engine_brake_nm * rpm / engine.redline_rpm;
            let turning = 4.0 * desc.axles[0].wheel.inertia + engine.inertia * ratio * ratio;
            let mass = desc.chassis.mass_kg;
            let rolling = desc.axles[0].wheel.tyre.rolling_resistance * mass * G;
            let by_hand = (nm * ratio / radius - rolling) / (mass + turning / radius.powi(2));
            println!("gear {gear} at {works}: {gained} m/s2, by hand {by_hand}");
            assert!(
                (gained - by_hand).abs() < 0.02 * by_hand.abs().max(1.0),
                "gear {gear}"
            );
        }
    }
}

/// How fast a car that rolls out of gear slows from 20 m/s in half a second, in m/s2, with these
/// parts hurt by this share, and what turns with it, as mass.
fn slows(desc: &VehicleDesc, parts: &[String], share: f32, brake: f32, abs: bool) -> f32 {
    let mut desc = desc.clone();
    desc.gearbox.as_mut().unwrap().automatic = false;
    desc.aero.drag_coefficient = 0.0;
    desc.aero.lift_by_speed.clear();
    let mut drive = Drive::new(&desc, Ground::Slabs, 20.0);
    let mask = AssistMask {
        abs,
        ..AssistMask::NONE
    };
    assists(&mut drive, mask);
    drive.step(throttle(0.0));
    for part in parts {
        drive.hurt(part, share);
    }
    let input = |gear_request| VehicleInput {
        brake,
        gear_request,
        ..throttle(0.0)
    };
    drive.step(input(GearRequest::Set(0)));
    for _ in 0..45 {
        drive.step(input(GearRequest::None));
    }
    let from = drive.chassis().linear.length();
    for _ in 0..30 {
        drive.step(input(GearRequest::None));
    }
    (from - drive.chassis().linear.length()) / 0.5
}

/// Worn wheels brake by what is left of them, and burst tyres roll and hold as their rims do.
#[test]
fn worn_wheels_and_burst_tyres_slow_a_car_as_by_hand() {
    let desc = car();
    let mass = desc.chassis.mass_kg;
    let (front, rear) = (&desc.axles[0], &desc.axles[1]);
    let (radius, inertia) = (front.wheel.radius_m, front.wheel.inertia);
    let rolling = front.wheel.tyre.rolling_resistance * mass * G;
    let wheels: Vec<String> = (0..4).map(|w| format!("wheel_{w}")).collect();
    let sides = ["front_left", "front_right", "rear_left", "rear_right"];
    let tyres = sides.map(|side| format!("tyre_{side}"));

    for lost in [0.0, 0.5, 0.9] {
        let slowed = slows(&desc, &wheels, lost, 0.2, false);
        // Health is felt in 256 steps.
        let works = ((1.0 - lost) * 255.0f32).round() / 255.0;
        let brakes = 2.0 * 0.2 * works * (front.brake_torque_nm + rear.brake_torque_nm);
        let by_hand = (brakes / radius + rolling) / (mass + 4.0 * inertia / radius.powi(2));
        println!("{lost} of its wheels gone, braked: {slowed} m/s2, by hand {by_hand}");
        assert!((slowed / by_hand - 1.0).abs() < 0.02);
    }

    let rim = front.wheel.rim_radius();
    let slowed = slows(&desc, &tyres, 1.0, 0.0, false);
    let resists = front.wheel.rim_rolling_resistance * mass * G;
    let by_hand = resists / (mass + 4.0 * inertia / rim.powi(2));
    println!("on four rims: {slowed} m/s2, by hand {by_hand}");
    assert!((slowed / by_hand - 1.0).abs() < 0.02);

    // At the limit each axle holds its grip times its load, which leans forward as the car slows.
    let holds = |grip: f32, on_rims: bool| {
        let base = rear.position[2] - front.position[2];
        let com = desc.chassis.com_offset;
        let on_front = (rear.position[2] - com[2]) / base;
        let slowed = slows(&desc, if on_rims { &tyres } else { &[] }, 1.0, 1.0, true);
        let hub = front.wheel.suspension.rest_length_m
            - 0.25 * mass * G / front.wheel.suspension.spring_n_per_m;
        let height = com[1] - front.position[1] + hub + if on_rims { rim } else { radius };
        let leans = mass * slowed * height / base;
        let limit: f32 = [(front, on_front, leans), (rear, 1.0 - on_front, -leans)]
            .into_iter()
            .map(|(axle, share, leans)| {
                let load = 0.5 * (mass * G * share + leans);
                let tyre = &axle.wheel.tyre;
                let factor = 1.0 - tyre.load_sensitivity * (load / tyre.nominal_load_n).log2();
                2.0 * tyre.peak_mu * grip * factor * load
            })
            .sum();
        let by_hand = limit / mass;
        println!("grip {grip} at the limit: {slowed} m/s2, at most {by_hand}");
        slowed / by_hand
    };
    let (whole, burst) = (holds(1.0, false), holds(0.4, true));
    assert!((0.9..=1.01).contains(&whole), "{whole}");
    assert!((0.9..=1.01).contains(&burst), "{burst}");
}

/// A dead engine does not idle, and nothing starts it again: not a shift, not a push, not a
/// restored state, not a body it gets anew.
#[test]
fn a_dead_engine_stays_dead() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    for _ in 0..30 {
        drive.step(throttle(0.0));
    }
    assert!(drive.wheels().drivetrain().engine_rpm() > 500.0);
    drive.hurt("engine", 1.0);
    let mut turning = drive.wheels().drivetrain().engine_rad_s;
    // Its own drag, which goes with its speed, stops it.
    for _ in 0..900 {
        drive.step(throttle(1.0));
        let now = drive.wheels().drivetrain().engine_rad_s;
        assert!(now < turning);
        turning = now;
    }
    println!("{turning} rad/s left");
    assert!(turning < 1.0);
    let physics = drive.world.resource::<PhysicsWorld>().unwrap().snapshot();
    let saved = drive.wheels();
    for restored in [false, true] {
        if restored {
            drive.restore(&physics, saved);
        }
        for tick in 0..240 {
            drive.step(VehicleInput {
                gear_request: match tick {
                    20 => GearRequest::Set(1),
                    90 => GearRequest::Up,
                    _ => GearRequest::None,
                },
                ..throttle(1.0)
            });
            let now = drive.wheels().drivetrain().engine_rad_s;
            assert!(now <= turning, "tick {tick}: {now}");
        }
        assert!(drive.chassis().linear.z.abs() < 0.01);
    }
    // Without a body and back, and then with new wheels.
    for wheels_too in [false, true] {
        drive.fidelity(Fidelity::Kinematic);
        drive.step(throttle(1.0));
        if wheels_too {
            // Moved, it goes on with other wheels than it had.
            let at = drive
                .world
                .get_mut::<WorldTransform>(drive.vehicle)
                .unwrap();
            at.position = at.position.offset(Vec3::new(1.0, 0.0, 0.0));
        }
        drive.fidelity(Fidelity::Full);
        for _ in 0..30 {
            drive.step(throttle(1.0));
            assert!(drive.wheels().drivetrain().engine_rad_s <= turning);
        }
    }
    // Pushed along in gear it is turned over, and holds the car back.
    let speed_after = |dead: bool| {
        let mut desc = car();
        desc.gearbox.as_mut().unwrap().automatic = false;
        let mut drive = Drive::new(&desc, Ground::Slabs, 15.0);
        drive.step(throttle(0.0));
        if dead {
            drive.hurt("engine", 1.0);
        }
        drive.step(VehicleInput {
            gear_request: GearRequest::Set(3),
            ..throttle(0.0)
        });
        for _ in 0..120 {
            drive.step(throttle(0.0));
        }
        let turning = drive.wheels().drivetrain().engine_rpm();
        (-drive.chassis().linear.z, turning)
    };
    let (alive, dead) = (speed_after(false), speed_after(true));
    println!("in gear, alive {alive:?}, dead {dead:?}");
    assert!((alive.0 - dead.0).abs() < 0.05 && dead.1 > 1_000.0);
    repair_vehicle(&mut drive.world, drive.vehicle).unwrap();
    for _ in 0..60 {
        drive.step(throttle(0.0));
    }
    assert!(drive.wheels().drivetrain().engine_rpm() > 500.0);
}

/// Steering that was struck has less lock and pulls to that side, as much as by hand, and the
/// stability assist takes that for what the steering asks for.
#[test]
fn bent_steering_pulls_to_the_side_it_was_struck_on() {
    let desc = car();
    let steering = desc.damage.components.iter().find(|c| c.name == "steering");
    let (most, id) = (steering.unwrap().max_health, 5);
    let run = |side: f32, assists_on: bool, steer: f32| {
        let mut drive = Drive::new(&desc, Ground::Slabs, 12.0);
        let on = if assists_on {
            AssistMask::ALL
        } else {
            AssistMask::NONE
        };
        assists(&mut drive, on);
        drive.step(throttle(0.0));
        if side != 0.0 {
            let struck = drive.chassis().position.offset(Vec3::new(side, 0.0, -1.5));
            let struck = Some(struck);
            let id = DamageComponentId(id);
            damage_vehicle(&mut drive.world, drive.vehicle, id, 0.5 * most, struck).unwrap();
        }
        let input = VehicleInput {
            steer,
            ..throttle(0.1)
        };
        for _ in 0..180 {
            drive.step(input);
        }
        let chassis = drive.chassis();
        (chassis.angular.y, chassis.linear.length(), drive.effects())
    };
    for side in [-1.0, 1.0] {
        let (free, held) = (run(side, false, 0.0), run(side, true, 0.0));
        let effects = free.2;
        // Half the health: 0.3 + 0.7 / 2 of the lock, and 0.35 of 0.05 rad to the side.
        assert!((effects.steering() - 0.65).abs() < 2e-3);
        assert!((effects.misaligned_rad() - side * 0.05 * 0.35).abs() < 2e-4);
        // The bicycle model: the axles' slip under their loads, and the wheelbase.
        let (mass, com) = (desc.chassis.mass_kg, desc.chassis.com_offset[2]);
        let (front, rear) = (&desc.axles[0], &desc.axles[1]);
        let base = rear.position[2] - front.position[2];
        let gives = |axle: &euc_vehicles::AxleDesc, share: f32| {
            let tyre = &axle.wheel.tyre;
            let load = 0.5 * mass * G * share;
            mass * share / (2.0 * tyre.cornering_stiffness * load / tyre.nominal_load_n)
        };
        let on_front = (rear.position[2] - com) / base;
        let understeer = gives(front, on_front) - gives(rear, 1.0 - on_front);
        let speed = free.1;
        // To the right is a negative yaw rate.
        let by_hand = -effects.misaligned_rad() * speed / (base + understeer * speed * speed);
        println!("{side}: {} rad/s, by hand {by_hand}; {}", free.0, held.0);
        assert!((free.0 / by_hand - 1.0).abs() < 0.08);
        // And as a whole car does that is steered by that much.
        let steered = run(0.0, false, effects.misaligned_rad() / front.max_steer_rad);
        assert!((free.0 / steered.0 - 1.0).abs() < 1e-3, "{}", steered.0);
        assert!((held.0 / free.0 - 1.0).abs() < 0.02);
        // The assists do not work against it: they do what they do for that whole car.
        let steered = run(0.0, true, effects.misaligned_rad() / front.max_steer_rad);
        println!("{held:?} {steered:?}");
        assert!((held.0 / steered.0 - 1.0).abs() < 2e-3);
        assert!((held.1 - steered.1).abs() < 2e-3);
    }
    // Without a side it only steers less.
    let mut drive = Drive::new(&desc, Ground::Slabs, 12.0);
    drive.step(throttle(0.0));
    drive.hurt("steering", 0.5);
    assert_eq!(drive.damage().struck_side(), StruckSide::None);
    assert_eq!(drive.effects().misaligned_rad(), 0.0);
    drive.step(VehicleInput {
        steer: 1.0,
        ..throttle(0.0)
    });
    assists(&mut drive, AssistMask::NONE);
    drive.step(VehicleInput {
        steer: 1.0,
        ..throttle(0.0)
    });
    let steered = drive.wheels().states()[0].steer_rad;
    assert!((steered - 0.6 * drive.effects().steering()).abs() < 1e-6);
}

/// A burst front tyre holds the car back on its side as it rolls. Braked to the limit it holds less
/// than the other, and the car goes to that one's side.
#[test]
fn a_burst_tyre_pulls_the_car() {
    for esc in [false, true] {
        for (wheel, name) in [(0, "tyre_front_left"), (1, "tyre_front_right")] {
            let mut to_side = Vec::new();
            for brake in [0.0, 1.0] {
                let mut drive = Drive::new(&car(), Ground::Slabs, 25.0);
                assists(
                    &mut drive,
                    AssistMask {
                        abs: true,
                        esc,
                        ..AssistMask::NONE
                    },
                );
                drive.step(throttle(0.0));
                drive.hurt(name, 1.0);
                for _ in 0..45 {
                    drive.step(VehicleInput {
                        brake,
                        ..throttle(0.0)
                    });
                }
                assert!(drive.effects().is_burst(wheel));
                // To the left it turns with a positive yaw rate.
                let left = drive.chassis().angular.y;
                to_side.push(if wheel == 0 { left } else { -left });
            }
            println!("{name}, stability assist {esc}: {to_side:?} rad/s towards it");
            assert!(to_side[0] > 1e-3 && to_side[1] < -1e-3, "{to_side:?}");
        }
    }
}

/// A tyre bursts or a wheel comes off, standing and at speed, on either tick of a Reduced step: the
/// chassis falls by what it stood on, and nothing throws it.
#[test]
fn losing_a_wheel_gives_no_energy() {
    for (part, fidelity, speed, wait) in
        ["tyre_front_left", "wheel_0", "tyre_rear_right", "wheel_3"]
            .into_iter()
            .flat_map(|part| [Fidelity::Full, Fidelity::Reduced].map(|f| (part, f)))
            .flat_map(|(part, f)| [0.0f32, 30.0].map(|speed| (part, f, speed)))
            .flat_map(|(part, f, speed)| [0, 1].map(|wait| (part, f, speed, wait)))
    {
        let mut drive = Drive::new(&car(), Ground::Slabs, speed);
        drive.fidelity(fidelity);
        for _ in 0..90 + wait {
            drive.step(throttle(0.0));
        }
        let had = energy(&drive);
        drive.hurt(part, 1.0);
        let (mut most, mut up) = (had, 0.0f32);
        for _ in 0..120 {
            drive.step(throttle(0.0));
            most = most.max(energy(&drive));
            up = up.max(drive.chassis().linear.y);
        }
        println!(
            "{part} {fidelity:?} {speed} m/s +{wait}: {} J, {up} m/s",
            most - had
        );
        let chassis = drive.chassis();
        assert!(finite(chassis.linear) && chassis.position.0.y.is_finite());
        // The springs hold energy the sum above does not have.
        assert!(
            most - had < 60.0,
            "{part} {fidelity:?} {speed}: {}",
            most - had
        );
        assert!(up < 0.5, "{part} {fidelity:?} {speed}: {up}");
        let state = drive.wheels().states()[0];
        if part == "wheel_0" {
            assert!(!state.grounded && state.load_n == 0.0);
        }
    }
}

/// On ground of one shape with inner edges the bare corner of the chassis is caught by them on the
/// backend's detection: from 20 m/s it loses over 13 in one tick and is thrown up, as a plain box is. The
/// in-house one, which becomes the default with PHYS-11, slides it over them (PHYS-09b, PHYS-09d).
#[test]
fn a_lost_front_wheel_does_not_stop_a_car_dead() {
    let in_house = PhysicsWorldDesc {
        in_house_detection: true,
        ..PhysicsWorldDesc::default()
    };
    let mut drive = Drive::new_in(in_house, &car(), Ground::Rolling, 20.0);
    for _ in 0..90 {
        drive.step(throttle(0.0));
    }
    drive.hurt("wheel_0", 1.0);
    let (mut lost, mut up) = (0.0f32, 0.0f32);
    for _ in 0..240 {
        let before = drive.chassis().linear.length();
        drive.step(throttle(0.0));
        let chassis = drive.chassis();
        lost = lost.max(before - chassis.linear.length());
        up = up.max(chassis.linear.y);
    }
    println!("{lost} m/s lost in a tick, up at {up} m/s");
    assert!(lost < 1.0 && up < 1.0);
}

/// What its rim and a lost wheel leave of a car's height.
#[test]
fn a_car_stands_on_what_it_has_left() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    let settle = |drive: &mut Drive| {
        for _ in 0..240 {
            drive.step(throttle(0.0));
        }
        drive.chassis().position.0.y as f32
    };
    let whole = settle(&mut drive);
    for name in [
        "tyre_front_left",
        "tyre_front_right",
        "tyre_rear_left",
        "tyre_rear_right",
    ] {
        drive.hurt(name, 1.0);
    }
    let rims = settle(&mut drive);
    // 0.3 of the wheel's radius, on every wheel.
    let radius = car().axles[0].wheel.radius_m;
    println!("{whole} m, on the rims {rims} m");
    assert!((whole - rims - 0.3 * radius).abs() < 1e-3);
    // A wheel's sound and smoke are where the rim touches.
    assert!(drive.wheels().states().iter().all(|w| w.grounded));
}

/// A repaired vehicle stands on its springs, at rest and under way, and is not thrown there.
#[test]
fn a_repair_puts_a_vehicle_on_its_wheels() {
    for (parts, speed) in [
        (&["tyre_front_left"][..], 0.0),
        (&["wheel_0"], 0.0),
        (&["wheel_3", "tyre_front_left", "engine"], 0.0),
        (&["tyre_rear_left"], 20.0),
        (&["wheel_1", "steering"], 15.0),
    ] {
        for fidelity in [Fidelity::Full, Fidelity::Reduced] {
            let mut drive = Drive::new(&car(), Ground::Slabs, speed);
            drive.fidelity(fidelity);
            for _ in 0..60 {
                drive.step(throttle(0.0));
            }
            let ride = drive.chassis().position.0.y;
            for part in parts {
                drive.hurt(part, 1.0);
            }
            for _ in 0..90 {
                drive.step(throttle(0.0));
            }
            repair_vehicle(&mut drive.world, drive.vehicle).unwrap();
            assert!(drive.damage().is_whole());
            let (mut off, mut fastest) = (0.0f64, 0.0f32);
            for _ in 0..120 {
                drive.step(throttle(0.0));
                off = off.max((drive.chassis().position.0.y - ride).abs());
                fastest = fastest.max(drive.chassis().linear.y.abs());
            }
            println!("{parts:?} {fidelity:?} at {speed}: {off} m, {fastest} m/s");
            assert!(off < 0.02 && fastest < 0.3, "{parts:?} {off} {fastest}");
        }
    }
}

/// Where it cannot stand, nothing about it changes.
#[test]
fn a_repair_is_refused_where_the_vehicle_cannot_stand() {
    let refused = |drive: &mut Drive, why: &str| {
        let before = (drive.state(), drive.damage());
        let place = *drive.world.get::<WorldTransform>(drive.vehicle).unwrap();
        let result = repair_vehicle(&mut drive.world, drive.vehicle);
        assert!(
            matches!(result, Err(VehicleError::CannotRepair(text)) if text.contains(why)),
            "{why}: {result:?}"
        );
        assert!((drive.state(), drive.damage()) == before);
        let now = *drive.world.get::<WorldTransform>(drive.vehicle).unwrap();
        assert_eq!(now, place);
    };
    let burst = || {
        let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
        for _ in 0..30 {
            drive.step(throttle(0.0));
        }
        drive.hurt("tyre_front_left", 1.0);
        for _ in 0..90 {
            drive.step(throttle(0.0));
        }
        drive
    };
    let mut drive = burst();
    let mut chassis = drive.chassis();
    chassis.rotation = Quat::from_axis_angle(Vec3::Z, 1.6);
    let wheels = drive.wheels();
    drive.put(chassis, wheels);
    refused(&mut drive, "upright");

    let mut drive = burst();
    // Over the edge of 300 m of ground.
    let mut chassis = drive.chassis();
    chassis.position = at(0.0, 0.6, -150.0);
    drive.put(chassis, wheels);
    refused(&mut drive, "ground");

    let mut drive = burst();
    drive.lift(2.0);
    refused(&mut drive, "in the air");

    // Under a beam that is higher than the car on its rims and lower than on its tyres.
    let mut drive = burst();
    for name in ["tyre_front_right", "tyre_rear_left", "tyre_rear_right"] {
        drive.hurt(name, 1.0);
    }
    for _ in 0..90 {
        drive.step(throttle(0.0));
    }
    let roof = drive.chassis().position.0.y as f32 + 0.55;
    let beam = drive.world.spawn();
    let place = WorldTransform::at(at(0.0, roof + 0.55, 0.0));
    drive.world.insert(beam, place).unwrap();
    let shape = ShapeRef::cuboid(Vec3::new(5.0, 0.5, 5.0));
    drive.world.insert(beam, Collider::new(shape)).unwrap();
    drive.step(throttle(0.0));
    drive.step(throttle(0.0));
    refused(&mut drive, "in the way");
}

/// The parts a crash reaches, and no others.
#[test]
fn a_crash_damages_what_it_hits() {
    let hurt = |drive: &Drive| -> Vec<String> {
        let damage = drive.damage();
        let components = &drive.model.desc().damage.components;
        components
            .iter()
            .zip(damage.shares())
            .filter(|(_, share)| **share < 1.0)
            .map(|(c, _)| c.name.clone())
            .collect()
    };
    for (corner, scale) in [(false, 1.0), (true, 1.0), (false, 0.0)] {
        let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 15.0);
        listen(&mut drive.world);
        let settings = drive.world.resource_mut::<VehicleSettings>().unwrap();
        settings.impact_damage_scale = scale;
        let wall = drive.world.spawn();
        // Head on, or a post at the right corner.
        let (x, half) = if corner { (1.0, 0.25) } else { (0.0, 10.0) };
        drive
            .world
            .insert(wall, WorldTransform::at(at(x, 2.0, -12.0)))
            .unwrap();
        let shape = ShapeRef::cuboid(Vec3::new(half, 2.0, 1.0));
        drive.world.insert(wall, Collider::new(shape)).unwrap();
        for _ in 0..90 {
            drive.step(throttle(0.0));
        }
        let parts = hurt(&drive);
        println!(
            "corner {corner}, scale {scale}: {parts:?} {:?}",
            drive.damage().shares()
        );
        let has = |name: &str| parts.iter().any(|part| part == name);
        assert!(told(&drive.world)
            .iter()
            .any(|e| matches!(e, VehicleEvent::Impact { .. })));
        if scale == 0.0 {
            assert!(parts.is_empty());
            continue;
        }
        assert!(has("tyre_front_right") && !has("tyre_rear_left") && !has("tyre_rear_right"));
        assert!(!has("fuel_tank"));
        assert_eq!(has("tyre_front_left"), !corner);
        assert!(corner || has("engine"));
        // Each loss of health is told, and telemetry has the worst of it.
        let worst = drive
            .damage()
            .shares()
            .iter()
            .fold(1.0f32, |a, b| a.min(*b));
        let telemetry = drive.world.get::<VehicleTelemetry>(drive.vehicle).unwrap();
        assert_eq!(telemetry.damage.worst, worst);
        for name in &parts {
            let id = drive.model.damage_component(name).unwrap();
            let last = told(&drive.world).iter().rev().find_map(|e| match e {
                VehicleEvent::ComponentDamaged {
                    component, health, ..
                } if *component == id => Some(*health),
                _ => None,
            });
            let index = usize::from(id.0);
            let most = drive.model.desc().damage.components[index].max_health;
            assert_eq!(last, Some(drive.damage().shares()[index] * most));
        }
    }
}

/// Fire, the tick it explodes on, and that everything is told once.
#[test]
fn a_burning_vehicle_explodes_on_its_tick() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    listen(&mut drive.world);
    drive.step(throttle(0.0));
    let count = |drive: &Drive, of: fn(&VehicleEvent) -> bool| {
        told(&drive.world).iter().filter(|e| of(e)).count()
    };
    let fires: fn(&VehicleEvent) -> bool = |e| matches!(e, VehicleEvent::CaughtFire { .. });
    let blasts: fn(&VehicleEvent) -> bool = |e| matches!(e, VehicleEvent::Destroyed { .. });
    let bursts: fn(&VehicleEvent) -> bool =
        |e| matches!(e, VehicleEvent::TyreBurst { wheel: 1, .. });
    // Put out in time, it does not explode, and can burn again.
    drive.hurt("fuel_tank", 1.0);
    assert_eq!(drive.damage().phase(), DamagePhase::Burning);
    for _ in 0..479 {
        drive.step(throttle(0.0));
    }
    repair_vehicle(&mut drive.world, drive.vehicle).unwrap();
    assert!(drive.damage().is_whole());
    for _ in 0..60 {
        drive.step(throttle(0.0));
    }
    assert_eq!((count(&drive, fires), count(&drive, blasts)), (1, 0));
    drive.hurt("fuel_tank", 1.0);
    // More damage to what is gone is told no more.
    for _ in 0..3 {
        drive.hurt("fuel_tank", 1.0);
        drive.hurt("tyre_front_right", 1.0);
    }
    for tick in 1..=480 {
        assert_eq!(drive.damage().phase(), DamagePhase::Burning, "tick {tick}");
        drive.step(throttle(0.0));
    }
    assert_eq!(drive.damage().phase(), DamagePhase::Exploded);
    assert!(drive.damage().shares().iter().all(|share| *share == 0.0));
    let telemetry = drive.world.get::<VehicleTelemetry>(drive.vehicle).unwrap();
    assert_eq!(telemetry.damage.phase, DamagePhase::Exploded);
    assert!(telemetry.damage.is_lost(0) && telemetry.damage.worst == 0.0);
    for _ in 0..30 {
        drive.step(throttle(0.5));
    }
    assert_eq!((count(&drive, fires), count(&drive, blasts)), (2, 1));
    assert_eq!(count(&drive, bursts), 1);
    // A wreck lies still.
    assert!(drive.chassis().linear.length() < 0.2);
}

/// What has exploded does not drive, whatever its engine does at zero health, and if its
/// description gives the engine none.
#[test]
fn an_exploded_vehicle_does_not_drive() {
    let mut runs_on = car();
    let mut only_tank = examples::car().unwrap();
    runs_on.damage.components[0].function_at_zero = 0.3;
    let components = &mut only_tank.damage.components;
    components.retain(|component| component.part == DamagePart::FuelTank);
    for mut desc in [runs_on, only_tank] {
        desc.damage.explode_after_s = 0.5;
        let mut drive = Drive::new(&desc, Ground::Slabs, 0.0);
        drive.step(throttle(0.0));
        drive.hurt("fuel_tank", 1.0);
        assert!(!drive.effects().engine_is_dead());
        for _ in 0..40 {
            drive.step(throttle(0.0));
        }
        assert_eq!(drive.damage().phase(), DamagePhase::Exploded);
        assert!(drive.effects().engine_is_dead());
        // It comes down on what it has left, and rolls no further than its engine still turned.
        let stood = drive.chassis().position;
        for _ in 0..300 {
            drive.step(throttle(1.0));
        }
        let moved = drive.chassis().position.relative_to(stood).length();
        let speed = drive.chassis().linear.length();
        println!("exploded: {moved} m on, {speed} m/s");
        assert!(moved < 0.5 && speed < 0.1);
        let mut bytes = Vec::new();
        VehicleDamageNetState::pack(&drive.damage()).to_bytes(&mut bytes);
        let net = VehicleDamageNetState::from_bytes(&bytes, &drive.model).unwrap();
        let sent = net.unpack(&drive.model).unwrap();
        assert_eq!(DamageEffects::of(&desc, &sent), drive.effects());
    }
}

/// Refused calls, and a world that does not decide damage.
#[test]
fn damage_is_refused_where_it_makes_no_sense() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    let id = DamageComponentId(0);
    let car = drive.vehicle;
    // Before its first tick it has none.
    let early = damage_vehicle(&mut drive.world, car, id, 1.0, None);
    assert_eq!(early, Err(VehicleError::NoDamage(car)));
    drive.step(throttle(0.0));
    for amount in [-1.0, f32::NAN, f32::INFINITY] {
        let result = damage_vehicle(&mut drive.world, car, id, amount, None);
        assert!(matches!(result, Err(VehicleError::InvalidDamage(_))));
    }
    let none = DamageComponentId(200);
    let unknown = damage_vehicle(&mut drive.world, car, none, 1.0, None);
    assert_eq!(unknown, Err(VehicleError::UnknownDamageComponent(200)));
    assert!(drive.damage().is_whole());
    assert_eq!(
        damage_vehicle(&mut drive.world, car, id, 30.0, None),
        Ok(70.0)
    );
    drive.hurt("fuel_tank", 1.0);
    let settings = drive.world.resource_mut::<VehicleSettings>().unwrap();
    settings.takes_damage = false;
    let before = drive.damage();
    for _ in 0..600 {
        drive.step(throttle(0.0));
    }
    let off = damage_vehicle(&mut drive.world, car, id, 1.0, None);
    assert_eq!(off, Err(VehicleError::DamageOff));
    let off = repair_vehicle(&mut drive.world, car);
    assert_eq!(off, Err(VehicleError::DamageOff));
    // Not even the fire's clock runs.
    assert_eq!(drive.damage(), before);
}

/// The model's reload keeps the damage of the same parts and starts others whole.
#[test]
fn a_reloaded_model_keeps_the_damage_of_the_same_parts() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    drive.step(throttle(0.0));
    drive.hurt("engine", 0.4);
    let mut same = car();
    same.damage.components[0].max_health = 500.0;
    drive.reload(&same);
    drive.step(throttle(0.0));
    assert!((drive.damage().shares()[0] - 0.6).abs() < 1e-6);
    // One that is worn is not another vehicle's.
    let mut renamed = car();
    renamed.damage.components[0].name = "motor".to_string();
    drive.reload(&renamed);
    drive.step(throttle(0.0));
    assert!(drive.damage().is_whole());
    renamed.damage.components.clear();
    drive.reload(&renamed);
    drive.step(throttle(0.0));
    assert!(drive.world.get::<VehicleDamage>(drive.vehicle).is_none());
}

/// Every health that can be sent comes back as the same effects.
#[test]
fn a_damage_net_state_is_whole() {
    let model = VehicleModel::new(car()).unwrap();
    let count = model.desc().damage.components.len();
    let mut seen = 0;
    for health in 0..=255u8 {
        for (side, phase) in [(0, 0), (1, 1), (2, 2)] {
            // As written by hand: every other component has this health.
            let mask: u32 = if health == 255 {
                0
            } else {
                (0..count).step_by(2).map(|i| 1 << i).sum()
            };
            let mut bytes = mask.to_le_bytes()[..count.div_ceil(8)].to_vec();
            bytes.push(side | phase << 2);
            bytes.extend((0..mask.count_ones()).map(|_| health));
            let net = VehicleDamageNetState::from_bytes(&bytes, &model).unwrap();
            let damage = net.unpack(&model).unwrap();
            let again = VehicleDamageNetState::pack(&damage);
            assert_eq!(again, net);
            let mut out = Vec::new();
            again.to_bytes(&mut out);
            assert_eq!(out, bytes);
            let there = again.unpack(&model).unwrap();
            let effects = DamageEffects::of(model.desc(), &damage);
            assert_eq!(DamageEffects::of(model.desc(), &there), effects);
            seen += 1;
        }
    }
    assert_eq!(seen, 768);
    // What a server has is felt as what it sends.
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    drive.step(throttle(0.0));
    let mut rng = Rng::stream(0x7665_6831, StreamId(2));
    for _ in 0..500 {
        let components = &model.desc().damage.components;
        let part = components[rng.next_u32() as usize % components.len()]
            .name
            .clone();
        drive.hurt(&part, 0.07 * (rng.next_u32() as f32 / u32::MAX as f32));
        let net = VehicleDamageNetState::pack(&drive.damage());
        let there = net.unpack(&model).unwrap();
        assert_eq!(DamageEffects::of(model.desc(), &there), drive.effects());
    }
    let whole = VehicleDamageNetState::pack(&Drive::damage(&{
        let mut fresh = Drive::new(&car(), Ground::Slabs, 0.0);
        fresh.step(throttle(0.0));
        fresh
    }));
    let mut bytes = Vec::new();
    whole.to_bytes(&mut bytes);
    assert_eq!(bytes, [0, 0, 0]);
    let mut wrong = vec![
        vec![],
        vec![0],
        vec![0, 0],
        vec![0, 0, 0, 0],
        vec![1, 0, 0],
        vec![1, 0, 0, 255],
        vec![1, 0, 0, 3, 3],
        vec![0, 0, 3],
        vec![0, 0, 0b1100],
        vec![0, 0, 0b1_0000],
    ];
    // A bit for a component there is not.
    wrong.push(vec![0, 0x80, 0, 9]);
    for bytes in wrong {
        let result = VehicleDamageNetState::from_bytes(&bytes, &model);
        assert_eq!(result, Err(VehicleError::NetStateMismatch), "{bytes:?}");
    }
    // Only nothing is 0, and only everything is 255.
    for (share, byte) in [(0.999, 1), (0.0001, 254)] {
        let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
        drive.step(throttle(0.0));
        drive.hurt("engine", share);
        let mut bytes = Vec::new();
        VehicleDamageNetState::pack(&drive.damage()).to_bytes(&mut bytes);
        assert_eq!(bytes.last(), Some(&byte), "{share}");
    }
    let other = VehicleModel::new(examples::boat().unwrap()).unwrap();
    assert!(whole.unpack(&other).is_err());
}

/// 5 s of a car that is damaged as it drives.
fn hard(tick: usize) -> VehicleInput {
    let t = tick as f32 * DT;
    VehicleInput {
        steer: 0.4 * (t * 2.3).sin(),
        brake: if tick % 140 > 115 { 0.8 } else { 0.0 },
        ..throttle(if tick % 140 < 90 { 0.8 } else { 0.0 })
    }
}

fn harm(drive: &mut Drive, tick: usize) {
    match tick {
        40 => drive.hurt("steering", 0.3),
        70 => drive.hurt("tyre_front_left", 1.0),
        101 => drive.hurt("fuel_tank", 1.0),
        120 => drive.hurt("engine", 0.6),
        171 => drive.hurt("wheel_3", 1.0),
        _ => {}
    }
}

/// A restore on any tick repeats, damage and fire included, in both halves of a Reduced step.
#[test]
fn a_damaged_drive_runs_again_bit_for_bit() {
    let mut desc = car();
    desc.damage.explode_after_s = 2.0;
    for fidelity in [Fidelity::Full, Fidelity::Reduced] {
        let mut drive = Drive::new(&desc, Ground::Rolling, 10.0);
        drive.fidelity(fidelity);
        let mut saved = Vec::new();
        for tick in 0..280 {
            if tick % 23 > 20 && tick > 23 {
                saved.push((
                    tick,
                    drive.world.snapshot_ron().unwrap(),
                    drive.world.resource::<PhysicsWorld>().unwrap().snapshot(),
                ));
            }
            harm(&mut drive, tick);
            drive.step(hard(tick));
        }
        let hash = drive.world.state_hash().unwrap();
        assert_eq!(drive.damage().phase(), DamagePhase::Exploded);
        for (from, ecs, physics) in saved {
            drive.world.restore_ron(&ecs).unwrap();
            drive
                .world
                .resource_mut::<PhysicsWorld>()
                .unwrap()
                .restore(&physics)
                .unwrap();
            for tick in from..280 {
                harm(&mut drive, tick);
                drive.step(hard(tick));
            }
            assert_eq!(
                drive.world.state_hash().unwrap(),
                hash,
                "{fidelity:?} from {from}"
            );
        }
    }
}

/// Forty cars, a third of them Reduced, that lose something different as they drive: the same on
/// any number of workers.
#[test]
fn damaged_traffic_is_the_same_on_any_number_of_workers() {
    let run = |workers: usize| {
        let mut world = road();
        world.insert_resource(SimJobs::new(workers));
        let cars: Vec<Entity> = (0..40)
            .map(|index| {
                let (column, row) = ((index % 8) as f32, (index / 8) as f32);
                let place = at(-40.0 + 11.0 * column, 0.8, 120.0 - 30.0 * row);
                let mut spawn = VehicleSpawn::at(CAR, place);
                spawn.velocity.linear.z = -12.0;
                if index % 3 == 0 {
                    spawn.fidelity = Fidelity::Reduced;
                }
                spawn_vehicle(&mut world, &spawn).unwrap()
            })
            .collect();
        for tick in 0..240 {
            let model = world.resource::<VehicleModels>().unwrap().get(CAR);
            let parts = model.unwrap().desc().damage.components.len();
            for (index, car) in cars.iter().enumerate() {
                world.insert(*car, hard(tick + 7 * index)).unwrap();
                if tick == 20 + 3 * index {
                    let component = DamageComponentId((index % parts) as u8);
                    let amount = if index % 4 == 0 { 25.0 } else { 1e3 };
                    damage_vehicle(&mut world, *car, component, amount, None).unwrap();
                }
            }
            world.run_schedule();
        }
        let damaged = cars
            .iter()
            .filter(|car| !world.get::<VehicleDamage>(**car).unwrap().is_whole())
            .count();
        assert_eq!(damaged, 40);
        let physics = world.resource::<PhysicsWorld>().unwrap().state_hash();
        (world.state_hash().unwrap(), physics)
    };
    let alone = run(1);
    for workers in [0, 4, 14] {
        assert_eq!(run(workers), alone, "{workers} workers");
    }
}

/// An owner that predicts its damaged car from what the server sends ends where the server does,
/// also when a tyre bursts in the middle.
#[test]
fn a_damaged_car_is_predicted() {
    let mut worst = (0.0f32, 0.0f32);
    for tyres in TyreModelKind::ALL {
        for burst_at in [None, Some(20)] {
            for from in [100usize, 160, 220] {
                let mut server = Drive::new(&car(), Ground::Rolling, 15.0);
                let mut owner = Drive::new(&car(), Ground::Rolling, 15.0);
                let settings = owner.world.resource_mut::<VehicleSettings>().unwrap();
                settings.takes_damage = false;
                for drive in [&mut server, &mut owner] {
                    drive.tyres(tyres);
                    drive.step(throttle(0.0));
                }
                server.hurt("engine", 0.37);
                server.hurt("steering", 0.21);
                if burst_at.is_none() {
                    server.hurt("tyre_rear_left", 1.0);
                }
                let send = |server: &Drive, owner: &mut Drive| {
                    let mut bytes = Vec::new();
                    VehicleDamageNetState::pack(&server.damage()).to_bytes(&mut bytes);
                    let net = VehicleDamageNetState::from_bytes(&bytes, &owner.model).unwrap();
                    owner.set_damage(net.unpack(&owner.model).unwrap());
                };
                for tick in 1..from {
                    server.step(hard(tick));
                }
                send(&server, &mut owner);
                owner.put(server.chassis(), server.wheels());
                owner.round_trip();
                for tick in from..from + 60 {
                    if burst_at == Some(tick - from) {
                        server.hurt("tyre_front_right", 1.0);
                        // The owner runs again from this tick with what it is sent.
                        send(&server, &mut owner);
                    }
                    server.step(hard(tick));
                    owner.step(hard(tick));
                    owner.round_trip();
                }
                let (metres, degrees) = server.apart(&owner);
                println!(
                    "{tyres:?} burst at {burst_at:?} from {from}: {metres} m, {degrees} degrees"
                );
                worst = (worst.0.max(metres), worst.1.max(degrees));
            }
        }
    }
    assert!(worst.0 < 0.05 && worst.1 < 0.5, "{worst:?}");
}

/// Any damage, any driver, any motion: numbers.
#[test]
fn no_damage_makes_a_number_run_away() {
    let mut rng = Rng::stream(0x7665_6831, StreamId(1));
    let mut pick =
        |low: f32, high: f32| low + (high - low) * (rng.next_u32() as f32 / u32::MAX as f32);
    let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
    for _ in 0..30 {
        drive.step(throttle(0.0));
    }
    let whole = drive.damage();
    let stands = drive.chassis();
    let mut wheels = drive.wheels();
    for round in 0..10_000 {
        drive.set_damage(whole);
        let count = whole.shares().len();
        for index in 0..count {
            let id = DamageComponentId(index as u8);
            let amount = if pick(0.0, 1.0) < 0.3 {
                1e6
            } else {
                pick(0.0, 100.0)
            };
            let side = Some(stands.position.offset(Vec3::new(pick(-1.0, 1.0), 0.0, 0.0)));
            damage_vehicle(&mut drive.world, drive.vehicle, id, amount, side).unwrap();
        }
        if round % 7 == 0 {
            wheels = Wheels::default();
        }
        if round % 97 == 0 {
            let settings = drive.world.resource_mut::<VehicleSettings>().unwrap();
            settings.tyre_model = TyreModelKind::ALL[round / 97 % 2];
            drive.fidelity([Fidelity::Full, Fidelity::Reduced][round / 97 % 3 % 2]);
        }
        let chassis = ChassisKinematics {
            position: stands
                .position
                .offset(Vec3::new(0.0, pick(-0.25, 0.2), 0.0)),
            rotation: Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.3), pick(-0.1, 0.1)),
            linear: Vec3::new(pick(-10.0, 10.0), pick(-3.0, 3.0), pick(-60.0, 40.0)),
            angular: Vec3::new(pick(-1.0, 1.0), pick(-2.0, 2.0), pick(-1.0, 1.0)),
            ..stands
        };
        let input = VehicleInput {
            throttle: pick(-0.2, 1.2),
            brake: pick(-1.0, 1.0),
            steer: pick(-1.0, 1.0),
            handbrake: pick(0.0, 1.0) > 0.8,
            gear_request: GearRequest::Set(pick(-2.0, 7.0) as i32),
            ..VehicleInput::default()
        };
        let forces = drive.step_from(&input, &chassis, &mut wheels);
        assert!(forces
            .impulses()
            .iter()
            .all(|(impulse, at)| finite(*impulse) && at.0.y.is_finite()));
        for (index, wheel) in wheels.states().iter().enumerate() {
            assert!(
                wheel.spin_rad_s.is_finite() && wheel.spin_rad_s.abs() < 5_000.0,
                "{wheel:?}"
            );
            assert!(wheel
                .deflection_m
                .iter()
                .chain(&wheel.force_n)
                .all(|x| x.is_finite()));
            assert!(!drive.effects().is_lost(index) || !wheel.grounded);
        }
        assert!(wheels.drivetrain().engine_rad_s.is_finite());
    }
}

/// A road of 400 m with cars on it whose fidelity follows their distance.
fn road() -> World {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(SimJobs::new(0));
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    models.insert(CAR, VehicleModel::new(car()).unwrap());
    let floor = world.spawn();
    world
        .insert(floor, WorldTransform::at(at(0.0, -1.0, 0.0)))
        .unwrap();
    let shape = ShapeRef::cuboid(Vec3::new(200.0, 1.0, 200.0));
    world.insert(floor, Collider::new(shape)).unwrap();
    world
}

fn look(world: &mut World, up: f32) {
    let focus = world.resource_mut::<VehicleFocus>().unwrap();
    focus.0 = vec![at(0.0, up, 0.0)];
}

fn fidelity(world: &World, car: Entity) -> Fidelity {
    world.get::<Vehicle>(car).unwrap().fidelity
}

fn on_road(world: &mut World, path: bool, speed: f32) -> Entity {
    let mut spawn = VehicleSpawn::at(CAR, at(0.0, 0.8, 100.0));
    spawn.velocity.linear.z = -speed;
    let car = spawn_vehicle(world, &spawn).unwrap();
    world.insert(car, VehicleLod::default()).unwrap();
    if path {
        let line = [at(0.0, 0.0, 180.0), at(0.0, 0.0, -180.0)];
        let path = KinematicPath::new(&line, speed).unwrap().starting_at(80.0);
        world.insert(car, path).unwrap();
    }
    car
}

fn break_part(world: &mut World, car: Entity, name: &str) {
    let model = world.resource::<VehicleModels>().unwrap().get(CAR).unwrap();
    let id = model.damage_component(name).unwrap();
    damage_vehicle(world, car, id, 1e6, None).unwrap();
}

/// On a path, only what can follow it does.
#[test]
fn a_crippled_car_does_not_follow_a_path() {
    for part in ["tyre_rear_left", "wheel_0", "engine"] {
        // It breaks near by, and the player leaves.
        let mut world = road();
        let car = on_road(&mut world, true, 10.0);
        look(&mut world, 10.0);
        for _ in 0..30 {
            world.run_schedule();
        }
        assert_eq!(fidelity(&world, car), Fidelity::Full);
        break_part(&mut world, car, part);
        look(&mut world, 900.0);
        for _ in 0..180 {
            world.run_schedule();
        }
        assert_eq!(fidelity(&world, car), Fidelity::Reduced, "{part}");
        assert!(world.get::<RigidBody>(car).is_some());

        // It breaks far away, on its path: it gets a body and rolls out.
        let mut world = road();
        let car = on_road(&mut world, true, 10.0);
        look(&mut world, 900.0);
        for _ in 0..120 {
            world.run_schedule();
        }
        assert_eq!(fidelity(&world, car), Fidelity::Kinematic);
        // Less than half worn, it goes on as it did.
        let model = world.resource::<VehicleModels>().unwrap().get(CAR).unwrap();
        let steering = model.damage_component("steering").unwrap();
        damage_vehicle(&mut world, car, steering, 20.0, None).unwrap();
        world.run_schedule();
        assert_eq!(fidelity(&world, car), Fidelity::Kinematic);
        let settings = world.resource_mut::<VehicleSettings>().unwrap();
        settings.max_lod_changes_per_tick = 0;
        break_part(&mut world, car, part);
        for _ in 0..10 {
            world.run_schedule();
        }
        assert_eq!(
            fidelity(&world, car),
            Fidelity::Kinematic,
            "no changes left"
        );
        let settings = world.resource_mut::<VehicleSettings>().unwrap();
        settings.max_lod_changes_per_tick = 4;
        let mut ticks = 0;
        while fidelity(&world, car) == Fidelity::Kinematic {
            world.run_schedule();
            ticks += 1;
            assert!(ticks < 150, "{part}");
        }
        let mut fastest = 0.0f32;
        for _ in 0..200 {
            world.run_schedule();
            let velocity = world.get::<Velocity>(car).unwrap();
            fastest = fastest.max(velocity.linear.y);
            assert!(finite(velocity.linear));
        }
        println!("{part}: a body after {ticks} ticks, up at {fastest} m/s");
        assert_eq!(fidelity(&world, car), Fidelity::Reduced);
        assert!(fastest < 0.6, "{part}: {fastest}");
    }
}

/// A wreck that lies still gives its body up like any parked car, and gets it back as it lay.
#[test]
fn a_wreck_parks_without_a_body() {
    for parts in [
        &["tyre_front_left"][..],
        &["engine"],
        &["wheel_0"],
        &["wheel_1", "wheel_3"],
    ] {
        let mut world = road();
        let car = on_road(&mut world, false, 0.0);
        look(&mut world, 10.0);
        for _ in 0..30 {
            world.run_schedule();
        }
        for part in parts {
            break_part(&mut world, car, part);
        }
        for _ in 0..240 {
            world.run_schedule();
        }
        look(&mut world, 900.0);
        let mut ticks = 0;
        while fidelity(&world, car) != Fidelity::Kinematic {
            world.run_schedule();
            ticks += 1;
            assert!(ticks < 240, "{parts:?} {:?}", world.get::<Wheels>(car));
        }
        let lay = *world.get::<WorldTransform>(car).unwrap();
        for _ in 0..30 {
            world.run_schedule();
        }
        assert!(world.get::<RigidBody>(car).is_none());
        look(&mut world, 10.0);
        for _ in 0..120 {
            world.run_schedule();
        }
        assert_eq!(fidelity(&world, car), Fidelity::Full);
        let now = *world.get::<WorldTransform>(car).unwrap();
        let moved = now.position.relative_to(lay.position).length();
        println!("{parts:?}: no body after {ticks} ticks, back within {moved} m");
        // A chassis that lies on a corner crawls a little, with and without a break: 6 mm/s here.
        assert!(moved < 0.02, "{parts:?}: {moved}");

        // One whose tyre bursts while it has no body comes down on the rim before it gets one.
        look(&mut world, 900.0);
        for _ in 0..240 {
            world.run_schedule();
        }
        assert_eq!(fidelity(&world, car), Fidelity::Kinematic);
        break_part(&mut world, car, "tyre_rear_left");
        look(&mut world, 10.0);
        let mut fastest = 0.0f32;
        for _ in 0..240 {
            world.run_schedule();
            fastest = fastest.max(world.get::<Velocity>(car).map_or(0.0, |v| v.linear.y.abs()));
        }
        assert_eq!(fidelity(&world, car), Fidelity::Full, "{parts:?}");
        assert!(fastest < 0.6, "{parts:?}: {fastest}");
    }
}

/// The step that was taken before the damage is given whole, and no step of two ticks follows it.
#[test]
fn a_burst_ends_the_steps_of_two_ticks() {
    let mut world = road();
    let car = on_road(&mut world, false, 15.0);
    look(&mut world, 250.0);
    let mut stepped = Vec::new();
    for tick in 0..200 {
        if tick == 120 || tick == 121 {
            // On either tick of a pair: the second time it is another tyre.
            let part = ["tyre_front_left", "tyre_rear_left"][tick - 120];
            break_part(&mut world, car, part);
        }
        let before = world.get::<Wheels>(car).copied();
        world.run_schedule();
        stepped.push(world.get::<Wheels>(car).copied() != before);
    }
    let count = |from: usize, to: usize| stepped[from..to].iter().filter(|s| **s).count();
    assert_eq!(count(100, 120), 10);
    assert_eq!(
        count(122, 136),
        14,
        "a step a tick: {:?}",
        &stepped[118..140]
    );
    // On its rims it rolls along as steadily, and goes back to them.
    assert_eq!(count(180, 200), 10);
}

/// The health of the four tyres of the example car.
fn tyres(drive: &Drive) -> [f32; 4] {
    let shares = drive.damage();
    std::array::from_fn(|wheel| shares.shares()[1 + wheel])
}

/// Drives a car straight over a kerb that is under its right wheels alone, and says what is left of
/// its tyres.
fn over_a_kerb(speed: f32, height: f32, back: f32, fidelity: Fidelity) -> Drive {
    let mut drive = Drive::new(&car(), Ground::Slabs, speed);
    drive.start_back(back);
    drive.fidelity(fidelity);
    let half = Vec3::new(5.0, 0.5 * height, 40.0);
    drive.block(Vec3::new(5.1, half.y, -half.z - 3.0), half);
    for _ in 0..(10.0 / speed / DT) as usize + 30 {
        drive.step(VehicleInput::default());
    }
    drive
}

/// Wherever the ticks fall, a kerb bursts the tyres that meet it at 15 m/s and leaves them whole at
/// 3 m/s, with nothing done to the side that stays on the road.
#[test]
fn a_kerb_bursts_the_tyre_that_meets_it_fast() {
    for (speed, height) in [(15.0, 0.15), (25.0, 0.15), (3.0, 0.12), (3.0, 0.15)] {
        let mut left = Vec::new();
        for phase in 0..30 {
            let back = phase as f32 / 30.0 * speed * DT;
            let drive = over_a_kerb(speed, height, back, Fidelity::Full);
            let now = tyres(&drive);
            // At 25 m/s it throws the car up, which comes down on its other side.
            if speed < 20.0 {
                assert_eq!([now[0], now[2]], [1.0; 2], "the wheels beside the kerb");
            }
            assert_eq!(drive.damage().struck_side(), StruckSide::None);
            if speed < 10.0 {
                assert_eq!(now, [1.0; 4]);
            } else {
                assert!(now[1] == 0.0 && drive.effects().is_burst(1), "{now:?}");
            }
            left.push((now[1], now[3]));
        }
        println!("{height} m at {speed} m/s, front and rear: {left:?}");
    }
}

/// To a Reduced car's single ray every kerb is a step.
#[test]
fn only_a_full_vehicle_feels_a_kerb() {
    for speed in [3.0, 15.0] {
        let drive = over_a_kerb(speed, 0.15, 0.0, Fidelity::Reduced);
        assert!(drive.damage().is_whole());
    }
}

/// Dropped flat from 3 m it bursts all four, from 1 m none, and between the two each side loses
/// the same.
#[test]
fn a_flat_landing_hurts_all_tyres_alike() {
    for (height, least, most) in [
        (0.3, 1.0, 1.0),
        (1.0, 1.0, 1.0),
        (2.1, 0.05, 1.0),
        (3.0, 0.0, 0.0),
    ] {
        for part in 0..6 {
            let mut drive = Drive::new(&car(), Ground::Slabs, 0.0);
            listen(&mut drive.world);
            drive.step(VehicleInput::default());
            drive.lift(height + 0.1 + 0.01 * part as f32);
            for _ in 0..120 {
                drive.step(VehicleInput::default());
            }
            let now = tyres(&drive);
            println!("{height} m: {now:?}");
            assert!(now.iter().all(|left| (least..=most).contains(left)));
            assert!(height < 2.0 || now[0] < 1.0);
            assert_eq!([now[0], now[2]], [now[1], now[3]]);
            let burst = |e: &&VehicleEvent| matches!(e, VehicleEvent::TyreBurst { .. });
            let burst = told(&drive.world).iter().filter(burst).count();
            assert_eq!(burst, if most == 0.0 { 4 } else { 0 });
        }
    }
}

/// From the height at which its chassis comes down on the ground too, wherever the ticks fall.
#[test]
fn the_hardest_landings_burst_every_tyre() {
    let mut missed = Vec::new();
    for speed in [0.0, 15.0] {
        for step in 0..180 {
            let height = 3.0 + 0.05 * step as f32;
            let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, speed);
            drive.step(VehicleInput::default());
            drive.lift(height);
            for _ in 0..150 {
                drive.step(VehicleInput::default());
            }
            if tyres(&drive) != [0.0; 4] {
                missed.push((speed, height, tyres(&drive)));
            }
        }
    }
    assert!(missed.is_empty(), "{} missed: {missed:?}", missed.len());
}

/// A wheel is hurt as its tyre is, and a world may turn that down or off.
#[test]
fn what_a_landing_takes_is_scaled() {
    let lost = |scale: f32| {
        let mut desc = car();
        let stop = Some(BumpStopDamageDesc {
            harmless_mps: 3.0,
            ruinous_mps: 12.0,
        });
        for component in &mut desc.damage.components[1..] {
            if matches!(component.part, DamagePart::Tyre(_) | DamagePart::Wheel(_)) {
                component.bump_stop = stop;
            }
        }
        let mut drive = Drive::new(&desc, Ground::Slabs, 0.0);
        let settings = drive.world.resource_mut::<VehicleSettings>().unwrap();
        settings.impact_damage_scale = scale;
        drive.step(VehicleInput::default());
        drive.lift(2.1);
        for _ in 0..90 {
            drive.step(VehicleInput::default());
        }
        let damage = drive.damage();
        let wheels: [f32; 4] = std::array::from_fn(|wheel| damage.shares()[7 + wheel]);
        assert_eq!(wheels, tyres(&drive), "a wheel and its tyre");
        1.0 - wheels[0]
    };
    assert_eq!(lost(0.0), 0.0);
    let (half, whole) = (lost(0.5), lost(1.0));
    assert!(
        whole > 0.2 && (whole - 2.0 * half).abs() < 1e-5,
        "{half} {whole}"
    );
}

/// Rolling ground, joints and a car that is put somewhere else take nothing.
#[test]
fn ordinary_driving_hurts_no_wheel() {
    for (ground, speed) in [
        (Ground::Rolling, 12.0),
        (Ground::Rolling, 25.0),
        (Ground::Rolling, 35.0),
        (Ground::Terrain, 30.0),
        (Ground::Slabs, 40.0),
    ] {
        let mut drive = Drive::new(&car(), ground, speed);
        drive.start_back(100.0);
        let mut deepest = 0.0f32;
        for tick in 0..(200.0 / speed / DT) as usize {
            drive.step(VehicleInput {
                steer: 0.1 * (tick as f32 * DT).sin(),
                ..throttle(0.3)
            });
            let wheels = drive.wheels();
            deepest = wheels
                .states()
                .iter()
                .fold(deepest, |d, w| d.max(w.compression_m));
        }
        println!("{ground:?} at {speed} m/s: springs down to {deepest} m");
        assert!(drive.damage().is_whole());
    }
    for speed in [0.0, 30.0] {
        let mut drive = Drive::new(&car(), Ground::Slabs, speed);
        for _ in 0..30 {
            drive.step(VehicleInput::default());
        }
        drive.lift(-0.2);
        drive.step(VehicleInput::default());
        assert!(drive.wheels().states()[0].compression_m > 0.2);
        assert!(drive.damage().is_whole());
        // A repair stands it on its springs again.
        drive.hurt("tyre_front_left", 1.0);
        drive.step(VehicleInput::default());
        repair_vehicle(&mut drive.world, drive.vehicle).unwrap();
        for _ in 0..30 {
            drive.step(VehicleInput::default());
        }
        assert!(drive.damage().is_whole());
    }
}

/// A restore on any tick of the climb and of a landing comes to the same.
#[test]
fn a_blow_on_the_bump_stop_runs_again() {
    let mut drive = Drive::new(&car(), Ground::Slabs, 15.0);
    let half = Vec3::new(5.0, 0.075, 40.0);
    drive.block(Vec3::new(5.1, half.y, -half.z - 4.0), half);
    let mut saved = Vec::new();
    for tick in 0..150 {
        if tick == 50 {
            drive.lift(3.5);
        }
        saved.push((
            drive.world.snapshot_ron().unwrap(),
            drive.world.resource::<PhysicsWorld>().unwrap().snapshot(),
        ));
        drive.step(VehicleInput::default());
    }
    let (hash, left) = (drive.world.state_hash().unwrap(), tyres(&drive));
    assert!(left[1] == 0.0 && left[0] < 1.0, "{left:?}");
    for (from, (ecs, physics)) in saved.iter().enumerate() {
        drive.world.restore_ron(ecs).unwrap();
        let world = drive.world.resource_mut::<PhysicsWorld>().unwrap();
        world.restore(physics).unwrap();
        for tick in from..150 {
            // From there on it is in the snapshot.
            if tick == 50 && from < 50 {
                drive.lift(3.5);
            }
            drive.step(VehicleInput::default());
        }
        assert_eq!(drive.world.state_hash().unwrap(), hash, "from {from}");
    }
}

/// What the car's description says of a rim, a place and a bend is checked.
#[test]
fn a_description_that_makes_no_sense_is_refused() {
    type Wrong = fn(&mut VehicleDesc);
    let wrong: [(&str, Wrong); 9] = [
        ("rim_radius_m", |d| {
            d.axles[0].wheel.rim_radius_m = Some(0.4)
        }),
        ("rim_radius_m", |d| {
            d.axles[1].wheel.rim_radius_m = Some(0.1)
        }),
        ("rim_rolling_resistance", |d| {
            d.axles[0].wheel.rim_rolling_resistance = -0.1
        }),
        ("misalign_rad", |d| d.damage.misalign_rad = 1.0),
        ("reach_m", |d| d.damage.components[1].reach_m = -1.0),
        ("reach_m", |d| d.damage.components[0].position = None),
        ("bump_stop", |d| {
            d.damage.components[0].bump_stop = Some(BumpStopDamageDesc::default())
        }),
        ("harmless_mps", |d| {
            d.damage.components[1]
                .bump_stop
                .as_mut()
                .unwrap()
                .harmless_mps = -1.0
        }),
        ("ruinous_mps", |d| {
            d.damage.components[1]
                .bump_stop
                .as_mut()
                .unwrap()
                .ruinous_mps = 4.0
        }),
    ];
    for (field, change) in wrong {
        let mut desc = car();
        change(&mut desc);
        let err = desc.validate().unwrap_err().to_string();
        assert!(err.contains(field), "{err}");
    }
}
