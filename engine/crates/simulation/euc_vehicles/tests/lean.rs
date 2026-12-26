//! VEH-10: a two-wheeler is ridden: it stands, leans into its turns, brakes and pulls with what is
//! left of the ground, and falls when it is asked for too much. The bounds are those of the
//! delegated review (`reviews/veh10-ruling.md`).

mod support;

use euc_math::Vec3;
use euc_physics::WorldTransform;
use euc_vehicles::{
    examples, repair_vehicle, stand_up_vehicle, AssistMask, Fidelity, GearRequest, TyreModelKind,
    VehicleClass, VehicleDesc, VehicleError, VehicleEvent, VehicleInput, VehicleTelemetry,
};
use support::{Drive, Ground, DT};

const G: f32 = 9.81;
/// Bends of a second and a half are over their beginning.
const SETTLED: usize = 90;

/// To the right is positive. Angles are in degrees.
#[derive(Clone, Copy, Debug, Default)]
struct Now {
    lean: f32,
    speed: f32,
    yaw_rad_s: f32,
    /// How far the rear wheel goes to the side of where it points.
    slide: f32,
    steer: f32,
    loads: [f32; 2],
    height_m: f32,
    fallen: bool,
}

fn now(drive: &Drive) -> Now {
    let chassis = drive.chassis();
    let turn = chassis.rotation;
    let (up, nose) = (turn.rotate(Vec3::Y), turn.rotate(-Vec3::Z));
    let ahead = Vec3::new(nose.x, 0.0, nose.z).normalize_or_zero();
    let right = Vec3::new(-ahead.z, 0.0, ahead.x);
    let wheels = drive.wheels();
    let (speed, yaw_rad_s) = (chassis.linear.dot(ahead), -chassis.angular.y);
    let rear_m = drive.model.desc().axles[1].position[2];
    let sideways = chassis.linear.dot(right) - rear_m * yaw_rad_s;
    let slide = if speed > 1.0 {
        sideways.atan2(speed)
    } else {
        0.0
    };
    let of = |k: usize| wheels.states().get(k).copied().unwrap_or_default();
    Now {
        lean: up.dot(right).atan2(up.y).to_degrees(),
        speed,
        yaw_rad_s,
        slide: slide.to_degrees(),
        steer: of(0).steer_rad.to_degrees(),
        loads: [0, 1].map(|k| of(k).load_n),
        height_m: chassis.position.0.y as f32,
        fallen: wheels.has_fallen(),
    }
}

/// A motorbike with a hand on its throttle that holds a speed, unless told not to.
struct Ride {
    drive: Drive,
    hold: Option<f32>,
    pressed: f32,
    log: Vec<Now>,
    ejected: Vec<Vec3>,
}

impl Ride {
    fn new(ground: Ground, fidelity: Fidelity, speed: f32) -> Self {
        Self::on(&examples::motorbike().unwrap(), ground, fidelity, speed)
    }

    fn on(desc: &VehicleDesc, ground: Ground, fidelity: Fidelity, speed: f32) -> Self {
        Self::with(desc, TyreModelKind::Brush, ground, fidelity, speed)
    }

    /// Settled at a speed, in the gear for it.
    fn with(
        desc: &VehicleDesc,
        tyres: TyreModelKind,
        ground: Ground,
        fidelity: Fidelity,
        speed: f32,
    ) -> Self {
        let mut drive = Drive::new(desc, ground, speed);
        drive.tyres(tyres);
        Self::from(drive, fidelity, speed)
    }

    fn from(mut drive: Drive, fidelity: Fidelity, speed: f32) -> Self {
        drive.fidelity(fidelity);
        let mut ride = Self {
            drive,
            hold: Some(speed),
            pressed: 0.0,
            log: Vec::new(),
            ejected: Vec::new(),
        };
        let shifts_itself = ride_shifts_itself(&ride.drive);
        let faster = |least: &&f32| speed >= **least;
        let gear = 1 + [6.0, 12.0, 18.0, 24.0, 29.0].iter().filter(faster).count() as i32;
        for tick in 0..60 {
            ride.step(VehicleInput {
                gear_request: if tick == 1 && speed > 0.0 && !shifts_itself {
                    GearRequest::Set(gear)
                } else {
                    GearRequest::None
                },
                ..VehicleInput::default()
            });
        }
        ride.log.clear();
        ride
    }

    fn step(&mut self, mut input: VehicleInput) -> Now {
        if let Some(speed) = self.hold {
            let off = speed - now(&self.drive).speed;
            self.pressed = (self.pressed + 0.3 * off * DT).clamp(0.0, 1.0);
            input.throttle = (0.3 * off + self.pressed).clamp(0.0, 1.0);
        }
        self.drive.step(input);
        for event in self.drive.world.events::<VehicleEvent>() {
            if let VehicleEvent::RiderEjected { velocity, .. } = event {
                self.ejected.push(*velocity);
            }
        }
        let now = now(&self.drive);
        self.log.push(now);
        now
    }

    fn steer(&mut self, steer: f32, ticks: usize) -> &mut Self {
        self.go(input(steer, 0.0), ticks)
    }

    fn go(&mut self, input: VehicleInput, ticks: usize) -> &mut Self {
        for _ in 0..ticks {
            self.step(input);
        }
        self
    }

    fn has_fallen(&self) -> bool {
        self.drive.wheels().has_fallen()
    }

    fn told(&self) -> VehicleTelemetry {
        let world = &self.drive.world;
        *world.get::<VehicleTelemetry>(self.drive.vehicle).unwrap()
    }

    /// The longest time that a wheel carried nothing.
    fn unloaded_s(&self, wheel: usize) -> f32 {
        let (mut most, mut run) = (0, 0);
        for now in &self.log {
            run = if now.loads[wheel] <= 0.0 { run + 1 } else { 0 };
            most = most.max(run);
        }
        most as f32 * DT
    }
}

fn ride_shifts_itself(drive: &Drive) -> bool {
    let gearbox = drive.model.desc().gearbox.as_ref();
    gearbox.is_some_and(|gearbox| gearbox.automatic)
}

fn input(steer: f32, brake: f32) -> VehicleInput {
    VehicleInput {
        steer,
        brake,
        ..VehicleInput::default()
    }
}

fn most(log: &[Now], of: impl Fn(&Now) -> f32) -> f32 {
    log.iter().map(|now| of(now).abs()).fold(0.0, f32::max)
}

/// The lean, in degrees, that full steer asks for at a speed on dry road: the share of the
/// ground that a turn may use, or slowly what the lock turns.
fn aim(desc: &VehicleDesc, speed: f32) -> f32 {
    let lean = &desc.lean;
    let base = desc.axles[1].position[2] - desc.axles[0].position[2];
    let mu = desc.axles[0].wheel.tyre.peak_mu;
    let fast = ((speed - lean.slow_mps) / lean.slow_mps).clamp(0.0, 1.0);
    let lock = desc.axles[0].max_steer_rad * (1.0 - lean.spare_lock * fast);
    let most = (lean.turn_share * lean.grip_share * mu)
        .min(lean.most_rad.tan())
        .min(speed * speed * lock.tan() / base / G);
    most.atan().to_degrees()
}

/// Full steer to the right for two seconds, and then all the way over to the left.
fn turn_and_flip(
    desc: &VehicleDesc,
    tyres: TyreModelKind,
    ground: Ground,
    fidelity: Fidelity,
    speed: f32,
) -> Ride {
    // At 35 m/s it needs 175 of the 300 m.
    let mut drive = Drive::new(desc, ground, speed);
    drive.tyres(tyres);
    drive.start_back(100.0);
    let mut ride = Ride::from(drive, fidelity, speed);
    for (steer, name) in [(1.0, "turned"), (-1.0, "flipped")] {
        ride.log.clear();
        ride.steer(steer, 120);
        let settled = &ride.log[SETTLED..];
        let off = settled
            .iter()
            .map(|now| (now.lean - steer * aim(desc, now.speed)).abs())
            .fold(0.0, f32::max);
        let (slide, deepest) = (most(settled, |n| n.slide), most(&ride.log, |n| n.lean));
        println!(
            "{tyres:?} {ground:?} {fidelity:?} {speed} m/s {name}: {off:.1} off the aim, slides {slide:.1}, \
             at most {deepest:.1}"
        );
        assert!(!ride.has_fallen() && ride.ejected.is_empty());
        assert!(off < 3.0 && slide < 10.0, "{off} {slide}");
        let place = ride.drive.chassis().position.0;
        assert!(place.x.abs().max(place.z.abs()) < 149.0, "off its ground");
    }
    ride
}

const SPEEDS: [f32; 8] = [5.0, 7.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0];

fn turns_on(ground: Ground) {
    let desc = examples::motorbike().unwrap();
    for fidelity in [Fidelity::Full, Fidelity::Reduced] {
        for speed in SPEEDS {
            turn_and_flip(&desc, TyreModelKind::Brush, ground, fidelity, speed);
        }
    }
}

#[test]
fn it_turns_and_flips_on_slabs() {
    turns_on(Ground::Slabs);
}

#[test]
fn it_turns_and_flips_on_rolling_ground() {
    turns_on(Ground::Rolling);
}

#[test]
fn it_turns_and_flips_on_terrain() {
    turns_on(Ground::Terrain);
}

/// Without the rider's weight, the tyres alone lean it and flip it.
#[test]
fn it_is_steered_by_its_tyres() {
    let mut desc = examples::motorbike().unwrap();
    desc.lean.couple_share = 0.0;
    for speed in [10.0, 15.0] {
        let mut ride = Ride::on(&desc, Ground::Slabs, Fidelity::Full, speed);
        ride.steer(1.0, 120).steer(-1.0, 120).steer(1.0, 120);
        println!("{speed} m/s: {:?}", ride.log.last());
        assert!(!ride.has_fallen());
        assert!(ride.log[119].lean > 35.0 && ride.log[239].lean < -35.0);
        assert!(ride.log[359].lean > 35.0);
    }
}

/// Above twice `slow_mps`: slower, the lock says where it goes.
#[test]
fn it_countersteers() {
    for speed in &SPEEDS[1..] {
        let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, *speed);
        ride.steer(1.0, 8);
        let first = ride.log.iter().map(|n| n.steer).fold(0.0, f32::min);
        println!("{speed} m/s: {first:.2} degrees");
        assert!(first < -0.5 && ride.log[7].lean > 0.0);
    }
}

/// A minute on level ground and on a slope of 20 degrees that falls ahead and to the side.
#[test]
fn it_stands() {
    stands(&examples::motorbike().unwrap(), 20.0);
}

fn stands(desc: &VehicleDesc, slope: f32) {
    let parked = VehicleInput {
        brake: 1.0,
        handbrake: true,
        ..VehicleInput::default()
    };
    for (name, mut drive, held) in [
        (
            "level",
            Drive::new(desc, Ground::Slabs, 0.0),
            VehicleInput::default(),
        ),
        ("slope", Drive::on_slope(desc, slope), parked),
    ] {
        for _ in 0..120 {
            drive.step(held);
        }
        let from = drive.chassis().position;
        let mut lean = 0.0f32;
        for _ in 0..3600 {
            drive.step(held);
            lean = lean.max(now(&drive).lean.abs());
        }
        let crept = drive.chassis().position.relative_to(from).length();
        println!(
            "{name}: leans {lean:.3} degrees, crept {:.2} mm",
            1e3 * crept
        );
        assert!(lean < 1.0 && crept < 0.01, "{name}: {lean} {crept}");
    }
}

#[test]
fn it_reaches_the_recorded_targets() {
    // VEH-06's table: 0 to 100 km/h in 4.0 s and back in 45 m, without lifting a wheel for good.
    let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, 0.0);
    ride.hold = None;
    let shift = |gear_request| VehicleInput {
        throttle: 1.0,
        gear_request,
        ..VehicleInput::default()
    };
    ride.step(VehicleInput {
        throttle: 0.0,
        ..shift(GearRequest::Up)
    });
    ride.log.clear();
    let mut shifted = 0;
    while now(&ride.drive).speed * 3.6 < 100.0 {
        let tick = ride.log.len();
        assert!(tick < 600);
        let up = ride.drive.wheels().drivetrain().engine_rpm() > 10_300.0 && tick > shifted + 20;
        if up {
            shifted = tick;
        }
        ride.step(shift(if up {
            GearRequest::Up
        } else {
            GearRequest::None
        }));
    }
    let (took, lifted) = (ride.log.len() as f32 * DT, ride.unloaded_s(0));
    println!("0 to 100 km/h in {took:.2} s, the front wheel off for {lifted:.2} s");
    assert!((took / 4.0 - 1.0).abs() < 0.05 && lifted <= 0.3);

    let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, 29.0);
    ride.hold = None;
    while now(&ride.drive).speed * 3.6 > 100.0 {
        ride.step(VehicleInput::default());
    }
    let from = ride.drive.chassis().position;
    ride.log.clear();
    while ride.step(input(0.0, 1.0)).speed > 0.1 {
        assert!(ride.log.len() < 600);
    }
    let metres = ride.drive.chassis().position.relative_to(from).length();
    let lifted = ride.unloaded_s(1);
    println!("100 to 0 km/h in {metres:.1} m, the rear wheel off for {lifted:.2} s");
    assert!((metres / 45.0 - 1.0).abs() < 0.05 && lifted <= 0.3);

    // And 1.0 g at 45 degrees of lean.
    let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, 20.0);
    ride.steer(1.0, 240);
    let settled = &ride.log[120..];
    let share = 1.0 / settled.len() as f32;
    let lean = settled.iter().map(|n| n.lean).sum::<f32>() * share;
    let across = settled
        .iter()
        .map(|n| n.yaw_rad_s * n.speed / G)
        .sum::<f32>()
        * share;
    println!("{across:.3} g at {lean:.1} degrees");
    assert!((lean / 45.0 - 1.0).abs() < 0.05 && (across - 1.0).abs() < 0.05);
}

/// However the engine holds it back, more brake never slows it less.
#[test]
fn a_light_brake_slows_it_too() {
    for (speed, gear) in [(12.0, 1), (12.0, 3), (20.0, 2), (30.0, 5)] {
        let mut before = 0.0;
        for brake in [0.0, 0.01, 0.05, 0.1, 0.2, 0.5, 1.0] {
            let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, speed);
            ride.step(VehicleInput {
                gear_request: GearRequest::Set(gear),
                ..VehicleInput::default()
            });
            ride.steer(0.0, 60);
            ride.hold = None;
            let from = now(&ride.drive).speed;
            ride.go(input(0.0, brake), 60);
            let lost = from - now(&ride.drive).speed;
            println!("{speed} m/s, gear {gear}, brake {brake}: {lost:.2} m/s");
            assert!(lost > before - 0.02, "{lost} after {before}");
            before = lost;
        }
    }
}

const BRAKED_FROM: [f32; 4] = [10.0, 15.0, 20.0, 30.0];

fn braked_turns(
    desc: &VehicleDesc,
    tyres: TyreModelKind,
    speeds: &[f32],
    ground: Ground,
    mut check: impl FnMut(&Ride, &str),
) {
    for &speed in speeds {
        for steer in [0.3, 0.6, 1.0] {
            for brake in [0.2, 0.5, 1.0] {
                let mut ride = Ride::with(desc, tyres, ground, Fidelity::Full, speed);
                ride.steer(steer, 60);
                ride.hold = None;
                ride.log.clear();
                for _ in 0..240 {
                    if ride.step(input(steer, brake)).speed < 1.0 {
                        break;
                    }
                }
                check(&ride, &format!("{speed} m/s, steer {steer}, brake {brake}"));
            }
        }
    }
}

#[test]
fn it_brakes_in_a_turn() {
    let mut worst = 0.0f32;
    let desc = examples::motorbike().unwrap();
    braked_turns(
        &desc,
        TyreModelKind::Brush,
        &BRAKED_FROM,
        Ground::Slabs,
        |ride, what| {
            let slide = most(&ride.log, |n| n.slide);
            worst = worst.max(slide);
            assert!(!ride.has_fallen() && slide < 20.0, "{what}: {slide}");
        },
    );
    println!("on the road it slides {worst:.1} degrees at most");
}

/// Whether it goes on for over half a second past 45 degrees of lean or of slide.
fn is_held_up(ride: &Ride) -> bool {
    let past = |now: &Now| now.slide.abs() > 45.0 || now.lean.abs() > 45.0;
    ride.log.iter().position(past).is_some_and(|tick| {
        let by = (tick + 30).min(ride.log.len() - 1);
        !ride.log[by].fallen
    })
}

/// It may fall there, but it is not held up while it slides sideways.
#[test]
fn it_brakes_in_a_turn_on_ice() {
    let mut fell = 0;
    let desc = examples::motorbike().unwrap();
    braked_turns(
        &desc,
        TyreModelKind::Brush,
        &BRAKED_FROM,
        Ground::Ice,
        |ride, what| {
            fell += usize::from(ride.has_fallen());
            assert!(!is_held_up(ride), "{what}");
        },
    );
    println!("{fell} of 36 fell");
}

#[test]
fn it_takes_a_small_kick_and_falls_from_a_large_one() {
    for speed in [0.0, 15.0] {
        let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, speed);
        ride.drive.kick(200.0, 0.4);
        ride.steer(0.0, 120);
        let (after, deepest) = (&ride.log[SETTLED..], most(&ride.log, |n| n.lean));
        println!("200 N s at {speed} m/s: at most {deepest:.1} degrees");
        assert!(most(after, |n| n.lean) < 1.0 && deepest > 2.0);
        assert!(ride.ejected.is_empty());

        let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, speed);
        ride.drive.kick(800.0, 0.4);
        ride.steer(0.0, 300);
        assert_eq!(ride.ejected.len(), 1);
        assert!(ride.told().fallen && ride.told().lean_rad.abs() > 1.2);
        let went = -ride.ejected[0].z;
        assert!((went - speed).abs() < 2.0, "{:?}", ride.ejected);
    }
}

/// The rider goes on as fast as the vehicle went before the wall.
#[test]
fn a_wall_throws_the_rider_off() {
    for fidelity in [Fidelity::Full, Fidelity::Reduced] {
        let mut ride = Ride::new(Ground::Slabs, fidelity, 20.0);
        let ahead = ride.drive.chassis().position.0.z as f32 - 15.0;
        let half = Vec3::new(5.0, 2.0, 1.0);
        ride.drive.block(Vec3::new(0.0, 2.0, ahead), half);
        ride.steer(0.0, 300);
        println!("{fidelity:?}: {:?}", ride.ejected);
        assert_eq!(ride.ejected.len(), 1);
        assert!((ride.ejected[0].z + 20.0).abs() < 1.0);
    }
}

/// Where hits are not this world's to decide, as a client's, it does not fall of one by itself.
#[test]
fn a_client_does_not_decide_a_hit() {
    let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, 8.0);
    let world = &mut ride.drive.world;
    let settings = world.resource_mut::<euc_vehicles::VehicleSettings>();
    settings.unwrap().takes_damage = false;
    let ahead = ride.drive.chassis().position.0.z as f32 - 6.0;
    let half = Vec3::new(5.0, 2.0, 1.0);
    ride.drive.block(Vec3::new(0.0, 2.0, ahead), half);
    ride.steer(0.0, 60);
    let hit = ride.log.iter().any(|n| n.speed < 4.0);
    println!("{:?}", ride.log.last());
    assert!(hit && ride.ejected.is_empty());
}

/// Up a kerb, along a table and down its edge.
fn over_a_kerb(mut ride: Ride, height: f32, speed: f32, steer: f32) -> Ride {
    ride.steer(steer, 60);
    // Across its way, half a second on.
    let (at, goes) = (ride.drive.chassis().position.0, ride.drive.chassis().linear);
    let middle = Vec3::new(at.x as f32 + 0.5 * goes.x, 0.0, at.z as f32 + 0.5 * goes.z);
    let half = Vec3::new(3.0, height, 3.0);
    ride.drive.block(middle, half);
    ride.log.clear();
    ride.steer(steer, 180);
    let rose = most(&ride.log, |n| n.height_m) - ride.log[0].height_m;
    let end = &ride.log[150..];
    println!(
        "{height} m at {speed} m/s, steer {steer}: at most {:.1} degrees, slides {:.1}; then \
         {:.1}, {:.1}; rose {rose:.3} m, fell {}",
        most(&ride.log, |n| n.lean),
        most(&ride.log, |n| n.slide),
        most(end, |n| n.lean),
        most(end, |n| n.slide),
        ride.has_fallen()
    );
    assert!(rose > 0.02);
    ride
}

/// At half and at full steer.
#[test]
fn it_leans_over_kerbs_and_drops() {
    for (height, speed, steer) in [
        (0.05, 12.0, 0.5),
        (0.05, 20.0, 1.0),
        (0.1, 12.0, 0.5),
        (0.1, 20.0, 0.5),
    ] {
        let ride = Ride::new(Ground::Slabs, Fidelity::Full, speed);
        let ride = over_a_kerb(ride, height, speed, steer);
        assert!(!ride.has_fallen());
        assert!(most(&ride.log[150..], |n| n.slide) < 10.0);
    }
}

/// Off a table 1 m high, upright and leaning a little, and on.
#[test]
fn it_jumps() {
    for steer in [0.0, 0.1] {
        let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, 20.0);
        ride.steer(steer, 60);
        ride.drive.lift(1.0);
        ride.log.clear();
        ride.steer(steer, 180);
        let flew = ride.unloaded_s(0).min(ride.unloaded_s(1));
        println!(
            "steer {steer}: flew {flew:.2} s, at most {:.1} degrees",
            most(&ride.log, |n| n.lean)
        );
        assert!(flew > 0.3 && !ride.has_fallen());
        assert!(most(&ride.log[150..], |n| n.slide) < 5.0);
    }
}

/// With a burst tyre it is ridden more carefully, and it falls no sooner.
#[test]
fn it_goes_on_with_a_burst_tyre() {
    let desc = with_parts();
    for tyre in ["tyre_front", "tyre_rear"] {
        let mut ride = Ride::on(&desc, Ground::Slabs, Fidelity::Full, 15.0);
        ride.drive.hurt(tyre, 1.0);
        ride.steer(0.0, 60);
        ride.steer(0.5, 120);
        println!("{tyre}: {:?}", ride.log.last());
        assert!(!ride.has_fallen() && ride.log.last().unwrap().lean > 5.0);
        assert!(most(&ride.log, |n| n.slide) < 20.0);
    }
}

fn with_parts() -> VehicleDesc {
    use euc_vehicles::{DamageComponentDesc, DamagePart};
    let mut desc = examples::motorbike().unwrap();
    for (name, wheel) in [("tyre_front", 0), ("tyre_rear", 1)] {
        desc.damage.components.push(DamageComponentDesc {
            name: name.to_string(),
            max_health: 100.0,
            part: DamagePart::Tyre(wheel),
            function_at_zero: 0.5,
            ..DamageComponentDesc::default()
        });
    }
    desc
}

/// Nobody holds one that is left moving: it rolls on, falls over and throws nobody off.
#[test]
fn one_that_is_left_moving_falls_over() {
    falls_when_left(&examples::motorbike().unwrap(), 10.0);
}

fn falls_when_left(desc: &VehicleDesc, speed: f32) {
    let mut ride = Ride::on(desc, Ground::Slabs, Fidelity::Full, speed);
    ride.hold = None;
    let left = VehicleInput {
        assists_override: Some(AssistMask {
            balance: false,
            ..AssistMask::ALL
        }),
        ..VehicleInput::default()
    };
    // The least push, or it would stand on the spot like a coin.
    ride.drive.kick(5.0, 0.4);
    ride.go(left, 600);
    let last = ride.log.last().unwrap();
    println!("{last:?}");
    assert!(ride.has_fallen() && last.lean.abs() > 60.0);
    assert!(ride.ejected.is_empty());
    // With somebody at it again it still lies.
    ride.steer(0.0, 60);
    assert!(ride.has_fallen() && ride.ejected.is_empty());
}

/// Telemetry that is made anew finds it lying: that is no second fall.
#[test]
fn a_fall_is_told_once() {
    let mut ride = Ride::new(Ground::Slabs, Fidelity::Full, 10.0);
    ride.hold = None;
    ride.drive.kick(1000.0, 0.4);
    ride.steer(0.0, 120);
    assert!(ride.has_fallen() && ride.ejected.len() == 1);
    let vehicle = ride.drive.vehicle;
    let world = &mut ride.drive.world;
    world.remove::<VehicleTelemetry>(vehicle).unwrap();
    ride.steer(0.0, 60);
    assert!(ride.told().fallen);
    assert_eq!(ride.ejected.len(), 1);
}

/// Nothing pedals it, but it is ridden as a motorbike is.
#[test]
fn a_bicycle_rolls_leans_and_brakes() {
    let mut desc = examples::motorbike().unwrap();
    desc.class = VehicleClass::Bicycle;
    (desc.engine, desc.gearbox) = (None, None);
    desc.damage.components.clear();
    for axle in &mut desc.axles {
        axle.drive_share = 0.0;
        axle.wheel.inertia *= 0.2;
        axle.wheel.suspension.spring_n_per_m *= 0.5;
        axle.wheel.suspension.bump_damping *= 0.5;
        axle.wheel.suspension.rebound_damping *= 0.5;
        axle.wheel.tyre.nominal_load_n *= 0.5;
        axle.wheel.tyre.longitudinal_stiffness *= 0.5;
        axle.wheel.tyre.cornering_stiffness *= 0.5;
        axle.brake_torque_nm *= 0.5;
    }
    desc.chassis.mass_kg = 90.0;
    desc.chassis.inertia = desc.chassis.inertia.map(|about| 0.45 * about);
    let mut ride = Ride::on(&desc, Ground::Slabs, Fidelity::Full, 10.0);
    ride.hold = None;
    let turned = ride.steer(0.5, 90).log[89];
    ride.steer(0.0, 90).go(input(0.0, 1.0), 180);
    println!("{turned:?} {:?}", ride.log.last());
    assert!(turned.lean > 15.0 && turned.yaw_rad_s > 0.2);
    let last = ride.log.last().unwrap();
    assert!(!ride.has_fallen() && last.speed.abs() < 0.05 && last.lean.abs() < 1.0);
}

#[test]
fn it_is_stood_up_where_it_lies() {
    let mut ride = Ride::on(&with_parts(), Ground::Slabs, Fidelity::Full, 10.0);
    ride.hold = None;
    ride.drive.kick(1000.0, 0.4);
    ride.drive.hurt("tyre_rear", 1.0);
    ride.steer(0.0, 600);
    assert!(ride.has_fallen());
    let (lay, burst) = (ride.drive.chassis(), ride.drive.damage());
    let vehicle = ride.drive.vehicle;
    stand_up_vehicle(&mut ride.drive.world, vehicle).unwrap();
    ride.log.clear();
    ride.steer(0.0, 120);
    let stands = ride.drive.chassis();
    let nose = |c: &euc_vehicles::ChassisKinematics| c.rotation.rotate(-Vec3::Z);
    println!("{:?} {:?}", ride.log[0], ride.log[119]);
    assert!(!ride.has_fallen() && most(&ride.log, |n| n.lean) < 2.0);
    assert!(nose(&stands).dot(nose(&lay)) > 0.95);
    assert!(stands.position.relative_to(lay.position).length() < 1.0);
    // What is broken stays so.
    assert_eq!(ride.drive.damage(), burst);
    assert_eq!(ride.ejected.len(), 1);
    // And one that stands is left alone.
    let place = *ride.drive.world.get::<WorldTransform>(vehicle).unwrap();
    stand_up_vehicle(&mut ride.drive.world, vehicle).unwrap();
    assert_eq!(ride.drive.world.get(vehicle), Some(&place));
}

#[test]
fn a_repair_stands_it_up_or_changes_nothing() {
    let fallen = || {
        let mut ride = Ride::on(&with_parts(), Ground::Slabs, Fidelity::Full, 10.0);
        ride.hold = None;
        ride.drive.kick(1000.0, 0.4);
        ride.drive.hurt("tyre_rear", 1.0);
        ride.steer(0.0, 600);
        assert!(ride.has_fallen());
        ride
    };
    let mut ride = fallen();
    let vehicle = ride.drive.vehicle;
    repair_vehicle(&mut ride.drive.world, vehicle).unwrap();
    ride.log.clear();
    ride.steer(0.0, 120);
    assert!(!ride.has_fallen() && most(&ride.log, |n| n.lean) < 2.0);
    assert!(ride
        .drive
        .damage()
        .shares()
        .iter()
        .all(|share| *share == 1.0));

    // Under a low roof there is no room.
    let mut ride = fallen();
    let at = ride.drive.chassis().position.0;
    let roof = Vec3::new(at.x as f32, 1.6, at.z as f32);
    ride.drive.block(roof, Vec3::new(4.0, 0.9, 4.0));
    ride.steer(0.0, 2);
    let (place, damage) = (ride.drive.chassis(), ride.drive.damage());
    let vehicle = ride.drive.vehicle;
    for refused in [
        repair_vehicle(&mut ride.drive.world, vehicle),
        stand_up_vehicle(&mut ride.drive.world, vehicle),
    ] {
        assert!(
            matches!(refused, Err(VehicleError::CannotRepair(_))),
            "{refused:?} {place:?}"
        );
    }
    assert_eq!(ride.drive.chassis(), place);
    assert_eq!(ride.drive.damage(), damage);
    assert!(ride.has_fallen());
}

#[test]
fn only_two_wheelers_are_stood_up() {
    let mut drive = Drive::new(&examples::car().unwrap(), Ground::Slabs, 0.0);
    drive.step(VehicleInput::default());
    let vehicle = drive.vehicle;
    let refused = stand_up_vehicle(&mut drive.world, vehicle);
    assert!(matches!(refused, Err(VehicleError::CannotRepair(_))));
}

// VEH-27: the example bicycle, whose rider's legs are an electric engine. Its targets and bounds were
// written before it was tuned, and it is ridden on both tyre models.

fn bicycle() -> VehicleDesc {
    examples::bicycle().unwrap()
}

const BICYCLE_SPEEDS: [f32; 4] = [4.0, 6.0, 8.0, 11.0];

#[test]
fn a_bicycle_meets_its_targets() {
    for tyres in TyreModelKind::ALL {
        // Half a minute takes it 300 m.
        let mut drive = Drive::new(&bicycle(), Ground::Slabs, 0.0);
        drive.tyres(tyres);
        drive.start_back(140.0);
        let mut ride = Ride::from(drive, Fidelity::Full, 0.0);
        ride.hold = None;
        let pedal = VehicleInput {
            throttle: 1.0,
            ..VehicleInput::default()
        };
        let mut took = f32::INFINITY;
        for tick in 0..1800 {
            let speed = ride.step(pedal).speed;
            if speed >= 30.0 / 3.6 && took.is_infinite() {
                took = tick as f32 * DT;
            }
        }
        let (top, lifted) = (now(&ride.drive).speed * 3.6, ride.unloaded_s(0));
        println!("{tyres:?}: 0 to 30 km/h in {took:.2} s, top {top:.1} km/h, front wheel off for {lifted:.2} s");
        let mut ride = Ride::with(&bicycle(), tyres, Ground::Slabs, Fidelity::Full, 8.6);
        ride.hold = None;
        while now(&ride.drive).speed * 3.6 > 30.0 {
            ride.step(VehicleInput::default());
        }
        let from = ride.drive.chassis().position;
        ride.log.clear();
        while ride.step(input(0.0, 1.0)).speed > 0.1 {
            assert!(ride.log.len() < 600);
        }
        let metres = ride.drive.chassis().position.relative_to(from).length();
        let off = ride.unloaded_s(0).max(ride.unloaded_s(1));
        println!("{tyres:?}: 30 to 0 km/h in {metres:.2} m, a wheel off for {off:.2} s");
        assert!((took / 8.0 - 1.0).abs() < 0.05);
        assert!((top / 42.0 - 1.0).abs() < 0.05 && lifted <= 0.3);
        assert!((metres / 7.5 - 1.0).abs() < 0.05 && off <= 0.3);
    }
}

#[test]
fn a_bicycle_turns_and_flips() {
    for tyres in TyreModelKind::ALL {
        for fidelity in [Fidelity::Full, Fidelity::Reduced] {
            for speed in BICYCLE_SPEEDS {
                let ride = turn_and_flip(&bicycle(), tyres, Ground::Slabs, fidelity, speed);
                if speed >= 8.0 {
                    let settled = &ride.log[SETTLED..];
                    let across = settled.iter().map(|n| n.yaw_rad_s.abs() * n.speed / G);
                    let least = across.fold(f32::INFINITY, f32::min);
                    println!("{tyres:?}: {fidelity:?} {speed} m/s: at least {least:.3} g");
                    assert!(least >= 0.45);
                }
            }
        }
    }
}

/// The circle that the middle of it goes round, a little faster than it stands.
#[test]
fn a_bicycle_turns_tightly_at_a_crawl() {
    for tyres in TyreModelKind::ALL {
        for side in [-1.0, 1.0] {
            let mut ride = Ride::with(&bicycle(), tyres, Ground::Slabs, Fidelity::Full, 1.5);
            ride.steer(side, 240);
            let last = ride.log.last().unwrap();
            let radius = last.speed / last.yaw_rad_s.abs();
            println!(
                "{tyres:?}: steer {side}: {radius:.2} m at {:.2} m/s",
                last.speed
            );
            assert!(radius <= 3.0 && !ride.has_fallen());
        }
    }
}

#[test]
fn a_bicycle_stands() {
    stands(&bicycle(), 10.0);
}

/// VEH-28's bound: a braked two-wheeler stays where it stands, whichever way it faces.
#[test]
#[ignore = "an open miss, VEH-28: it shuffles, and rolls back down a steep slope"]
fn two_wheelers_stand_braked_on_any_slope() {
    let parked = VehicleInput {
        brake: 1.0,
        handbrake: true,
        ..VehicleInput::default()
    };
    let mut missed = Vec::new();
    for desc in [examples::motorbike().unwrap(), bicycle()] {
        for (tyres, fidelity) in TyreModelKind::ALL
            .into_iter()
            .flat_map(|t| [Fidelity::Full, Fidelity::Reduced].map(|f| (t, f)))
        {
            for slope in [5.0, 10.0, 16.0, 20.0] {
                for eighth in 0..8 {
                    let heading = 45.0 * eighth as f32;
                    let mut drive = Drive::on_slope_heading(&desc, slope, heading);
                    drive.tyres(tyres);
                    drive.fidelity(fidelity);
                    for _ in 0..120 {
                        drive.step(parked);
                    }
                    let from = drive.chassis().position;
                    let mut lean = 0.0f32;
                    for _ in 0..3600 {
                        drive.step(parked);
                        lean = lean.max(now(&drive).lean.abs());
                    }
                    let crept = drive.chassis().position.relative_to(from).length();
                    if lean >= 1.0 || crept >= 0.01 {
                        println!(
                            "{} {tyres:?} {fidelity:?}, {slope} degrees, heading {heading}: leans \
                             {lean:.1} degrees, moves {:.0} mm",
                            desc.name,
                            1e3 * crept
                        );
                        missed.push((slope, heading));
                    }
                }
            }
        }
    }
    assert!(missed.is_empty(), "{} of 256", missed.len());
}

#[test]
fn a_bicycle_brakes_in_a_turn() {
    for tyres in TyreModelKind::ALL {
        let mut worst = 0.0f32;
        braked_turns(
            &bicycle(),
            tyres,
            &BICYCLE_SPEEDS,
            Ground::Slabs,
            |ride, what| {
                let slide = most(&ride.log, |n| n.slide);
                worst = worst.max(slide);
                assert!(!ride.has_fallen() && slide < 20.0, "{what}: {slide}");
            },
        );
        println!("{tyres:?}: it slides {worst:.1} degrees at most");
    }
}

#[test]
fn a_bicycle_takes_a_kick() {
    for tyres in TyreModelKind::ALL {
        for speed in [0.0, 4.0, 8.0] {
            let mut ride = Ride::with(&bicycle(), tyres, Ground::Slabs, Fidelity::Full, speed);
            ride.drive.kick(90.0, 0.4);
            ride.steer(0.0, 180);
            let (after, deepest) = (&ride.log[SETTLED..], most(&ride.log, |n| n.lean));
            println!("{tyres:?}: 90 N s at {speed} m/s: at most {deepest:.1} degrees");
            assert!(!ride.has_fallen() && ride.ejected.is_empty());
            assert!(most(after, |n| n.lean) < 1.0);
        }
    }
}

/// Down a hill it goes faster than the legs take it, and full brakes over bumps leave little on the
/// rear wheel. It must not fall; the lean's bound was set after it was measured, as a guard.
#[test]
fn a_bicycle_brakes_from_a_descent() {
    for tyres in TyreModelKind::ALL {
        for fidelity in [Fidelity::Full, Fidelity::Reduced] {
            for speed in [13.0, 15.0, 17.0, 20.0] {
                for back in [0.0, 1.5, 3.0, 5.0] {
                    let mut drive = Drive::new(&bicycle(), Ground::Rolling, speed);
                    drive.tyres(tyres);
                    drive.start_back(back);
                    let mut ride = Ride::from(drive, fidelity, speed);
                    ride.hold = None;
                    ride.go(input(0.0, 1.0), 240);
                    let deepest = most(&ride.log, |n| n.lean);
                    println!(
                        "{tyres:?} {fidelity:?}: braked from {speed} m/s, {back} m back: leans \
                         {deepest:.1} degrees at most"
                    );
                    assert!(!ride.has_fallen() && deepest < 10.0);
                }
            }
        }
    }
}

/// At every speed, not only where it was tuned: the handlebars do not jump, and it holds its turn.
#[test]
fn a_bicycle_is_steady_at_every_speed() {
    let (mut hardest, mut least) = (0.0f32, f32::INFINITY);
    for tyres in TyreModelKind::ALL {
        for fidelity in [Fidelity::Full, Fidelity::Reduced] {
            for quarter in 16..=44 {
                let speed = quarter as f32 * 0.25;
                let mut drive = Drive::new(&bicycle(), Ground::Slabs, speed);
                drive.tyres(tyres);
                drive.start_back(100.0);
                let mut ride = Ride::from(drive, fidelity, speed);
                for steer in [1.0, -1.0] {
                    ride.log.clear();
                    ride.steer(steer, 120);
                    let settled = &ride.log[SETTLED..];
                    let jumps = settled.windows(2).map(|w| (w[1].steer - w[0].steer).abs());
                    let jump = jumps.fold(0.0, f32::max);
                    let across = settled.iter().map(|n| n.yaw_rad_s.abs() * n.speed / G);
                    let across = across.fold(f32::INFINITY, f32::min);
                    let what = format!("{tyres:?} {fidelity:?} {speed} m/s, steer {steer}");
                    let off = |n: &Now| (n.lean - steer * aim(&bicycle(), n.speed)).abs();
                    let off = settled.iter().map(off).fold(0.0, f32::max);
                    assert!(!ride.has_fallen() && off < 3.0, "{what}: {off}");
                    assert!(jump < 2.0, "{what}: the handlebars jump {jump} degrees");
                    hardest = hardest.max(jump);
                    if speed >= 8.0 {
                        assert!(across >= 0.45, "{what}: {across} g");
                        least = least.min(across);
                    }
                }
            }
        }
    }
    println!("the handlebars move {hardest:.2} degrees a tick at most; {least:.3} g at least");
}

// VEH-10's other rows.

#[test]
fn a_bicycle_turns_and_flips_off_the_road() {
    for tyres in TyreModelKind::ALL {
        for ground in [Ground::Rolling, Ground::Terrain] {
            for fidelity in [Fidelity::Full, Fidelity::Reduced] {
                for speed in BICYCLE_SPEEDS {
                    turn_and_flip(&bicycle(), tyres, ground, fidelity, speed);
                }
            }
        }
    }
}

#[test]
fn a_bicycle_brakes_in_a_turn_on_ice() {
    for tyres in TyreModelKind::ALL {
        let (mut fell, mut held) = (0, 0);
        braked_turns(
            &bicycle(),
            tyres,
            &BICYCLE_SPEEDS,
            Ground::Ice,
            |ride, what| {
                fell += usize::from(ride.has_fallen());
                if is_held_up(ride) {
                    println!("{tyres:?}: held up at {what}");
                    held += 1;
                }
            },
        );
        println!("{tyres:?}: {fell} of 36 fell, {held} held up");
        assert_eq!(held, 0);
    }
}

#[test]
fn a_bicycle_leans_over_kerbs_and_drops() {
    let mut fell = Vec::new();
    for tyres in TyreModelKind::ALL {
        for (height, speed, steer) in [
            (0.05, 6.0, 0.5),
            (0.05, 11.0, 1.0),
            (0.1, 6.0, 0.5),
            (0.1, 11.0, 0.5),
        ] {
            let ride = Ride::with(&bicycle(), tyres, Ground::Slabs, Fidelity::Full, speed);
            let ride = over_a_kerb(ride, height, speed, steer);
            if ride.has_fallen() || most(&ride.log[150..], |n| n.slide) >= 10.0 {
                fell.push((tyres, height, speed, steer));
            }
        }
    }
    assert!(fell.is_empty(), "{fell:?}");
}

#[test]
fn a_bicycle_jumps() {
    for tyres in TyreModelKind::ALL {
        for steer in [0.0, 0.1] {
            let mut ride = Ride::with(&bicycle(), tyres, Ground::Slabs, Fidelity::Full, 11.0);
            ride.steer(steer, 60);
            ride.drive.lift(1.0);
            ride.log.clear();
            ride.steer(steer, 180);
            let flew = ride.unloaded_s(0).min(ride.unloaded_s(1));
            let deepest = most(&ride.log, |n| n.lean);
            println!("{tyres:?}, steer {steer}: flew {flew:.2} s, at most {deepest:.1} degrees");
            assert!(flew > 0.3 && !ride.has_fallen());
            assert!(most(&ride.log[150..], |n| n.slide) < 5.0);
        }
    }
}

#[test]
fn a_wall_throws_a_cyclist_off() {
    for fidelity in [Fidelity::Full, Fidelity::Reduced] {
        let mut ride = Ride::on(&bicycle(), Ground::Slabs, fidelity, 11.0);
        let ahead = ride.drive.chassis().position.0.z as f32 - 10.0;
        let half = Vec3::new(5.0, 2.0, 1.0);
        ride.drive.block(Vec3::new(0.0, 2.0, ahead), half);
        ride.steer(0.0, 300);
        println!("{fidelity:?}: {:?}", ride.ejected);
        assert_eq!(ride.ejected.len(), 1);
        assert!((ride.ejected[0].z + 11.0).abs() < 1.0);
    }
}

#[test]
fn a_bicycle_left_moving_falls_over() {
    falls_when_left(&bicycle(), 8.0);
}
