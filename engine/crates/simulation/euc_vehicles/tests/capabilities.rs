//! VEH-11: what a vehicle is said to be able to do, against what it does when it is driven.
#![allow(dead_code)]

#[path = "../src/manoeuvre/rig.rs"]
mod rig;

use euc_physics::PhysicsWorldDesc;
use euc_vehicles::{
    capabilities, damage_vehicle, examples, vehicle_capabilities, DamageEffects, TyreModelKind,
    VehicleCapabilities, VehicleClass, VehicleDesc, VehicleInput, VehicleModel,
};
use rig::{Ground, Line, Rig, Sample, Setup, DT, G};

/// Takes a share of the health of each of these.
type Damage = &'static [(&'static str, f32)];

fn hurt(rig: &mut Rig, damage: Damage) {
    // It has its damage from its first tick on.
    rig.step(VehicleInput::default());
    let model = VehicleModel::new(rig.desc.clone()).unwrap();
    for (name, share) in damage {
        let id = model.damage_component(name).unwrap();
        let most = rig.desc.damage.components[usize::from(id.0)].max_health;
        damage_vehicle(&mut rig.world, rig.vehicle, id, share * most, None).unwrap();
    }
}

fn said(desc: &VehicleDesc, damage: Damage, grip: f32) -> VehicleCapabilities {
    let mut rig = Rig::new(desc, setup(grip), 0.0, 10.0, 0.0);
    hurt(&mut rig, damage);
    // Settled, so its wheels stand on the ground that is asked about.
    for _ in 0..60 {
        rig.step(VehicleInput::default());
    }
    let model = VehicleModel::new(desc.clone()).unwrap();
    let state = rig.world.get(rig.vehicle).copied();
    let effects = state.map_or_else(DamageEffects::default, |state| {
        DamageEffects::of(desc, &state)
    });
    let of_model = capabilities(&model, &effects, grip);
    assert_eq!(
        vehicle_capabilities(&rig.world, rig.vehicle),
        Some(of_model)
    );
    of_model
}

fn setup(grip: f32) -> Setup {
    Setup {
        grip,
        ..Setup::new(TyreModelKind::Brush, Ground::Slabs)
    }
}

fn mean(samples: &[Sample], of: fn(&Sample) -> f32) -> f32 {
    samples.iter().map(of).sum::<f32>() / samples.len() as f32
}

fn most_of(samples: &[Sample], ticks: usize, of: fn(&Sample) -> f32) -> f32 {
    samples
        .windows(ticks)
        .map(|part| mean(part, of))
        .fold(0.0, f32::max)
}

/// `seconds` with the throttle down: the speed at the end, and the hardest pull over half a second.
fn launch(desc: &VehicleDesc, damage: Damage, grip: f32, from: f32, seconds: f32) -> [f32; 2] {
    let mut rig = Rig::new(desc, setup(grip), from, 3800.0, 0.0);
    hurt(&mut rig, damage);
    for _ in 0..(seconds / DT) as usize {
        let input = VehicleInput {
            throttle: 1.0,
            steer: rig.follow(Line::Straight),
            ..VehicleInput::default()
        };
        rig.step(input);
    }
    [rig.now().speed, most_of(&rig.samples, 30, |s| s.along)]
}

/// The mean from the brakes' first bite to a crawl.
fn stop(desc: &VehicleDesc, damage: Damage, grip: f32, from: f32) -> f32 {
    let mut rig = Rig::new(desc, setup(grip), from, 400.0, 0.0);
    hurt(&mut rig, damage);
    let begin = rig.samples.len() + 15;
    while rig.now().speed > 2.0 && rig.samples.len() < 3000 {
        let input = VehicleInput {
            brake: 1.0,
            steer: rig.follow(Line::Straight),
            ..VehicleInput::default()
        };
        rig.step(input);
    }
    -mean(&rig.samples[begin..], |s| s.along)
}

/// The most a circle is held with, in g.
fn across(desc: &VehicleDesc, damage: Damage, grip: f32, radius: f32) -> f32 {
    let line = Line::Circle(radius);
    let from_g = match desc.class {
        VehicleClass::Bicycle => 0.4,
        VehicleClass::Truck => 0.45,
        _ => 0.5,
    };
    let mut speed = (from_g * grip * G * radius).sqrt();
    let mut rig = Rig::new(desc, setup(grip), speed, 2.0 * radius, 0.0);
    hurt(&mut rig, damage);
    rig.cruise(line, speed, 6.0);
    let from = rig.samples.len();
    while rig.samples.len() < from + 3600 {
        rig.cruise(line, speed, DT * 1.5);
        speed += 0.25 * DT;
        let now = rig.now();
        if ((now.right_m - radius).hypot(now.ahead_m) - radius).abs() > 1.0 {
            break;
        }
    }
    // The rider's weight holds some of a lean, so for a moment the tyres may give more than it takes.
    let ticks = if desc.wheel_count() == 2 { 240 } else { 60 };
    most_of(&rig.samples[from..], ticks, |s| s.across) / G
}

/// The wider of the circles at each lock at a crawl.
fn radius(desc: &VehicleDesc, damage: Damage, grip: f32) -> f32 {
    [1.0f32, -1.0]
        .map(|side| {
            let mut rig = Rig::new(desc, setup(grip), 1.5, 40.0, 0.0);
            hurt(&mut rig, damage);
            for _ in 0..240 {
                let mut input = VehicleInput {
                    steer: side,
                    ..VehicleInput::default()
                };
                rig.hold(&mut input, 1.5);
                rig.step(input);
            }
            let end = &rig.samples[rig.samples.len() - 60..];
            // The origin's own way, which is not along the vehicle.
            let went = (end[59].right_m - end[0].right_m).hypot(end[59].ahead_m - end[0].ahead_m);
            let turned = mean(end, |s| s.yaw_rate).abs() * 59.0 * DT;
            // A chord of the circle.
            0.5 * went / (0.5 * turned).sin()
        })
        .into_iter()
        .fold(0.0, f32::max)
}

/// Checks each number to a tenth of what the drives come to. `missed` names those that are not, with
/// how far off they are (build spec, VEH-11).
fn check(
    desc: &VehicleDesc,
    damage: Damage,
    grip: f32,
    (from, circle): (f32, f32),
    missed: &[(&str, f32)],
) {
    let says = said(desc, damage, grip);
    let mut pairs = vec![
        ("decel", says.max_decel_mps2, stop(desc, damage, grip, from)),
        (
            "across",
            says.max_lateral_g,
            across(desc, damage, grip, circle),
        ),
        (
            "radius",
            says.min_turn_radius_m.unwrap(),
            radius(desc, damage, grip),
        ),
    ];
    if desc.engine.is_some() {
        // From near it: the last of it takes minutes.
        let near = 0.95 * says.max_speed_mps;
        let top = launch(desc, damage, grip, near, 55.0)[0];
        pairs.push(("speed", says.max_speed_mps, top));
        let accel = launch(desc, damage, grip, 0.0, 8.0)[1];
        pairs.push(("accel", says.max_accel_mps2, accel));
    } else {
        assert_eq!((says.max_speed_mps, says.max_accel_mps2), (0.0, 0.0));
    }
    for (what, says, does) in pairs {
        let off = says / does - 1.0;
        println!(
            "{what}: says {says:.3}, does {does:.3}, off {:.1} %",
            100.0 * off
        );
        match missed.iter().find(|(name, _)| *name == what) {
            Some((_, known)) => assert!((off - known).abs() < 0.02, "{what} is off by {off}"),
            None => assert!(off.abs() <= 0.1, "{what} is off by {off}"),
        }
    }
}

#[test]
fn a_car() {
    check(&examples::car().unwrap(), &[], 1.0, (28.0, 40.0), &[]);
}

#[test]
fn a_car_on_ice() {
    check(&examples::car().unwrap(), &[], 0.25, (15.0, 80.0), &[]);
}

#[test]
fn a_cart() {
    let cart = examples::gravity_cart().unwrap();
    check(&cart, &[], 1.0, (11.0, 10.0), &[]);
}

#[test]
fn a_hatchback() {
    let desc = examples::hatchback().unwrap();
    check(&desc, &[], 1.0, (28.0, 40.0), &[]);
}

#[test]
fn a_sports_car() {
    let desc = examples::sports_car().unwrap();
    check(&desc, &[], 1.0, (28.0, 40.0), &[]);
}

#[test]
fn an_suv() {
    check(&examples::suv().unwrap(), &[], 1.0, (28.0, 40.0), &[]);
}

/// On a wide circle: on one of 40 m its three axles do not track, and it holds less.
#[test]
fn a_truck() {
    check(&examples::truck().unwrap(), &[], 1.0, (22.0, 80.0), &[]);
}

#[test]
fn a_motorbike() {
    let bike = examples::motorbike().unwrap();
    check(&bike, &[], 1.0, (28.0, 40.0), &[]);
    check(&bike, &[], 0.25, (15.0, 80.0), &[]);
}

#[test]
fn a_bicycle() {
    let bicycle = examples::bicycle().unwrap();
    check(&bicycle, &[], 1.0, (11.0, 15.0), &[]);
    check(&bicycle, &[], 0.25, (8.0, 40.0), &[]);
}

#[test]
fn a_car_with_a_worn_engine_and_a_bent_steering() {
    let damage = &[("engine", 0.5), ("steering", 0.5)];
    check(&examples::car().unwrap(), damage, 1.0, (28.0, 40.0), &[]);
}

/// A burst driven tyre turns the car as it pulls away, and the stability assist closes the throttle
/// on it. Without the assists it comes within 2 % of what is said.
#[test]
fn a_car_with_a_burst_tyre() {
    let car = examples::car().unwrap();
    // The in-house step has less of the scraping rim's drag on it.
    let accel = match PhysicsWorldDesc::default().in_house_step {
        true => 0.169,
        false => 0.209,
    };
    let missed = &[("accel", accel)];
    check(&car, &[("tyre_rear_left", 1.0)], 1.0, (28.0, 40.0), missed);
}

#[test]
fn damage_takes_from_what_it_should() {
    let car = examples::car().unwrap();
    let whole = said(&car, &[], 1.0);
    let dead = said(&car, &[("engine", 1.0)], 1.0);
    assert_eq!((dead.max_speed_mps, dead.max_accel_mps2), (0.0, 0.0));
    assert_eq!(dead.max_decel_mps2, whole.max_decel_mps2);
    // Burst.
    let lame = said(&car, &[("tyre_front_left", 1.0)], 1.0);
    assert!(lame.max_decel_mps2 < whole.max_decel_mps2, "{lame:?}");
    assert!(lame.max_lateral_g < whole.max_lateral_g, "{lame:?}");
}

#[test]
fn a_grip_that_is_none_is_none() {
    let model = VehicleModel::new(examples::car().unwrap()).unwrap();
    let none = capabilities(&model, &DamageEffects::default(), 0.0);
    assert_eq!(none.max_accel_mps2, 0.0);
    assert_eq!(none.max_decel_mps2, 0.0);
    assert_eq!(none.max_lateral_g, 0.0);
    for grip in [-1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(capabilities(&model, &DamageEffects::default(), grip), none);
    }
}

/// Every example, the hulls too.
#[test]
fn every_example_answers_with_numbers() {
    for (name, ron) in examples::ALL {
        let model = VehicleModel::new(VehicleDesc::from_ron(ron).unwrap()).unwrap();
        let says = capabilities(&model, &DamageEffects::default(), 1.0);
        println!("{name}: {says:?}");
        if model.desc().class == VehicleClass::Boat {
            // Water has no grip to turn or brake on, so a boat's rudder and its astern are not here.
            // `hull.rs` drives each.
            let (speed, accel) = match name {
                "boat" => (14.0..18.0, 2.0..5.0),
                "speedboat" => (23.0..27.0, 4.0..5.0),
                "jet_ski" => (23.5..28.0, 6.0..8.0),
                _ => panic!("{name} has no range"),
            };
            assert!(speed.contains(&says.max_speed_mps), "{says:?}");
            assert!(accel.contains(&says.max_accel_mps2), "{says:?}");
            assert_eq!((says.max_lateral_g, says.min_turn_radius_m), (0.0, None));
        } else {
            assert!(
                says.max_decel_mps2 > 1.0 && says.max_lateral_g > 0.5,
                "{name}"
            );
            assert!(says.min_turn_radius_m.is_some(), "{name}");
        }
    }
    let mut stiff = examples::car().unwrap();
    for axle in &mut stiff.axles {
        axle.max_steer_rad = 0.0;
    }
    let model = VehicleModel::new(stiff).unwrap();
    let says = capabilities(&model, &DamageEffects::default(), 1.0);
    assert_eq!(says.min_turn_radius_m, None);
}
