//! VEH-07: what a vehicle tells audio, effects and the HUD, and the events its collisions make.

use euc_asset_db::AssetId;
use euc_ecs::{Entity, Resource, ScheduleLabel, SystemDesc, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, MaterialTable, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin, PhysicsWorld,
    PhysicsWorldDesc, ShapeRef, SurfaceType, Velocity, WorldTransform, SYNC_OUT,
};
use euc_vehicles::{
    examples, spawn_vehicle, AssistMask, Fidelity, GearRequest, SurfaceGripTable, Vehicle,
    VehicleEvent, VehicleInput, VehicleModel, VehicleModels, VehicleSpawn, VehicleTelemetry,
    VehiclesPlugin, Wheels, TELEMETRY,
};

const CAR: AssetId = AssetId(1);
const ICE: SurfaceType = SurfaceType(3);
const STEEL: SurfaceType = SurfaceType(7);

/// A world with the example car, a street, and the materials ice (1) and steel (2).
fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    let mut materials = MaterialTable::new();
    for (name, surface) in [("ice", ICE), ("steel", STEEL)] {
        materials
            .add(PhysicsMaterial {
                name: name.to_string(),
                surface,
                ..PhysicsMaterial::default()
            })
            .unwrap();
    }
    PhysicsPlugin::new(PhysicsWorldDesc {
        materials,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    world.insert_resource(
        SurfaceGripTable::from_ron("(surfaces: [(surface: 3, grip: 0.1)])").unwrap(),
    );
    world
        .resource_mut::<VehicleModels>()
        .unwrap()
        .insert(CAR, VehicleModel::new(examples::car().unwrap()).unwrap());
    for z in -4..=1 {
        solid(
            &mut world,
            Vec3::new(0.0, -1.0, z as f32 * 100.0),
            Vec3::new(50.0, 1.0, 50.0),
            PhysicsMaterialId::DEFAULT,
        );
    }
    world
}

fn at(p: Vec3) -> WorldPos {
    WorldPos(DVec3::new(f64::from(p.x), f64::from(p.y), f64::from(p.z)))
}

fn solid(world: &mut World, p: Vec3, half_extents: Vec3, material: PhysicsMaterialId) -> Entity {
    let entity = world.spawn();
    world.insert(entity, WorldTransform::at(at(p))).unwrap();
    let mut collider = Collider::new(ShapeRef::Box { half_extents });
    collider.material = material;
    world.insert(entity, collider).unwrap();
    entity
}

/// The example car at rest height at `x`, `z`, turned by `heading` and rolling ahead at `speed`.
fn car(world: &mut World, x: f32, z: f32, heading: f32, speed: f32) -> Entity {
    let rotation = Quat::from_axis_angle(Vec3::Y, heading);
    spawn_vehicle(
        world,
        &VehicleSpawn {
            rotation,
            velocity: Velocity {
                linear: rotation.rotate(Vec3::new(0.0, 0.0, -speed)),
                angular: Vec3::ZERO,
            },
            ..VehicleSpawn::at(CAR, at(Vec3::new(x, 0.84, z)))
        },
    )
    .unwrap()
}

fn input(world: &mut World, car: Entity, set: impl FnOnce(&mut VehicleInput)) {
    set(world.get_mut::<VehicleInput>(car).unwrap());
}

fn told(world: &World, car: Entity) -> VehicleTelemetry {
    *world.get::<VehicleTelemetry>(car).unwrap()
}

/// Runs the ticks and collects the impacts each sent.
fn run(world: &mut World, ticks: usize) -> Vec<VehicleEvent> {
    let mut events = Vec::new();
    for _ in 0..ticks {
        world.run_schedule();
        let impacts = |event: &&VehicleEvent| matches!(event, VehicleEvent::Impact { .. });
        events.extend(world.events::<VehicleEvent>().filter(impacts).copied());
    }
    events
}

#[test]
fn telemetry_follows_a_drive() {
    let mut world = world();
    let car = car(&mut world, 0.0, 0.0, 0.0, 0.0);
    assert!(run(&mut world, 60).is_empty(), "standing is no event");
    let parked = told(&world, car);
    assert!(!parked.airborne && parked.gear == 0 && parked.speed_mps.abs() < 0.01);
    assert!((parked.engine_rpm - 850.0).abs() < 1.0);
    assert_eq!(parked.wheels().len(), 4);

    input(&mut world, car, |input| input.throttle = 0.7);
    let (mut shifted, mut pulled) = (0, 0);
    for _ in 0..600 {
        run(&mut world, 1);
        let now = told(&world, car);
        let wheels = world.get::<Wheels>(car).unwrap();
        let v = world.get::<Velocity>(car).unwrap().linear;
        assert!((now.speed_mps + v.z).abs() < 0.05, "ahead is −Z: {now:?}");
        assert_eq!(now.engine_rpm, wheels.drivetrain().engine_rpm());
        assert_eq!(now.gear, wheels.drivetrain().gear);
        assert_eq!(now.throttle, 0.7);
        if now.shifting {
            shifted += 1;
            assert_eq!(now.engine_load, 0.0);
        } else if now.gear > 1 {
            pulled += 1;
            assert!((now.engine_load - 0.7).abs() < 0.01, "{now:?}");
        }
        for (told, state) in now.wheels().iter().zip(wheels.states()) {
            assert_eq!(
                (told.load_n, told.slip_ratio),
                (state.load_n, state.slip[0])
            );
            assert!((told.slip_angle.tan() - state.slip[1]).abs() < 1e-5);
            assert!((0.0..=1.0).contains(&told.skid) && told.slide_mps >= 0.0);
        }
    }
    assert!(shifted > 10 && pulled > 100, "{shifted} {pulled}");

    // Backwards is negative.
    let mut world = self::world();
    let car = self::car(&mut world, 0.0, 0.0, 1.0, 0.0);
    run(&mut world, 10);
    input(&mut world, car, |input| {
        input.gear_request = GearRequest::Set(-1);
        input.throttle = 0.6;
    });
    run(&mut world, 120);
    let now = told(&world, car);
    assert!(now.speed_mps < -2.0 && now.gear == -1, "{now:?}");
}

#[test]
fn a_skid_is_told_by_how_much_and_how_fast_it_slides() {
    let mut world = world();
    let car = car(&mut world, 0.0, 0.0, 0.0, 25.0);
    run(&mut world, 60);
    let most = |t: &VehicleTelemetry| {
        t.wheels().iter().fold((0.0f32, 0.0f32), |m, w| {
            (m.0.max(w.skid), m.1.max(w.slide_mps))
        })
    };
    let rolling = most(&told(&world, car));
    // ABS off, so that they lock.
    input(&mut world, car, |input| {
        input.brake = 1.0;
        input.assists_override = Some(AssistMask::NONE);
    });
    // These brakes only just lock the loaded front wheels.
    run(&mut world, 45);
    let locked = told(&world, car);
    println!(
        "rolling {rolling:?}; locked {:?} at {} m/s",
        most(&locked),
        locked.speed_mps
    );
    assert!(rolling.0 < 0.05 && rolling.1 < 0.05);
    for wheel in locked.wheels() {
        assert!(
            (wheel.slip_ratio + 1.0).abs() < 1e-3 && wheel.skid == 1.0,
            "{wheel:?}"
        );
        assert!((wheel.slide_mps / locked.speed_mps - 1.0).abs() < 0.05);
    }
    // Stopped with the brakes on, nothing slides.
    run(&mut world, 300);
    let stopped = most(&told(&world, car));
    assert!(stopped.1 < 0.01, "{stopped:?}");

    // On ice the driven wheels spin on the spot; the others stand.
    let mut world = self::world();
    solid(
        &mut world,
        Vec3::new(0.0, -0.95, 0.0),
        Vec3::new(20.0, 1.0, 20.0),
        PhysicsMaterialId(1),
    );
    let car = self::car(&mut world, 0.0, 0.0, 0.0, 0.0);
    run(&mut world, 60);
    input(&mut world, car, |input| {
        input.throttle = 1.0;
        input.assists_override = Some(AssistMask::NONE);
    });
    run(&mut world, 60);
    let now = told(&world, car);
    println!("on ice {:?}", now.wheels());
    for wheel in &now.wheels()[2..] {
        assert!(wheel.surface == ICE && wheel.skid == 1.0 && wheel.slide_mps > 5.0);
    }
    assert!(now.wheels()[0].skid < 0.3 && now.wheels()[0].slide_mps < 0.2);
}

#[test]
fn a_car_in_the_air_says_so() {
    let mut world = world();
    let car = car(&mut world, 0.0, 0.0, 0.0, 0.0);
    world.get_mut::<WorldTransform>(car).unwrap().position = at(Vec3::new(0.0, 1.6, 0.0));
    run(&mut world, 5);
    assert!(told(&world, car).airborne);
    let events = run(&mut world, 120);
    let landed = told(&world, car);
    assert!(!landed.airborne && landed.wheels().iter().all(|w| w.grounded));
    assert!(events.is_empty(), "it landed on its wheels: {events:?}");
}

#[test]
fn a_kinematic_vehicle_tells_its_speed_only() {
    let mut world = world();
    let car = car(&mut world, 0.0, 0.0, 0.0, 12.0);
    run(&mut world, 5);
    world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Kinematic;
    run(&mut world, 2);
    let now = told(&world, car);
    assert!(now.speed_mps > 11.0);
    let mut expected = VehicleTelemetry::default();
    expected.speed_mps = now.speed_mps;
    assert_eq!(now, expected);
}

/// Both orders of a pair, so that neither side's normal nor surface is taken for the other's.
#[test]
fn a_crash_into_a_wall_is_one_impact() {
    for wall_first in [true, false] {
        let mut world = world();
        let build = |world: &mut World| {
            solid(
                world,
                Vec3::new(0.0, 2.0, -12.0),
                Vec3::new(10.0, 2.0, 1.0),
                PhysicsMaterialId(2),
            )
        };
        let (wall, car) = if wall_first {
            let wall = build(&mut world);
            (wall, car(&mut world, 0.0, 0.0, 0.0, 10.0))
        } else {
            let car = car(&mut world, 0.0, 0.0, 0.0, 10.0);
            (build(&mut world), car)
        };
        let mut hits = Vec::new();
        for tick in 0..90 {
            let sent = run(&mut world, 1);
            hits.extend(sent.into_iter().map(|event| (tick, event)));
        }
        println!("{hits:?}");
        let VehicleEvent::Impact {
            vehicle,
            other,
            point,
            normal,
            impulse,
            surface,
        } = hits[0].1
        else {
            unreachable!("the only kind there is");
        };
        assert_eq!((vehicle, other, surface), (car, wall, STEEL));
        assert!(normal.z > 0.95, "out of the wall, at the car: {normal:?}");
        assert!((point.0.z + 11.0).abs() < 0.2, "{point:?}");
        // 1,350 kg at 10 m/s; the crash takes more than one tick.
        assert!((2_000.0..20_000.0).contains(&impulse), "{impulse}");
        // At 10 m/s the nose is 8.85 m from the wall.
        assert!((50..=56).contains(&hits[0].0), "tick {}", hits[0].0);
        assert!(hits.len() <= 4, "a crash is not a stream of impacts");
    }
}

#[test]
fn two_cars_that_collide_tell_one_impact_each() {
    let mut world = world();
    let left = car(&mut world, 0.0, 0.0, 0.0, 8.0);
    let right = car(&mut world, 0.0, -14.0, std::f32::consts::PI, 8.0);
    let mut first = Vec::new();
    for _ in 0..90 {
        first = run(&mut world, 1);
        if !first.is_empty() {
            break;
        }
    }
    println!("{first:?}");
    let [VehicleEvent::Impact {
        vehicle: a,
        other: b,
        normal: n,
        impulse: i,
        ..
    }, VehicleEvent::Impact {
        vehicle: c,
        other: d,
        normal: m,
        impulse: j,
        ..
    }] = first[..]
    else {
        panic!("{first:?}");
    };
    assert_eq!((a, b), (d, c));
    assert!([a, b].contains(&left) && [a, b].contains(&right));
    assert_eq!((n, i), (-m, j));
    // Each is pushed back the way it came: the left one, which drives to −Z, towards +Z.
    assert!((if a == left { n.z } else { m.z }) > 0.9);
}

#[test]
fn telemetry_is_told_after_the_step_and_is_not_state() {
    let mut world = world();
    let order = world.planned_order(ScheduleLabel::Tick);
    let place = |name: &str| order.iter().position(|n| *n == name).unwrap();
    assert!(place(SYNC_OUT) < place(TELEMETRY));
    assert_eq!(
        world.schedule_report(ScheduleLabel::Tick).ambiguities.len(),
        0
    );
    let car = car(&mut world, 0.0, 0.0, 0.0, 5.0);
    run(&mut world, 30);
    let hash = world.state_hash().unwrap();
    // A snapshot carries it, for tools and hot reload; a state's hash does not.
    assert!(world.snapshot_ron().unwrap().contains("VehicleTelemetry"));
    world.get_mut::<VehicleTelemetry>(car).unwrap().speed_mps = 99.0;
    assert_eq!(world.state_hash().unwrap(), hash);
}

/// What a game's bridge makes of a frame's telemetry: the cues audio and effects would play.
#[derive(Clone, Debug, PartialEq)]
enum Cue {
    /// The engine's loop: pitch by its speed, loudness by its load.
    Engine {
        pitch: f32,
        gain: f32,
    },
    Gear(i8),
    SkidStart {
        wheel: usize,
        surface: u16,
    },
    SkidStop {
        wheel: usize,
    },
    Smoke {
        wheel: usize,
        at: WorldPos,
    },
    Crash {
        gain: f32,
        surface: u16,
    },
}

#[derive(Default)]
struct Cues(Vec<Cue>);
impl Resource for Cues {}

/// A bridge as a game would write one: an `Extract` system that reads telemetry and events and
/// owns every threshold.
fn install_bridge(world: &mut World) {
    world.insert_resource(Cues::default());
    let mut skidding = [false; 16];
    let mut gear = 0;
    world.add_scheduled_system(
        ScheduleLabel::Extract,
        SystemDesc {
            name: "game.vehicle_bridge",
            reads: &[],
            writes: &[],
        },
        move |world| {
            let mut cues = Vec::new();
            let mut vehicles = world.query::<(Entity, &'static VehicleTelemetry)>();
            for (entity, now) in vehicles.iter(world) {
                cues.push(Cue::Engine {
                    pitch: now.engine_rpm / 7_000.0,
                    gain: 0.3 + 0.7 * now.engine_load,
                });
                if now.gear != gear {
                    gear = now.gear;
                    cues.push(Cue::Gear(gear));
                }
                let origin = world.get::<WorldTransform>(entity).unwrap().position;
                for (wheel, w) in now.wheels().iter().enumerate() {
                    let slides = w.grounded && w.skid > 0.9 && w.slide_mps > 2.0;
                    if slides != skidding[wheel] {
                        skidding[wheel] = slides;
                        cues.push(if slides {
                            Cue::SkidStart {
                                wheel,
                                surface: w.surface.0,
                            }
                        } else {
                            Cue::SkidStop { wheel }
                        });
                    }
                    if slides && w.slide_mps > 8.0 {
                        let [x, y, z] = w.point;
                        cues.push(Cue::Smoke {
                            wheel,
                            at: origin.offset(Vec3::new(x, y, z)),
                        });
                    }
                }
            }
            for event in world.events::<VehicleEvent>() {
                if let VehicleEvent::Impact {
                    impulse, surface, ..
                } = event
                {
                    cues.push(Cue::Crash {
                        gain: (impulse / 10_000.0).min(1.0),
                        surface: surface.0,
                    });
                }
            }
            world.resource_mut::<Cues>().unwrap().0.extend(cues);
        },
    );
}

/// The gate: a sample scene (pull away, brake hard, hit a steel wall) through a stand-in for a
/// game's audio and effects, which must hear all of it and change none of it.
#[test]
fn a_consumer_hears_a_drive_and_changes_nothing() {
    let scene = |bridge: bool| {
        let mut world = world();
        if bridge {
            install_bridge(&mut world);
        }
        solid(
            &mut world,
            Vec3::new(0.0, 2.0, -150.0),
            Vec3::new(20.0, 2.0, 1.0),
            PhysicsMaterialId(2),
        );
        let car = car(&mut world, 0.0, 0.0, 0.0, 0.0);
        for tick in 0..900 {
            input(&mut world, car, |input| {
                let braking = (360..400).contains(&tick);
                input.throttle = if tick < 30 || braking { 0.0 } else { 1.0 };
                input.brake = if braking { 1.0 } else { 0.0 };
                // Without assists it spins its wheels and locks them.
                input.assists_override = Some(AssistMask::NONE);
            });
            world.run_schedule();
            world.run_label(ScheduleLabel::Extract);
        }
        let physics = world.resource::<PhysicsWorld>().unwrap().state_hash();
        let cues = world.remove_resource::<Cues>().map(|cues| cues.0);
        (physics ^ world.state_hash().unwrap(), cues)
    };
    let (alone, none) = scene(false);
    let (heard, cues) = scene(true);
    assert!(none.is_none());
    assert_eq!(alone, heard, "listening changes nothing");
    let cues = cues.unwrap();

    let engine: Vec<(f32, f32)> = cues
        .iter()
        .filter_map(|cue| match cue {
            Cue::Engine { pitch, gain } => Some((*pitch, *gain)),
            _ => None,
        })
        .collect();
    assert_eq!(engine.len(), 900, "a note every frame");
    assert!(
        (engine[20].0 - 850.0 / 7_000.0).abs() < 0.01,
        "it idles first"
    );
    // It hits the wall hard enough to wreck the engine (VEH-12), which then runs down.
    let crashed = cues
        .iter()
        .take_while(|cue| !matches!(cue, Cue::Crash { .. }))
        .filter(|cue| matches!(cue, Cue::Engine { .. }))
        .count();
    assert!((400..900).contains(&crashed), "{crashed}");
    assert!(engine[..crashed]
        .iter()
        .all(|(p, g)| (0.1..=1.001).contains(p) && (0.3..=1.0).contains(g)));
    assert!(engine
        .iter()
        .all(|(p, g)| (0.0..=1.001).contains(p) && (0.0..=1.0).contains(g)));
    let last = engine[899];
    assert!(
        last.0 < 0.1,
        "a dead engine is silent, not idling: {last:?}"
    );
    assert!(engine.iter().any(|(p, g)| *p > 0.85 && *g > 0.95));

    let story: Vec<&Cue> = cues
        .iter()
        .filter(|cue| !matches!(cue, Cue::Engine { .. } | Cue::Smoke { .. }))
        .collect();
    println!("{story:?}");
    let first = |want: &dyn Fn(&Cue) -> bool| story.iter().position(|cue| want(cue)).unwrap();
    let pulled = first(&|cue| *cue == Cue::Gear(1));
    let second = first(&|cue| *cue == Cue::Gear(2));
    let skid = first(&|cue| {
        matches!(
            cue,
            Cue::SkidStart {
                wheel: 0,
                surface: 0
            }
        )
    });
    let gripped = first(&|cue| matches!(cue, Cue::SkidStop { wheel: 0 }));
    let crash = first(&|cue| matches!(cue, Cue::Crash { surface: 7, gain } if *gain > 0.2));
    assert!(pulled < second && second < skid && skid < gripped && gripped < crash);
    assert!(cues
        .iter()
        .any(|cue| matches!(cue, Cue::Smoke { at, .. } if at.0.y.abs() < 0.05)));
}
