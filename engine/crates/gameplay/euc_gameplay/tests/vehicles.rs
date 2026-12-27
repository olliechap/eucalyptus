//! How a player's frame drives a vehicle, and a brake that backs (INPUT-10).
#![cfg(feature = "vehicles")]

#[path = "../../../simulation/euc_vehicles/tests/support/mod.rs"]
mod support;

use euc_gameplay::VehicleIntent;
use euc_input::*;
use euc_math::Vec3;
use euc_platform::{DeviceId, KeyCode, PadAxis, RawInputEvent, RawInputKind};
use euc_vehicles::{examples, GearRequest, VehicleDesc, VehicleInput};
use support::{Drive, Ground};

const P0: PlayerSlot = PlayerSlot(0);
const TICK: u64 = 1_000_000_000 / 60;

/// A player's hands on the default controls, and the frames they make.
struct Player {
    map: ActionMap,
    frames: InputFrameAssembler,
    intent: VehicleIntent,
    held: Vec<KeyCode>,
    tick: u64,
}

impl Player {
    fn new() -> Self {
        let mut map = ActionMap::new(&driving_actions());
        ControlModes::default().set(&mut map, P0, ControlMode::Driving);
        let frames = InputFrameAssembler::from_map(&map, 8).unwrap();
        Self {
            map,
            intent: VehicleIntent::new(frames.clone()),
            frames,
            held: Vec::new(),
            tick: 0,
        }
    }

    fn events(&mut self, kinds: impl IntoIterator<Item = (DeviceId, RawInputKind)>) -> InputFrame {
        let (from, to) = (self.tick * TICK, (self.tick + 1) * TICK);
        let events: Vec<_> = kinds
            .into_iter()
            .map(|(device, kind)| RawInputEvent {
                device,
                t_ns: from + 1000,
                kind,
            })
            .collect();
        self.map.process(P0, &events, to);
        self.frames.observe(&self.map, P0, to);
        self.tick += 1;
        self.frames.assemble(P0, self.tick - 1, from, TICK)
    }

    /// One tick with these keys down.
    fn keys(&mut self, keys: &[KeyCode]) -> InputFrame {
        let had = std::mem::replace(&mut self.held, keys.to_vec());
        let up = had.iter().filter(|key| !keys.contains(key));
        let down = keys.iter().filter(|key| !had.contains(key));
        let changed: Vec<_> = up
            .map(|k| (*k, false))
            .chain(down.map(|k| (*k, true)))
            .collect();
        self.events(changed.into_iter().map(|(key, pressed)| {
            let repeat = false;
            (
                DeviceId::KEYBOARD,
                RawInputKind::Key {
                    key,
                    pressed,
                    repeat,
                },
            )
        }))
    }

    /// Drives a tick with these keys down, and gives what the vehicle was asked.
    fn drive(&mut self, car: &mut Drive, keys: &[KeyCode]) -> VehicleInput {
        let frame = self.keys(keys);
        let input = self.intent.read_for(&car.world, car.vehicle, Some(&frame));
        car.step(input);
        input
    }
}

fn gear(car: &Drive) -> i8 {
    car.wheels().drivetrain().gear
}

/// Forwards is -Z.
fn forwards(car: &Drive) -> f32 {
    let chassis = car.chassis();
    -chassis.linear.dot(chassis.rotation.rotate(Vec3::Z))
}

/// The gears it was in, each once for each time.
fn note(gears: &mut Vec<i8>, car: &Drive) {
    if gears.last() != Some(&gear(car)) {
        gears.push(gear(car));
    }
}

#[test]
fn the_default_controls_drive_it() {
    use KeyCode as K;
    let mut player = Player::new();
    let mut read = |keys: &[K]| {
        let frame = player.keys(keys);
        player.intent.read(Some(&frame))
    };
    let nothing = VehicleInput::default();
    assert_eq!(read(&[]), nothing);
    let left = VehicleInput {
        throttle: 1.0,
        steer: -1.0,
        ..nothing
    };
    assert_eq!(read(&[K::W, K::A]), left);
    let right = VehicleInput {
        brake: 1.0,
        steer: 1.0,
        handbrake: true,
        clutch: 1.0,
        ..nothing
    };
    assert_eq!(read(&[K::S, K::D, K::Space, K::C]), right);
    assert_eq!(read(&[K::A, K::D]), nothing);
    // A gear is asked for once for each press.
    for (key, asked) in [
        (K::ShiftLeft, GearRequest::Up),
        (K::ControlLeft, GearRequest::Down),
    ] {
        assert_eq!(read(&[key]).gear_request, asked);
        assert_eq!(read(&[key]).gear_request, GearRequest::None);
    }

    let pad = [
        (PadAxis::RightTrigger, 1.0),
        (PadAxis::LeftTrigger, 0.525),
        (PadAxis::LeftX, -1.0),
    ];
    let pad = pad.map(|(axis, value)| (DeviceId::FIRST_PAD, RawInputKind::PadAxis { axis, value }));
    player.keys(&[]);
    let frame = player.events(pad);
    let input = player.intent.read(Some(&frame));
    assert_eq!((input.throttle, input.steer), (1.0, -1.0));
    // As near as a frame's axis of 8 bits holds it.
    assert!((input.brake - 0.5).abs() < 0.01, "{input:?}");
}

/// Shift ran and Ctrl crouched as the player got in.
#[test]
fn a_gear_key_held_while_getting_in_shifts_nothing() {
    for (key, asked) in [
        (KeyCode::ShiftLeft, GearRequest::Up),
        (KeyCode::ControlLeft, GearRequest::Down),
    ] {
        let mut player = Player::new();
        let mut modes = ControlModes::default();
        player.map.remove_player_context(P0, DRIVING_CONTEXT);
        player.keys(&[key]);
        modes.set(&mut player.map, P0, ControlMode::Driving);
        let mut read = |keys: &[KeyCode]| {
            let frame = player.keys(keys);
            player.intent.read(Some(&frame)).gear_request
        };
        for _ in 0..10 {
            assert_eq!(read(&[key]), GearRequest::None);
        }
        assert_eq!(read(&[]), GearRequest::None);
        assert_eq!(read(&[key]), asked);
        assert_eq!(read(&[key]), GearRequest::None);
    }
}

/// From 8 m/s: it brakes to a stand, backs, brakes again by the throttle, and drives off.
#[test]
fn a_brake_backs_and_the_throttle_drives_off() {
    for (name, desc) in automatics() {
        let mut car = Drive::new(&desc, Ground::Slabs, 0.0);
        let mut player = Player::new();
        let mut gears = Vec::new();
        for tick in 0..1200 {
            player.drive(&mut car, &[KeyCode::W]);
            if forwards(&car) > 8.0 {
                break;
            }
            assert!(tick < 1199, "{name} does not pull away");
        }
        let (mut stood, mut reversed) = (None, None);
        for tick in 0..600 {
            player.drive(&mut car, &[KeyCode::S]);
            note(&mut gears, &car);
            if forwards(&car) < 0.5 && stood.is_none() {
                stood = Some(tick);
            }
            if gear(&car) == -1 && reversed.is_none() {
                reversed = Some(tick);
            }
        }
        let (stood, reversed) = (stood.unwrap(), reversed.unwrap());
        println!(
            "{name}: stood at {stood}, in reverse at {reversed}, {} m/s",
            forwards(&car)
        );
        assert!(
            (stood..=stood + 30).contains(&reversed),
            "{name}: {stood}, {reversed}"
        );
        assert_eq!(
            gears.iter().filter(|g| **g == -1).count(),
            1,
            "{name}: {gears:?}"
        );
        assert!(forwards(&car) < -2.0, "{name}: {}", forwards(&car));

        gears.clear();
        let mut backed = 0;
        for _ in 0..600 {
            let was = gear(&car);
            let input = player.drive(&mut car, &[KeyCode::W]);
            note(&mut gears, &car);
            if was == -1 {
                backed += 1;
                assert!(
                    input.throttle == 0.0 && input.brake == 1.0,
                    "{name}: {input:?}"
                );
            }
        }
        assert!(backed > 0);
        assert_eq!(gears[0], -1, "{name}: {gears:?}");
        assert!(gears[1..].iter().all(|gear| *gear > 0), "{name}: {gears:?}");
        assert!(forwards(&car) > 3.0, "{name}: {}", forwards(&car));
    }
}

fn automatics() -> Vec<(&'static str, VehicleDesc)> {
    let all = [
        ("car", examples::car()),
        ("hatchback", examples::hatchback()),
        ("sports car", examples::sports_car()),
        ("suv", examples::suv()),
        ("truck", examples::truck()),
    ];
    let all = all.map(|(name, desc)| (name, desc.unwrap()));
    all.into_iter()
        .filter(|(_, desc)| desc.gearbox.as_ref().is_some_and(|g| g.automatic))
        .collect()
}

/// On a hill, nose up and nose down: a tap on the brake, shorter than it takes to shift.
#[test]
fn a_tap_on_a_hill_backs_nowhere() {
    let desc = examples::car().unwrap();
    let ticks = desc.gearbox.as_ref().unwrap().shift_time_s * 60.0;
    for heading in [0.0, 180.0] {
        for tap in [1, (ticks * 0.5) as u32, ticks as u32 - 1] {
            let went = [true, false].map(|backs| {
                let mut car = Drive::on_slope_heading(&desc, 6.0, heading);
                let mut player = Player::new();
                player.intent.backs = backs;
                // In first and held by the handbrake.
                for _ in 0..90 {
                    let input = VehicleInput {
                        handbrake: true,
                        gear_request: GearRequest::Set(1),
                        ..VehicleInput::default()
                    };
                    car.step(input);
                }
                assert_eq!(gear(&car), 1);
                let from = car.chassis().position;
                for _ in 0..tap {
                    player.drive(&mut car, &[KeyCode::S]);
                }
                let mut first = None;
                for tick in 0..60 {
                    let input = player.drive(&mut car, &[]);
                    assert_eq!((input.throttle, input.brake), (0.0, 0.0));
                    let wheels = car.wheels();
                    let settled = wheels.drivetrain().shift_left_s <= 0.0;
                    if first.is_none() && settled && gear(&car) == 1 {
                        first = Some(tick);
                    }
                }
                assert_eq!(gear(&car), 1);
                let first = first.unwrap();
                assert!(first <= 30, "in first {first} ticks after the tap");
                car.chassis().position.distance(from)
            });
            println!("{heading} degrees, {tap} ticks: {went:?} m");
            assert!(went[0] <= went[1] + 0.01, "{heading}, {tap}: {went:?}");
        }
    }
}

#[test]
fn both_pedals_at_a_stand_do_not_hunt() {
    let desc = examples::car().unwrap();
    for first in [KeyCode::S, KeyCode::W] {
        let mut car = Drive::new(&desc, Ground::Slabs, 0.0);
        let mut player = Player::new();
        for _ in 0..90 {
            player.drive(&mut car, &[first]);
        }
        let mut gears = Vec::new();
        for _ in 0..600 {
            player.drive(&mut car, &[KeyCode::W, KeyCode::S]);
            note(&mut gears, &car);
        }
        println!("{first:?} first: {gears:?}");
        assert!(gears.len() <= 3, "{gears:?}");
    }
}

/// The player's own gear comes first in its tick.
#[test]
fn a_gear_that_is_asked_for_comes_first() {
    let mut car = Drive::new(&examples::car().unwrap(), Ground::Slabs, 0.0);
    let mut player = Player::new();
    for _ in 0..30 {
        player.drive(&mut car, &[]);
    }
    let input = player.drive(&mut car, &[KeyCode::S, KeyCode::ShiftLeft]);
    assert_eq!(input.gear_request, GearRequest::Up);
    let input = player.drive(&mut car, &[KeyCode::S, KeyCode::ShiftLeft]);
    assert_ne!(input.gear_request, GearRequest::Up);
}

/// What cannot back, or is told not to, is asked just what the frame says.
#[test]
fn others_read_as_before() {
    let car = examples::car().unwrap();
    let with = |change: fn(&mut euc_vehicles::GearboxDesc)| {
        let mut desc = car.clone();
        change(desc.gearbox.as_mut().unwrap());
        desc
    };
    let cases = [
        ("manual", with(|g| g.automatic = false), true),
        ("no reverse", with(|g| g.reverse_ratio = 0.0), true),
        ("told not to", car.clone(), false),
    ];
    for (name, desc, backs) in cases {
        let mut vehicle = Drive::new(&desc, Ground::Slabs, 0.0);
        let mut player = Player::new();
        player.intent.backs = backs;
        let script = [KeyCode::S, KeyCode::W, KeyCode::S];
        for tick in 0..360 {
            let frame = player.keys(&[script[tick / 120]]);
            let intent = &player.intent;
            let input = intent.read_for(&vehicle.world, vehicle.vehicle, Some(&frame));
            assert_eq!(input, intent.read(Some(&frame)), "{name} at {tick}");
            vehicle.step(input);
        }
    }
}

/// Without a frame nobody is at the wheel, and it stays in the gear it is in.
#[test]
fn nobody_at_the_wheel_asks_nothing() {
    let mut car = Drive::new(&examples::car().unwrap(), Ground::Slabs, 0.0);
    let mut player = Player::new();
    for _ in 0..120 {
        player.drive(&mut car, &[KeyCode::S]);
    }
    assert_eq!(gear(&car), -1);
    let input = player.intent.read_for(&car.world, car.vehicle, None);
    assert_eq!(input, VehicleInput::default());
}
