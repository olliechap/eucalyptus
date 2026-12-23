//! VEH-06: the assists and the air, one at a time. How they feel together is `tests/handling`.

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef, SimJobs,
    Velocity, WorldTransform,
};
use euc_vehicles::{
    examples, spawn_vehicle, step_wheels, AssistMask, ChassisKinematics, Fidelity, GearRequest,
    SurfaceGripTable, TyreModelKind, VehicleDesc, VehicleInput, VehicleModel, VehicleModels,
    VehicleSettings, VehicleSpawn, VehicleTelemetry, VehiclesPlugin, WheelStepContext, Wheels,
};

const CAR: AssetId = AssetId(1);
const DT: f32 = 1.0 / 60.0;
const G: f32 = 9.81;
const AIR: f32 = 1.225;

const ABS: AssistMask = AssistMask {
    abs: true,
    ..AssistMask::NONE
};
const TCS: AssistMask = AssistMask {
    tcs: true,
    ..AssistMask::NONE
};

struct Rig {
    world: World,
    car: Entity,
}

impl Rig {
    /// The vehicle at `speed` along −Z on one level or sloping slab of a grip.
    fn new(desc: &VehicleDesc, grip: f32, tyres: TyreModelKind, speed: f32, slope: f32) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(SimJobs::new(0));
        PhysicsPlugin::new(PhysicsWorldDesc::default())
            .install(&mut world)
            .unwrap();
        VehiclesPlugin.install(&mut world).unwrap();
        world.insert_resource(
            SurfaceGripTable::from_ron(&format!("(surfaces: [(surface: 0, grip: {grip:?})])"))
                .unwrap(),
        );
        world.resource_mut::<VehicleSettings>().unwrap().tyre_model = tyres;
        world
            .resource_mut::<VehicleModels>()
            .unwrap()
            .insert(CAR, VehicleModel::new(desc.clone()).unwrap());
        let tilt = Quat::from_axis_angle(Vec3::X, -slope);
        let floor = world.spawn();
        let half_extents = Vec3::new(400.0, 1.0, 400.0);
        let mut at = WorldTransform::at(WorldPos::ORIGIN.offset(tilt.rotate(-Vec3::Y)));
        at.rotation = tilt;
        world.insert(floor, at).unwrap();
        world
            .insert(floor, Collider::new(ShapeRef::Box { half_extents }))
            .unwrap();
        let car = spawn_vehicle(
            &mut world,
            &VehicleSpawn {
                rotation: tilt,
                velocity: Velocity {
                    linear: tilt.rotate(-Vec3::Z) * speed,
                    angular: Vec3::ZERO,
                },
                ..VehicleSpawn::at(
                    CAR,
                    WorldPos::ORIGIN.offset(tilt.rotate(Vec3::Y) * height(desc)),
                )
            },
        )
        .unwrap();
        let mut rig = Self { world, car };
        rig.run(VehicleInput::default(), 1);
        rig
    }

    fn run(&mut self, input: VehicleInput, ticks: usize) {
        *self.world.get_mut::<VehicleInput>(self.car).unwrap() = input;
        for _ in 0..ticks {
            self.world.run_schedule();
        }
    }

    fn telemetry(&self) -> VehicleTelemetry {
        *self.world.get::<VehicleTelemetry>(self.car).unwrap()
    }

    /// Its motion in its own frame: right, up, back; and the yaw rate to the left.
    fn motion(&self) -> (Vec3, f32) {
        let velocity = self.world.get::<Velocity>(self.car).unwrap();
        let turn = self.world.get::<WorldTransform>(self.car).unwrap().rotation;
        let still = turn.inverse();
        (
            still.rotate(velocity.linear),
            still.rotate(velocity.angular).y,
        )
    }

    fn speed(&self) -> f32 {
        -self.motion().0.z
    }

    fn sideslip(&self) -> f32 {
        let (v, _) = self.motion();
        v.x.atan2(-v.z)
    }
}

/// The height of its origin over the ground at rest on its springs.
fn height(desc: &VehicleDesc) -> f32 {
    let axle = &desc.axles[0];
    let suspension = &axle.wheel.suspension;
    let load = desc.chassis.mass_kg * G / desc.wheel_count() as f32;
    suspension.rest_length_m + axle.wheel.radius_m
        - axle.position[1]
        - load / suspension.spring_n_per_m
}

fn with(on: AssistMask) -> VehicleInput {
    VehicleInput {
        assists_override: Some(on),
        ..VehicleInput::default()
    }
}

/// The slips from least to greatest while `input` is held for `ticks`, after half a second.
fn slips(
    rig: &mut Rig,
    input: VehicleInput,
    ticks: usize,
    wheels: std::ops::Range<usize>,
) -> [f32; 2] {
    let mut range = [f32::INFINITY, f32::NEG_INFINITY];
    rig.run(input, 30);
    for _ in 0..ticks {
        rig.run(input, 1);
        for wheel in &rig.telemetry().wheels()[wheels.clone()] {
            range[0] = range[0].min(wheel.slip_ratio);
            range[1] = range[1].max(wheel.slip_ratio);
        }
    }
    range
}

#[test]
fn abs_holds_the_slip_on_any_surface() {
    let desc = examples::car().unwrap();
    for tyres in TyreModelKind::ALL {
        for grip in [1.0, 0.5, 0.2] {
            let mut stops = [0.0; 2];
            for (stop, on) in stops.iter_mut().zip([ABS, AssistMask::NONE]) {
                let mut rig = Rig::new(&desc, grip, tyres, 30.0, 0.0);
                let brakes = VehicleInput {
                    brake: 1.0,
                    ..with(on)
                };
                let [least, most] = slips(&mut rig, brakes, 60, 0..4);
                let target = desc.assists.target_slip_ratio * grip;
                if on.abs {
                    assert!(
                        least > -1.15 * target && most < -0.4 * target,
                        "{tyres:?} on {grip}: slip {least} to {most}, target {target}"
                    );
                } else if grip < 0.9 {
                    assert!(most < -0.99, "without it they lock: {most}");
                }
                *stop = rig.speed();
            }
            // The brush gives nothing up by locking.
            let slack = if tyres == TyreModelKind::Brush {
                0.6
            } else {
                0.0
            };
            assert!(
                stops[0] < stops[1] + slack,
                "{tyres:?} on {grip}: {stops:?}"
            );
        }
    }
}

#[test]
fn a_car_steers_while_it_brakes() {
    let desc = examples::car().unwrap();
    let mut went = [0.0; 2];
    for (went, on) in went.iter_mut().zip([ABS, AssistMask::NONE]) {
        let mut rig = Rig::new(&desc, 0.5, TyreModelKind::Brush, 25.0, 0.0);
        let input = VehicleInput {
            brake: 1.0,
            steer: 0.2,
            ..with(on)
        };
        rig.run(input, 120);
        *went = rig
            .world
            .get::<WorldTransform>(rig.car)
            .unwrap()
            .position
            .0
            .x as f32;
    }
    assert!(
        went[0] > 3.0,
        "with ABS it goes where it is steered: {went:?}"
    );
    assert!(went[1].abs() < 0.3, "locked, it goes straight on: {went:?}");
}

#[test]
fn abs_leaves_the_handbrake_and_a_standstill_alone() {
    let desc = examples::car().unwrap();
    let mut rig = Rig::new(&desc, 1.0, TyreModelKind::Brush, 20.0, 0.0);
    let pulled = VehicleInput {
        handbrake: true,
        ..with(AssistMask::ALL)
    };
    rig.run(pulled, 30);
    for wheel in &rig.telemetry().wheels()[2..] {
        assert!(wheel.spin_rad_s.abs() < 0.01, "it locks: {wheel:?}");
    }
    // Stopped by the brake on a slope, and held there by it.
    let mut rig = Rig::new(&desc, 1.0, TyreModelKind::Brush, 5.0, 0.15);
    let brakes = VehicleInput {
        brake: 1.0,
        ..with(AssistMask::ALL)
    };
    rig.run(brakes, 180);
    let from = rig.world.get::<WorldTransform>(rig.car).unwrap().position;
    rig.run(brakes, 600);
    let to = rig.world.get::<WorldTransform>(rig.car).unwrap().position;
    let crept = to.distance(from);
    assert!(crept < 0.002, "it crept {crept} m in 10 s");
}

#[test]
fn traction_control_holds_the_slip_forwards_and_in_reverse() {
    let desc = examples::car().unwrap();
    for tyres in TyreModelKind::ALL {
        for grip in [1.0, 0.5, 0.2] {
            for way in [1.0, -1.0] {
                let mut speeds = [0.0; 2];
                for (speed, on) in speeds.iter_mut().zip([TCS, AssistMask::NONE]) {
                    let mut rig = Rig::new(&desc, grip, tyres, 0.0, 0.0);
                    if way < 0.0 {
                        rig.run(
                            VehicleInput {
                                gear_request: GearRequest::Set(-1),
                                ..with(on)
                            },
                            1,
                        );
                    }
                    let full = VehicleInput {
                        throttle: 1.0,
                        ..with(on)
                    };
                    // Past 2 m/s, below which slip is measured as if at that.
                    rig.run(full, (60.0 / grip) as usize);
                    let [least, most] = slips(&mut rig, full, 60, 2..4);
                    let most = most.abs().max(least.abs());
                    let target = desc.assists.target_slip_ratio * grip;
                    if on.tcs {
                        assert!(
                            most < 1.15 * target,
                            "{tyres:?} on {grip}, {way}: slip {most}, target {target}"
                        );
                    } else if grip < 0.4 {
                        assert!(most > 0.5, "without it they spin: {most}");
                    }
                    *speed = rig.speed() * way;
                }
                assert!(speeds[0] > 1.0, "it pulls away: {speeds:?}");
                // The brush gives nothing up by spinning.
                let slides = grip < 0.4 && tyres == TyreModelKind::MagicFormula;
                let slack = if slides { 1.0 } else { 0.9 };
                assert!(
                    speeds[0] > slack * speeds[1],
                    "{tyres:?} {grip} {way}: {speeds:?}"
                );
            }
        }
    }
}

/// The most a car slides sideways on a slippery road, flicked from a turn into the other at full
/// throttle, or with the handbrake pulled for half a second in a turn.
fn slide(on: AssistMask, handbrake: bool) -> f32 {
    let desc = examples::car().unwrap();
    let mut rig = Rig::new(&desc, 0.4, TyreModelKind::Brush, 25.0, 0.0);
    let mut most = 0.0f32;
    for tick in 0..240 {
        let input = VehicleInput {
            throttle: if handbrake { 0.0 } else { 1.0 },
            handbrake: handbrake && (40..70).contains(&tick),
            steer: match tick {
                0..=39 => 0.25,
                40..=79 if !handbrake => -0.25,
                _ => 0.0,
            },
            ..with(on)
        };
        rig.run(input, 1);
        most = most.max(rig.sideslip().abs());
    }
    most
}

#[test]
fn the_stability_assists_keep_the_ends_from_swapping() {
    let esc = AssistMask {
        esc: true,
        ..AssistMask::NONE
    };
    let countersteer = AssistMask {
        countersteer: true,
        ..AssistMask::NONE
    };
    let both = AssistMask {
        countersteer: true,
        ..esc
    };
    for handbrake in [false, true] {
        let [bare, tcs, esc, countersteer, both, all] = [
            AssistMask::NONE,
            TCS,
            esc,
            countersteer,
            both,
            AssistMask::ALL,
        ]
        .map(|on| slide(on, handbrake));
        println!(
            "sideslip, handbrake {handbrake}: bare {bare}, tcs {tcs}, esc {esc}, \
             countersteer {countersteer}, both {both}, all {all}"
        );
        assert!(bare > 1.5, "it swaps ends without them: {bare}");
        assert!(esc < 0.3 && both < 0.3, "{esc}, {both}");
        assert!(all < 0.4, "{all}");
        assert!(countersteer < 0.5 * bare, "{countersteer}");
        // The throttle brought the one slide on, and the handbrake the other.
        assert!(handbrake || tcs < 0.3, "{tcs}");
    }
}

#[test]
fn steering_assist_gives_full_lock_at_rest_and_the_best_angle_at_speed() {
    let desc = examples::car().unwrap();
    let on = AssistMask {
        steering: true,
        ..AssistMask::NONE
    };
    let lock = desc.axles[0].max_steer_rad;
    let held = VehicleInput {
        steer: 1.0,
        ..with(on)
    };
    let mut rig = Rig::new(&desc, 1.0, TyreModelKind::MagicFormula, 0.0, 0.0);
    rig.run(held, 5);
    assert_eq!(rig.telemetry().wheels()[0].steer_rad, lock);
    let mut turned = [0.0; 2];
    for (turned, on) in turned.iter_mut().zip([on, AssistMask::NONE]) {
        let mut rig = Rig::new(&desc, 1.0, TyreModelKind::MagicFormula, 30.0, 0.0);
        rig.run(
            VehicleInput {
                steer: 1.0,
                ..with(on)
            },
            60,
        );
        let wheel = rig.telemetry().wheels()[0];
        if on.steering {
            assert!(wheel.steer_rad < 0.7 * lock, "{wheel:?}");
        }
        *turned = -rig.motion().1;
    }
    assert!(
        turned[0] > 1.1 * turned[1],
        "it turns harder for it: {turned:?}"
    );
    // The driver may still steer out of a slide at any speed.
    let mut rig = Rig::new(&desc, 1.0, TyreModelKind::Brush, 30.0, 0.0);
    rig.run(
        VehicleInput {
            steer: 0.05,
            ..with(on)
        },
        5,
    );
    let small = rig.telemetry().wheels()[0].steer_rad;
    assert!(
        (small - 0.05 * lock).abs() < 1e-6,
        "a small angle is his: {small}"
    );
}

#[test]
fn an_input_decides_then_a_setting_and_the_description() {
    let locks = |desc: &VehicleDesc, allowed: AssistMask, input: Option<AssistMask>| {
        let mut rig = Rig::new(desc, 0.4, TyreModelKind::Brush, 25.0, 0.0);
        rig.world.resource_mut::<VehicleSettings>().unwrap().assists = allowed;
        rig.run(
            VehicleInput {
                brake: 1.0,
                assists_override: input,
                ..VehicleInput::default()
            },
            60,
        );
        rig.telemetry().wheels()[0].spin_rad_s < 0.1
    };
    let car = examples::car().unwrap();
    let mut without = car.clone();
    without.assists.abs = false;
    let (all, none) = (AssistMask::ALL, AssistMask::NONE);
    assert!(!locks(&car, all, None));
    assert!(locks(&car, none, None), "the setting switches it off");
    assert!(locks(&without, all, None), "the description has none");
    assert!(locks(&car, all, Some(none)), "the input goes first");
    assert!(!locks(&without, none, Some(all)));
}

/// The impulses of one step in the air, where there is only the wind.
fn in_the_wind(desc: &VehicleDesc, linear: Vec3, angular: Vec3) -> Vec<(Vec3, WorldPos)> {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    world.run_schedule();
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let query = physics.query();
    let model = VehicleModel::new(desc.clone()).unwrap();
    let ctx = WheelStepContext {
        query: &query,
        filter: QueryFilter::default(),
        materials: &physics.desc().materials,
        surfaces: &SurfaceGripTable::default(),
        tyres: TyreModelKind::Brush,
        wetness: 0.0,
        substeps: 4,
        assists: AssistMask::ALL,
        dt: DT,
    };
    let chassis = ChassisKinematics {
        position: WorldPos(DVec3::new(0.0, 100.0, 0.0)),
        rotation: Quat::IDENTITY,
        linear,
        angular,
        body: None,
    };
    let mut wheels = Wheels::default();
    step_wheels(
        &ctx,
        &model,
        Fidelity::Full,
        &VehicleInput::default(),
        &chassis,
        &mut wheels,
    )
    .impulses()
    .to_vec()
}

#[test]
fn drag_and_downforce_are_the_descriptions() {
    let mut desc = examples::car().unwrap();
    let aero = &mut desc.aero;
    // Through the centre of mass, so that all of the car is behind it.
    aero.centre_of_pressure = desc.chassis.com_offset;
    aero.lift_by_speed = vec![euc_vehicles::CurvePoint { x: 0.0, y: -0.5 }];
    let area = aero.frontal_area_m2;
    let drag_coefficient = aero.drag_coefficient;
    let speed = 40.0;
    let pressed = 0.5 * AIR * area * speed * speed;
    let [(impulse, at)] = in_the_wind(&desc, -Vec3::Z * speed, Vec3::ZERO)[..] else {
        panic!("one push");
    };
    let (drag, lift) = (impulse.z / DT, impulse.y / DT);
    assert!(
        (drag / (pressed * drag_coefficient) - 1.0).abs() < 1e-3,
        "{drag}"
    );
    assert!((lift / (-0.5 * pressed) - 1.0).abs() < 1e-3, "{lift}");
    let offset = (at.0.y - 100.0) as f32;
    assert!((offset - desc.chassis.com_offset[1]).abs() < 1e-5);
    // A wing gives none backwards.
    let [(impulse, _)] = in_the_wind(&desc, Vec3::Z * speed, Vec3::ZERO)[..] else {
        panic!("one push");
    };
    assert_eq!(impulse.y, 0.0);
    assert!(in_the_wind(&desc, Vec3::ZERO, Vec3::ZERO).is_empty());
}

#[test]
fn the_air_gives_no_energy() {
    let mut rng = Rng::stream(6, StreamId(6));
    let mut desc = examples::car().unwrap();
    for case in 0..500 {
        let mut part = |size: f32| size * (2.0 * (rng.next_u32() as f32 / u32::MAX as f32) - 1.0);
        desc.aero.drag_coefficient = part(5.0).abs();
        desc.aero.lift_by_speed = vec![euc_vehicles::CurvePoint {
            x: 0.0,
            y: part(4.0),
        }];
        desc.aero.centre_of_pressure = desc.chassis.com_offset;
        // Up to four times the speed of sound: the drag must not turn it round.
        let size = 1400.0 * part(1.0).abs();
        let v = Vec3::new(part(1.0), part(1.0), part(1.0)).normalize_or_zero() * size;
        for (impulse, _) in in_the_wind(&desc, v, Vec3::ZERO) {
            let along = impulse.dot(v) / v.length();
            let momentum = desc.chassis.mass_kg * v.length();
            assert!(
                along <= 1e-4 * impulse.length() && along >= -momentum,
                "case {case}: {impulse:?} at {v:?}"
            );
        }
    }
}

#[test]
fn a_step_with_the_assists_is_pure_and_finite() {
    let desc = examples::car().unwrap();
    let mut rig = Rig::new(&desc, 0.7, TyreModelKind::Brush, 0.0, 0.0);
    rig.run(VehicleInput::default(), 1);
    let physics = rig.world.resource::<PhysicsWorld>().unwrap();
    let query = physics.query();
    let model = VehicleModel::new(desc.clone()).unwrap();
    let mut rng = Rng::stream(66, StreamId(6));
    let mut wheels = Wheels::default();
    for step in 0..5000 {
        let mut part = |size: f32| size * (2.0 * (rng.next_u32() as f32 / u32::MAX as f32) - 1.0);
        let ctx = WheelStepContext {
            query: &query,
            filter: QueryFilter::default(),
            materials: &physics.desc().materials,
            surfaces: rig.world.resource::<SurfaceGripTable>().unwrap(),
            tyres: TyreModelKind::ALL[step % 2],
            wetness: part(1.0).abs(),
            substeps: 4,
            assists: AssistMask::ALL,
            dt: DT,
        };
        let chassis = ChassisKinematics {
            position: WorldPos(DVec3::new(0.0, f64::from(height(&desc) + part(0.2)), 0.0)),
            rotation: Quat::from_axis_angle(Vec3::Y, part(3.0)),
            linear: Vec3::new(part(60.0), part(3.0), part(60.0)),
            angular: Vec3::new(part(1.0), part(6.0), part(1.0)),
            body: None,
        };
        let input = VehicleInput {
            throttle: part(1.0),
            brake: part(1.0),
            steer: part(1.0),
            handbrake: part(1.0) > 0.8,
            ..VehicleInput::default()
        };
        let fidelity = [Fidelity::Full, Fidelity::Reduced][step / 2 % 2];
        let mut again = wheels;
        let forces = step_wheels(&ctx, &model, fidelity, &input, &chassis, &mut wheels);
        let same = step_wheels(&ctx, &model, fidelity, &input, &chassis, &mut again);
        assert_eq!(forces.impulses(), same.impulses(), "step {step}");
        assert_eq!(wheels, again, "step {step}");
        for (impulse, _) in forces.impulses() {
            assert!(impulse.length() < 40_000.0, "step {step}: {impulse:?}");
        }
        for wheel in wheels.states() {
            assert!(wheel.spin_rad_s.is_finite() && wheel.steer_rad.is_finite());
        }
    }
}
