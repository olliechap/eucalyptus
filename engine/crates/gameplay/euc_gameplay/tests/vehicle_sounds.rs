//! What vehicles sound like (AUD-07), into a sink that writes down what it is told, and once
//! through the mixer.
#![cfg(feature = "vehicles")]

#[path = "../../../simulation/euc_vehicles/tests/support/mod.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_audio_types::{AudioEmitter, EventInstance, ParamId, SoundEventId, SoundSink, SwitchId};
use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::{VehicleSoundSet, VehicleSoundSets, VehicleSoundState, VehicleSounds};
use euc_math::{DVec3, WorldPos};
use euc_physics::{SurfaceType, Velocity, WorldTransform};
use euc_vehicles::{
    examples, show_vehicle, Fidelity, Vehicle, VehicleInput, VehicleShown, VehicleTelemetry,
};
use support::{Drive, Ground, DT};

const MODEL: AssetId = AssetId(1);

/// A mixer that plays nothing: what is on, and all that was asked.
#[derive(Default)]
struct Written {
    next: u64,
    on: BTreeMap<u64, (SoundEventId, Entity)>,
    params: BTreeMap<(u64, ParamId), f32>,
    posts: Vec<(SoundEventId, Entity)>,
    switches: BTreeMap<(u64, SwitchId), SwitchId>,
    refuse: bool,
    calls: usize,
}

impl Written {
    fn playing(&self, event: &str) -> usize {
        let id = SoundEventId::from_name(event);
        self.on.values().filter(|(e, _)| *e == id).count()
    }

    fn posted(&self, event: &str) -> usize {
        let id = SoundEventId::from_name(event);
        self.posts.iter().filter(|(e, _)| *e == id).count()
    }

    fn param(&self, event: &str, param: &str) -> f32 {
        let id = SoundEventId::from_name(event);
        let on = self.on.iter().find(|(_, (e, _))| *e == id).unwrap().0;
        self.params[&(*on, ParamId::from_name(param))]
    }
}

impl SoundSink for Written {
    fn post(
        &mut self,
        event: SoundEventId,
        on: Entity,
        params: &[(ParamId, f32)],
    ) -> EventInstance {
        self.calls += 1;
        self.posts.push((event, on));
        if self.refuse {
            return EventInstance::NONE;
        }
        self.next += 1;
        self.on.insert(self.next, (event, on));
        for (param, value) in params {
            self.params.insert((self.next, *param), *value);
        }
        EventInstance(self.next)
    }

    fn post_faded(
        &mut self,
        event: SoundEventId,
        on: Entity,
        params: &[(ParamId, f32)],
        _: u16,
    ) -> EventInstance {
        self.post(event, on, params)
    }

    fn set_param(&mut self, on: EventInstance, param: ParamId, value: f32, _: u16) {
        self.calls += 1;
        self.params.insert((on.0, param), value);
    }

    fn set_switch(&mut self, emitter: Entity, group: SwitchId, value: SwitchId) {
        self.switches.insert((emitter.to_bits(), group), value);
    }

    fn stop(&mut self, instance: EventInstance, _: u16) {
        self.on.remove(&instance.0);
    }

    fn is_playing(&self, instance: EventInstance) -> bool {
        self.on.contains_key(&instance.0)
    }
}

fn set() -> VehicleSoundSet {
    VehicleSoundSet::from_ron(
        r#"(version: 1, engine: Some("engine"), roll: Some("roll"), skid: Some("skid"),
            horn: Some("horn"), gear: Some("gear"), audible_m: 100.0)"#,
    )
    .unwrap()
}

fn sets() -> VehicleSoundSets {
    let mut sets = VehicleSoundSets::default();
    sets.insert(MODEL, &set()).unwrap();
    sets
}

/// The example car, heard from where it began.
struct Ride {
    car: Drive,
    sounds: VehicleSounds,
    sink: Written,
}

impl Ride {
    fn new() -> Self {
        let desc = examples::car().unwrap();
        let mut car = Drive::new(&desc, Ground::Slabs, 0.0);
        car.world.insert_resource(sets());
        Self {
            car,
            sounds: VehicleSounds::default(),
            sink: Written::default(),
        }
    }

    fn telemetry(&self) -> VehicleTelemetry {
        *self.car.world.get(self.car.vehicle).unwrap()
    }

    fn hear(&mut self) {
        let from = self.car.chassis().position;
        let world = &mut self.car.world;
        self.sounds.update(world, Some(from), DT, &mut self.sink);
    }

    fn step(&mut self, input: VehicleInput) {
        self.car.step(input);
        self.hear();
    }
}

#[test]
fn a_drive_through_the_gears() {
    let mut ride = Ride::new();
    let go = VehicleInput {
        throttle: 1.0,
        ..VehicleInput::default()
    };
    let mut gears = Vec::new();
    for _ in 0..360 {
        ride.step(go);
        let is = ride.telemetry();
        if is.gear != 0 && gears.last() != Some(&is.gear) {
            gears.push(is.gear);
        }
        assert_eq!(ride.sink.playing("engine"), 1);
        assert_eq!(ride.sink.param("engine", "vehicle.rpm"), is.engine_rpm);
        let load = if is.shifting {
            0.0
        } else {
            is.engine_load.clamp(0.0, 1.0)
        };
        assert_eq!(ride.sink.param("engine", "vehicle.load"), load);
    }
    assert!(gears.len() > 1, "{gears:?}");
    assert!(!ride.telemetry().airborne);
    // The gear it pulls away in is no change.
    assert_eq!(ride.sink.posted("gear"), gears.len() - 1, "{gears:?}");
    assert_eq!(
        (ride.sink.posted("engine"), ride.sink.posted("roll")),
        (1, 1)
    );

    // It skids while a wheel slides, and no longer.
    let stop = VehicleInput {
        handbrake: true,
        steer: 1.0,
        ..VehicleInput::default()
    };
    let (mut with, mut without) = (0, 0);
    for _ in 0..600 {
        ride.step(stop);
        let is = ride.telemetry();
        let slide = is.wheels().iter().map(|w| w.slide_mps).fold(0.0, f32::max);
        if slide > 0.5 {
            with += 1;
            assert_eq!(ride.sink.playing("skid"), 1, "slides at {slide}");
            assert_eq!(ride.sink.param("skid", "vehicle.skid"), slide);
        } else if slide <= 0.25 {
            without += 1;
            assert_eq!(ride.sink.playing("skid"), 0, "slides at {slide}");
        }
    }
    assert!(with > 30 && without > 30, "{with}, {without}");
    // It stands, and idles.
    assert_eq!(
        (ride.sink.playing("roll"), ride.sink.playing("engine")),
        (0, 1)
    );
}

/// Another player's car, as `show_vehicle` works it out: no shifts, and the throttle for the load.
#[test]
fn another_players_car_sounds_from_what_is_shown() {
    let mut ride = Ride::new();
    let go = VehicleInput {
        throttle: 1.0,
        ..VehicleInput::default()
    };
    let mut last = 0;
    let mut changes = 0;
    for _ in 0..360 {
        ride.car.step(go);
        let look = VehicleShown::of(&ride.car.model, &ride.car.wheels(), 1.0, 0.0);
        let world = &mut ride.car.world;
        let e = ride.car.vehicle;
        let at = *world.get::<WorldTransform>(e).unwrap();
        let velocity = *world.get::<Velocity>(e).unwrap();
        let seen = show_vehicle(world, e, &at, &velocity, &look, false).unwrap();
        // The simulation's own telemetry is put back by its next step.
        world.insert(e, seen).unwrap();
        ride.hear();
        assert_eq!(ride.sink.param("engine", "vehicle.rpm"), seen.engine_rpm);
        assert_eq!(ride.sink.param("engine", "vehicle.load"), 1.0);
        if seen.gear != 0 {
            changes += usize::from(last != 0 && last != seen.gear);
            last = seen.gear;
        }
    }
    assert!(changes > 0);
    assert_eq!(ride.sink.posted("gear"), changes);
    assert_eq!(
        (ride.sink.posted("engine"), ride.sink.playing("roll")),
        (1, 1)
    );
}

#[test]
fn the_game_turns_the_key_and_blows_the_horn() {
    let mut ride = Ride::new();
    let idle = VehicleInput::default();
    for _ in 0..30 {
        ride.step(idle);
    }
    assert_eq!(
        (ride.sink.playing("engine"), ride.sink.playing("horn")),
        (1, 0)
    );
    for (engine_on, horn) in [(false, true), (true, false)] {
        let state = VehicleSoundState { engine_on, horn };
        ride.car.world.insert(ride.car.vehicle, state).unwrap();
        for _ in 0..3 {
            ride.step(idle);
        }
        let on = (ride.sink.playing("engine"), ride.sink.playing("horn"));
        assert_eq!(on, (usize::from(engine_on), usize::from(horn)));
    }
}

/// Another surface under the wheels: the tyres' loops are posted again, once, with its switch.
#[test]
fn the_ground_chooses_the_sound_of_the_tyres() {
    let mut world = World::new(WorldDesc::default());
    let mut sets = sets();
    sets.name_surface(SurfaceType(3), "gravel");
    world.insert_resource(sets);
    // A real car's telemetry, with the ground changed under it.
    let mut ride = Ride::new();
    let go = VehicleInput {
        throttle: 1.0,
        ..VehicleInput::default()
    };
    for _ in 0..120 {
        ride.step(go);
    }
    let is = serde_json::to_value(ride.telemetry()).unwrap();
    let on = |surface: u16| -> VehicleTelemetry {
        let mut is = is.clone();
        for wheel in is["wheels"].as_array_mut().unwrap() {
            wheel["surface"] = surface.into();
        }
        serde_json::from_value(is).unwrap()
    };
    let car = spawn(&mut world, 0.0, on(0));
    let (mut sounds, mut sink) = (VehicleSounds::default(), Written::default());
    let mut hear = |world: &mut World, sink: &mut Written, ticks| {
        for _ in 0..ticks {
            sounds.update(world, Some(at(0.0)), DT, sink);
        }
    };
    hear(&mut world, &mut sink, 60);
    let switch = |sink: &Written| sink.switches[&(car.to_bits(), SwitchId::from_name("surface"))];
    assert_eq!(switch(&sink), SwitchId::from_name(""));
    // A strip of gravel, crossed in a moment, changes nothing.
    world.insert(car, on(3)).unwrap();
    hear(&mut world, &mut sink, 6);
    world.insert(car, on(0)).unwrap();
    hear(&mut world, &mut sink, 60);
    assert_eq!(sink.posted("roll"), 1);
    world.insert(car, on(3)).unwrap();
    hear(&mut world, &mut sink, 60);
    assert_eq!(switch(&sink), SwitchId::from_name("gravel"));
    assert_eq!((sink.posted("roll"), sink.playing("roll")), (2, 1));
    assert_eq!(sink.posted("engine"), 1);
}

fn at(x: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, 0.0))
}

fn spawn(world: &mut World, x: f64, is: VehicleTelemetry) -> Entity {
    let e = world.spawn();
    let vehicle = Vehicle {
        model: MODEL,
        fidelity: Fidelity::Full,
    };
    world.insert(e, vehicle).unwrap();
    world.insert(e, is).unwrap();
    let place = WorldTransform {
        position: at(x),
        ..WorldTransform::default()
    };
    world.insert(e, place).unwrap();
    e
}

fn telemetry(engine_rpm: f32, speed_mps: f32, gear: i8) -> VehicleTelemetry {
    let mut is = VehicleTelemetry::default();
    (is.engine_rpm, is.speed_mps, is.gear) = (engine_rpm, speed_mps, gear);
    is
}

fn running() -> VehicleTelemetry {
    telemetry(2000.0, 10.0, 1)
}

#[test]
fn the_nearest_are_heard() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(sets());
    let cars: Vec<_> = (0..100)
        .map(|i| spawn(&mut world, 0.9 * f64::from(i), running()))
        .collect();
    let (mut sounds, mut sink) = (VehicleSounds::default(), Written::default());
    let on = |sink: &Written| {
        sink.on
            .values()
            .map(|(_, e)| e.to_bits())
            .collect::<BTreeSet<_>>()
    };
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    assert_eq!(on(&sink), cars[..24].iter().map(|e| e.to_bits()).collect());
    assert!(
        cars.iter()
            .filter(|e| world.get::<AudioEmitter>(**e).is_some())
            .count()
            == 24
    );
    // The 24th and the 25th change places by a metre each frame: the one that is heard stays so.
    let posts = sink.posts.len();
    for frame in 0..120 {
        let x = 20.7 + f64::from(frame % 2) * 1.8;
        world.get_mut::<WorldTransform>(cars[23]).unwrap().position = at(x);
        sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    }
    assert_eq!(sink.posts.len(), posts);
    // One goes, and the next is heard. Out of reach, and without a listener, nobody is.
    world.despawn(cars[5]).unwrap();
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    assert!(!on(&sink).contains(&cars[5].to_bits()) && on(&sink).contains(&cars[24].to_bits()));
    sounds.update(&mut world, Some(at(-500.0)), DT, &mut sink);
    assert!(sink.on.is_empty() && sounds.heard() == 0);
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    assert_eq!(sounds.heard(), 24);
    sounds.update(&mut world, None, DT, &mut sink);
    assert!(sink.on.is_empty() && sounds.heard() == 0);
}

/// Only the last change of gear plays past its vehicle, and that not when the vehicle is gone.
#[test]
fn a_vehicle_that_goes_takes_its_sounds_along() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(sets());
    let car = spawn(&mut world, 0.0, running());
    let horn = VehicleSoundState {
        horn: true,
        ..VehicleSoundState::default()
    };
    world.insert(car, horn).unwrap();
    let (mut sounds, mut sink) = (VehicleSounds::default(), Written::default());
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    world.get_mut::<VehicleTelemetry>(car).unwrap().gear = 2;
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    assert_eq!((sink.playing("horn"), sink.playing("gear")), (1, 1));
    world.despawn(car).unwrap();
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    assert!(sink.on.is_empty());
}

/// A gear that sounds as its vehicle falls out of reach, and one that the next gear overtakes, are
/// not left to play without it.
#[test]
fn no_gear_outlives_its_vehicle() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(sets());
    let car = spawn(&mut world, 0.0, running());
    let (mut sounds, mut sink) = (VehicleSounds::default(), Written::default());
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    for gear in [2, 3] {
        world.get_mut::<VehicleTelemetry>(car).unwrap().gear = gear;
        sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
        assert_eq!(sink.playing("gear"), 1);
    }
    assert_eq!(sink.posted("gear"), 2);
    sounds.update(&mut world, Some(at(900.0)), DT, &mut sink);
    assert!(sink.on.is_empty());
}

/// Another player's vehicle can become one of another model.
#[test]
fn another_model_sounds_as_its_own() {
    let mut world = World::new(WorldDesc::default());
    let mut sets = sets();
    let truck = VehicleSoundSet {
        engine: Some("truck".into()),
        size_m: 6.0,
        ..set()
    };
    sets.insert(AssetId(2), &truck).unwrap();
    world.insert_resource(sets);
    let car = spawn(&mut world, 0.0, running());
    let (mut sounds, mut sink) = (VehicleSounds::default(), Written::default());
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    world.get_mut::<Vehicle>(car).unwrap().model = AssetId(2);
    world.get_mut::<VehicleTelemetry>(car).unwrap().gear = 4;
    sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    assert_eq!((sink.playing("engine"), sink.playing("truck")), (0, 1));
    assert_eq!((sink.playing("roll"), sink.posted("gear")), (1, 0));
    assert_eq!(world.get::<AudioEmitter>(car).unwrap().size_m, 6.0);
}

/// On a path it has a speed and no more; back from it, the gear it is in is no change.
#[test]
fn on_a_path_only_its_tyres_are_heard() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(sets());
    let car = spawn(&mut world, 0.0, running());
    let (mut sounds, mut sink) = (VehicleSounds::default(), Written::default());
    let mut hear = |world: &mut World, sink: &mut Written| {
        for _ in 0..60 {
            sounds.update(world, Some(at(0.0)), DT, sink);
        }
    };
    hear(&mut world, &mut sink);
    let path = telemetry(0.0, 10.0, 0);
    world.insert(car, path).unwrap();
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Kinematic;
    hear(&mut world, &mut sink);
    assert_eq!((sink.playing("engine"), sink.playing("roll")), (0, 1));
    let back = telemetry(2000.0, 10.0, 3);
    world.insert(car, back).unwrap();
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Full;
    hear(&mut world, &mut sink);
    assert_eq!((sink.playing("engine"), sink.posted("gear")), (1, 0));
    // An electric motor in reverse.
    let reverse = telemetry(-900.0, -5.0, -1);
    world.insert(car, reverse).unwrap();
    hear(&mut world, &mut sink);
    assert_eq!(sink.param("engine", "vehicle.rpm"), 900.0);
    assert_eq!(sink.param("engine", "vehicle.speed"), 5.0);
    assert_eq!(sink.posted("gear"), 1);
}

#[test]
fn what_is_refused_is_tried_once_a_second() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(sets());
    spawn(&mut world, 0.0, running());
    let (mut sounds, mut sink) = (VehicleSounds::default(), Written::default());
    sink.refuse = true;
    for _ in 0..300 {
        sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    }
    assert!(
        (5..=6).contains(&sink.posted("engine")),
        "{}",
        sink.posted("engine")
    );
    sink.refuse = false;
    for _ in 0..61 {
        sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    }
    assert_eq!(sink.playing("engine"), 1);
    // Stolen by louder ones.
    sink.on.clear();
    for _ in 0..61 {
        sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
    }
    assert_eq!(sink.playing("engine"), 1);
}

#[test]
fn sets_are_checked() {
    for bad in ["(version: 2)", "(version: 1, engin: Some(\"a\"))", "()"] {
        assert!(VehicleSoundSet::from_ron(bad).is_err(), "{bad}");
    }
    for audible_m in [-1.0, f32::NAN, f32::INFINITY] {
        let set = VehicleSoundSet { audible_m, ..set() };
        assert!(VehicleSoundSets::default().insert(MODEL, &set).is_err());
    }
}

#[test]
fn the_setting_says_how_many() {
    use euc_reflect::settings::SettingValue;
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(sets());
    for _ in 0..100 {
        spawn(&mut world, 1.0, running());
    }
    let (mut sounds, mut sink) = (VehicleSounds::default(), Written::default());
    for (max, heard) in [(3, 3), (0, 0), (64, 64), (900, 64)] {
        sounds.apply_setting(Some(SettingValue::Int(max)));
        sounds.apply_setting(None);
        sounds.update(&mut world, Some(at(0.0)), DT, &mut sink);
        assert_eq!(sounds.heard(), heard);
    }
}

/// The guide's set and bank, through the mixer: a car is heard, quieter far off, silent while its
/// bus is stopped, and leaves nothing behind.
#[test]
fn the_guides_car_is_heard_through_the_mixer() {
    use euc_audio::{AudioConfig, AudioEngine, SoundBank};
    use euc_audio_world::{AudioListener, AudioWorld};

    let guide = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/guide/driving.md"
    );
    let guide = std::fs::read_to_string(guide).unwrap();
    let mut blocks = guide
        .split("```ron\n")
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap());
    let set = VehicleSoundSet::from_ron(blocks.next().unwrap()).unwrap();
    let bank = SoundBank::from_ron(blocks.next().unwrap()).unwrap();

    let mut audio = AudioEngine::new(AudioConfig::default()).unwrap();
    for name in bank.media() {
        let tone: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * std::f32::consts::TAU * 100.0 / 48_000.0).sin() * 0.3)
            .collect();
        audio.load_media(&name, &tone, 1, 48_000).unwrap();
    }
    let named: std::collections::BTreeSet<_> = bank.events.iter().map(|e| &e.name).collect();
    for event in [&set.engine, &set.roll, &set.skid, &set.horn, &set.gear] {
        assert!(named.contains(event.as_ref().unwrap()), "{event:?}");
    }
    audio.load_bank(&bank).unwrap();
    let vehicles = audio.bus_named("sfx").unwrap();

    let mut ride = Ride::new();
    let sets = ride.car.world.resource_mut::<VehicleSoundSets>().unwrap();
    sets.insert(MODEL, &set).unwrap();
    let start = ride.car.chassis().position;
    let ear = ride.car.world.spawn();
    let place = WorldTransform::at(start.offset(euc_math::Vec3::new(3.0, 0.0, 0.0)));
    ride.car.world.insert(ear, place).unwrap();
    let listener = AudioListener::default();
    ride.car.world.insert(ear, listener).unwrap();
    let mut placed = AudioWorld::default();
    // The level of half a second.
    let mut hear = |ride: &mut Ride, audio: &mut AudioEngine, throttle: f32| {
        let mut power = 0.0;
        for _ in 0..30 {
            ride.car.step(VehicleInput {
                throttle,
                ..VehicleInput::default()
            });
            let world = &mut ride.car.world;
            ride.sounds.update(world, Some(place.position), DT, audio);
            placed.update(world, audio, DT);
            audio.update();
            power += audio.mix(800).iter().map(|s| s * s).sum::<f32>();
        }
        (power / (30.0 * 1600.0)).sqrt()
    };
    hear(&mut ride, &mut audio, 0.0);
    let idle = hear(&mut ride, &mut audio, 0.0);
    assert!(idle > 0.01, "{idle}");
    for speed in [0.5, 0.0] {
        audio.set_bus_speed(vehicles, speed).unwrap();
        hear(&mut ride, &mut audio, 0.0);
        let level = hear(&mut ride, &mut audio, 0.0);
        let fits = if speed == 0.0 {
            level < 1e-4
        } else {
            level > idle * 0.7
        };
        assert!(fits, "{level} at {speed}, {idle} at 1");
    }
    audio.set_bus_speed(vehicles, 1.0).unwrap();
    for _ in 0..9 {
        hear(&mut ride, &mut audio, 1.0);
    }
    let far = hear(&mut ride, &mut audio, 1.0);
    assert!(far < idle * 0.5, "{far} far off, {idle} near");
    // Four of the engine, one that rolls and one that skids.
    assert!(audio.stats().real_voices <= 6);
    ride.car.world.despawn(ride.car.vehicle).unwrap();
    let world = &mut ride.car.world;
    let at = Some(place.position);
    ride.sounds.update(world, at, DT, &mut audio);
    for _ in 0..20 {
        audio.update();
        audio.mix(800);
    }
    assert_eq!(audio.stats().instances, 0);
}
