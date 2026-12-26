//! VEH-05: the engine, the clutch, the gearbox and the differentials, on a stepped world and step
//! by step on a chassis held still.

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef, Velocity,
    WorldTransform,
};
use euc_vehicles::{
    examples, sample_curve, spawn_vehicle, step_vehicle, AeroDesc, AssistDesc, AssistMask,
    ChassisKinematics, DamageEffects, DiffDesc, DiffKind, DiffLocation, Drivetrain, Fidelity,
    GearRequest, SurfaceGripTable, TyreModelKind, Vehicle, VehicleDesc, VehicleInput, VehicleModel,
    VehicleModels, VehicleSettings, VehicleSpawn, VehicleStepContext, VehiclesPlugin, Wheels,
};

const CAR: AssetId = AssetId(1);
const DT: f32 = 1.0 / 60.0;
const G: f32 = 9.81;
const RAD_S_PER_RPM: f32 = std::f32::consts::PI / 30.0;

/// The example car without assists or air, so that what is measured is its drivetrain's work alone.
fn car() -> VehicleDesc {
    let mut desc = examples::car().unwrap();
    desc.assists = AssistDesc {
        abs: false,
        tcs: false,
        esc: false,
        steering: false,
        countersteer: false,
        ..desc.assists
    };
    desc.aero = AeroDesc {
        drag_coefficient: 0.0,
        lift_by_speed: Vec::new(),
        ..desc.aero
    };
    desc
}

/// The example car with a gearbox the driver shifts.
fn manual() -> VehicleDesc {
    let mut desc = car();
    desc.gearbox.as_mut().unwrap().automatic = false;
    desc
}

/// The example car as an electric one: one gear and a motor that pulls from standstill.
fn electric() -> VehicleDesc {
    let mut desc = car();
    let engine = desc.engine.as_mut().unwrap();
    engine.electric = true;
    engine.idle_rpm = 0.0;
    engine.redline_rpm = 12_000.0;
    engine.inertia = 0.05;
    let gearbox = desc.gearbox.as_mut().unwrap();
    gearbox.ratios = vec![1.0];
    gearbox.reverse_ratio = 1.0;
    gearbox.final_drive = 9.0;
    desc
}

fn with_diff(mut desc: VehicleDesc, kind: DiffKind) -> VehicleDesc {
    desc.differentials[0].kind = kind;
    desc
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn slab(world: &mut World, position: WorldPos, rotation: Quat, half_extents: Vec3) {
    let entity = world.spawn();
    world
        .insert(entity, WorldTransform { position, rotation })
        .unwrap();
    world
        .insert(entity, Collider::new(ShapeRef::Box { half_extents }))
        .unwrap();
}

fn empty_world(desc: VehicleDesc) -> World {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    world
        .resource_mut::<VehicleModels>()
        .unwrap()
        .insert(CAR, VehicleModel::new(desc).unwrap());
    world
}

fn height(desc: &VehicleDesc) -> f64 {
    let axle = &desc.axles[0];
    f64::from(axle.wheel.suspension.rest_length_m + axle.wheel.radius_m - axle.position[1]) - 0.08
}

/// A car at `speed` along −Z on a level street three kilometres long.
fn drive(desc: VehicleDesc, speed: f32) -> (World, Entity) {
    let y = height(&desc);
    let mut world = empty_world(desc);
    for i in -2..30 {
        slab(
            &mut world,
            at(0.0, -1.0, f64::from(i) * -100.0),
            Quat::IDENTITY,
            Vec3::new(50.0, 1.0, 50.0),
        );
    }
    let car = spawn_vehicle(
        &mut world,
        &VehicleSpawn {
            velocity: Velocity {
                linear: Vec3::new(0.0, 0.0, -speed),
                angular: Vec3::ZERO,
            },
            ..VehicleSpawn::at(CAR, at(0.0, y, 0.0))
        },
    )
    .unwrap();
    (world, car)
}

fn run(world: &mut World, ticks: usize) {
    for _ in 0..ticks {
        world.run_schedule();
    }
}

fn input(world: &mut World, car: Entity, set: impl FnOnce(&mut VehicleInput)) {
    set(world.get_mut::<VehicleInput>(car).unwrap());
}

/// Asks for a gear for one tick.
fn shift(world: &mut World, car: Entity, request: GearRequest) {
    input(world, car, |input| input.gear_request = request);
    run(world, 1);
    input(world, car, |input| input.gear_request = GearRequest::None);
}

fn train(world: &World, car: Entity) -> Drivetrain {
    *world.get::<Wheels>(car).unwrap().drivetrain()
}

fn spins(world: &World, car: Entity) -> Vec<f32> {
    let wheels = world.get::<Wheels>(car).unwrap();
    wheels.states().iter().map(|w| w.spin_rad_s).collect()
}

/// How fast it drives ahead.
fn ahead(world: &World, car: Entity) -> f32 {
    let v = world.get::<Velocity>(car).unwrap().linear;
    let turn = world.get::<WorldTransform>(car).unwrap().rotation;
    -v.dot(turn.rotate(Vec3::Z))
}

fn ratio(desc: &VehicleDesc, gear: i8) -> f32 {
    let gearbox = desc.gearbox.as_ref().unwrap();
    gearbox.ratios[gear as usize - 1] * gearbox.final_drive
}

#[test]
fn a_car_pulls_away_and_shifts_up() {
    let (mut world, car) = drive(car(), 0.0);
    run(&mut world, 60);
    let parked = train(&world, car);
    assert_eq!(parked.gear, 0);
    assert!(
        (parked.engine_rpm() - 850.0).abs() < 1.0,
        "it idles: {parked:?}"
    );
    assert!(ahead(&world, car).abs() < 0.01);

    input(&mut world, car, |input| input.throttle = 1.0);
    let (mut gears, mut to_100, mut slowest) = (vec![], None, f32::INFINITY);
    let mut before = ahead(&world, car);
    let mut speeds = vec![before];
    for tick in 0..1800 {
        run(&mut world, 1);
        let (now, state) = (ahead(&world, car), train(&world, car));
        if gears.last() != Some(&state.gear) {
            gears.push(state.gear);
        }
        assert!(state.engine_rpm() < 7_000.5, "{state:?}");
        if tick > 6 {
            slowest = slowest.min((now - before) / DT);
        }
        if now > 100.0 / 3.6 && to_100.is_none() {
            to_100 = Some(tick as f32 * DT);
        }
        before = now;
        speeds.push(now);
    }
    let slowest_tenth = speeds
        .windows(7)
        .skip(6)
        .map(|w| (w[6] - w[0]) / (6.0 * DT))
        .fold(f32::INFINITY, f32::min);
    let to_100 = to_100.unwrap();
    println!("0 to 100 km/h in {to_100} s, gears {gears:?}, {before} m/s after 30 s");
    println!("least acceleration {slowest} m/s2 in a tick, {slowest_tenth} over a tenth");
    assert_eq!(gears, [1, 2, 3, 4, 5, 6], "each gear once, in order");
    // 1,350 kg with 240 N m at the rear wheels: plausible for its class (no air drag yet).
    assert!((5.0..=9.0).contains(&to_100), "{to_100}");
    // A shift coasts. The tyres' bend springs back in its first ticks, and that is all that is
    // felt.
    assert!(slowest_tenth > -0.4 && slowest > -2.0);
}

/// The gate: what the engine gives is what arrives, by hand, through each gear.
#[test]
fn acceleration_is_the_engines_torque() {
    let desc = manual();
    for gear in [2, 3, 5] {
        let radius = desc.axles[1].wheel.radius_m;
        let ratio = ratio(&desc, gear);
        let start = 3_200.0 * RAD_S_PER_RPM / ratio * radius;
        let (mut world, car) = drive(desc.clone(), start);
        run(&mut world, 30);
        shift(&mut world, car, GearRequest::Set(i32::from(gear)));
        input(&mut world, car, |input| input.throttle = 0.8);
        run(&mut world, 45);
        let (from, rpm) = (ahead(&world, car), train(&world, car).engine_rpm());
        run(&mut world, 30);
        let gained = (ahead(&world, car) - from) / 0.5;
        let engine = desc.engine.as_ref().unwrap();
        let rpm = 0.5 * (rpm + train(&world, car).engine_rpm());
        let nm = 0.8 * sample_curve(&engine.torque_curve, rpm)
            - 0.2 * engine.engine_brake_nm * rpm / engine.redline_rpm;
        let turning = 4.0 * desc.axles[0].wheel.inertia + engine.inertia * ratio * ratio;
        let by_hand = (nm * ratio / radius - 0.012 * desc.chassis.mass_kg * G)
            / (desc.chassis.mass_kg + turning / radius.powi(2));
        println!("gear {gear} at {rpm} rpm: {gained} m/s2, by hand {by_hand}");
        assert!((gained / by_hand - 1.0).abs() < 0.01, "gear {gear}");
    }
}

/// A chassis held still, or moved along by hand: the step alone, without physics' answer.
struct Rig {
    world: World,
    model: VehicleModel,
    wheels: Wheels,
    fidelity: Fidelity,
    substeps: u32,
    tyres: TyreModelKind,
    chassis: ChassisKinematics,
}

impl Rig {
    /// Over ground from `left` to `right` across the car, at `speed` along −Z.
    fn new(desc: VehicleDesc, ground: Option<(f64, f64)>, speed: f32) -> Self {
        let y = height(&desc);
        let mut world = empty_world(desc.clone());
        if let Some((left, right)) = ground {
            slab(
                &mut world,
                at(0.5 * (left + right), -1.0, 0.0),
                Quat::IDENTITY,
                Vec3::new(0.5 * (right - left) as f32, 1.0, 50.0),
            );
        }
        run(&mut world, 1);
        Self {
            world,
            model: VehicleModel::new(desc).unwrap(),
            wheels: Wheels::default(),
            fidelity: Fidelity::Full,
            substeps: 4,
            tyres: TyreModelKind::Brush,
            chassis: ChassisKinematics {
                position: at(0.0, y, 0.0),
                rotation: Quat::IDENTITY,
                linear: Vec3::new(0.0, 0.0, -speed),
                angular: Vec3::ZERO,
                body: None,
            },
        }
    }

    fn step(&mut self, input: &VehicleInput) {
        let physics = self.world.resource::<PhysicsWorld>().unwrap();
        let query = physics.query();
        let ctx = VehicleStepContext {
            query: &query,
            filter: QueryFilter::default(),
            materials: &physics.desc().materials,
            surfaces: self.world.resource::<SurfaceGripTable>().unwrap(),
            tyres: self.tyres,
            wetness: 0.0,
            substeps: self.substeps,
            assists: AssistMask::NONE,
            damage: DamageEffects::default(),
            ground: None,
            water: None,
            dt: DT,
            tick_dt: DT,
        };
        let forces = step_vehicle(
            &ctx,
            &self.model,
            self.fidelity,
            input,
            &self.chassis,
            &mut self.wheels,
        );
        for (impulse, _) in forces.impulses() {
            assert!(impulse.length().is_finite());
        }
    }

    fn spin(&self, wheel: usize) -> f32 {
        self.wheels.states()[wheel].spin_rad_s
    }

    fn force(&self, wheel: usize) -> f32 {
        self.wheels.states()[wheel].force_n[0]
    }
}

fn throttle(throttle: f32) -> VehicleInput {
    VehicleInput {
        throttle,
        ..VehicleInput::default()
    }
}

/// The gate: in every substep the torques at the engine, the gearbox and each wheel add up to what
/// speeds them up.
#[test]
fn torques_balance_at_the_engine_and_at_every_wheel() {
    let mut four = manual();
    four.axles[0].drive_share = 0.4;
    four.axles[1].drive_share = 0.6;
    for (name, desc) in [
        ("open", with_diff(manual(), DiffKind::Open)),
        ("limited slip", manual()),
        ("locked", with_diff(manual(), DiffKind::Locked)),
        ("four wheels", four),
        ("electric", electric()),
    ] {
        let mut rig = Rig::new(desc.clone(), Some((-50.0, 50.0)), 12.0);
        rig.substeps = 1;
        let radius = desc.axles[1].wheel.radius_m;
        let (engine, inertia) = (desc.engine.clone().unwrap(), desc.axles[1].wheel.inertia);
        let mut input = throttle(0.7);
        input.gear_request = GearRequest::Set(1);
        let mut worst = [0.0f32; 2];
        for tick in 0..240 {
            // Turning, so that the two sides differ, and a brake that comes and goes.
            rig.chassis.angular = Vec3::new(0.0, 0.3 * (tick as f32 * 0.05).sin(), 0.0);
            input.brake = if tick % 60 > 40 { 0.05 } else { 0.0 };
            let before = rig.wheels;
            rig.step(&input);
            if tick < 60 {
                continue;
            }
            let (was, now) = (before.drivetrain(), rig.wheels.drivetrain());
            let ratio = ratio(&desc, 1);
            let rpm = was.engine_rpm();
            let given = now.load * sample_curve(&engine.torque_curve, rpm);
            let braked = 0.3 * engine.engine_brake_nm * now.engine_rpm() / engine.redline_rpm;
            let sped = engine.inertia * (now.engine_rad_s - was.engine_rad_s) / DT;
            let at_engine = given - braked - now.clutch_nm - sped;
            // Every wheel: its tyre, its brake and its rolling resistance.
            let mut at_wheels = ratio * now.clutch_nm;
            for (index, (a, b)) in before.states().iter().zip(rig.wheels.states()).enumerate() {
                let axle = &desc.axles[index / 2];
                at_wheels -= inertia * (b.spin_rad_s - a.spin_rad_s) / DT
                    + b.force_n[0] * radius
                    + input.brake * axle.brake_torque_nm
                    + 0.012 * b.load_n * radius;
            }
            worst = [
                worst[0].max(at_engine.abs()),
                worst[1].max((at_wheels / ratio).abs()),
            ];
        }
        println!("{name}: engine {} N m, wheels {} N m", worst[0], worst[1]);
        assert!(worst[0] < 0.5 && worst[1] < 0.5, "{name}: {worst:?}");
    }
}

/// The gate: wheels in the air, where nothing but their own small inertia holds them.
#[test]
fn airborne_wheels_are_stable() {
    for kind in [DiffKind::Open, DiffKind::LimitedSlip, DiffKind::Locked] {
        for (fidelity, substeps) in [
            (Fidelity::Full, 4),
            (Fidelity::Full, 1),
            (Fidelity::Reduced, 1),
        ] {
            for (base, name) in [(manual(), "engine"), (electric(), "motor")] {
                let mut desc = with_diff(base, kind);
                // A feather of a wheel.
                for axle in &mut desc.axles {
                    axle.wheel.inertia = 0.05;
                }
                let redline = desc.engine.as_ref().unwrap().redline_rpm * RAD_S_PER_RPM;
                let top = redline / ratio(&desc, 1);
                let mut rig = Rig::new(desc, None, 0.0);
                (rig.fidelity, rig.substeps) = (fidelity, substeps);
                let mut input = throttle(1.0);
                input.gear_request = GearRequest::Set(1);
                for tick in 0..300 {
                    rig.step(&input);
                    assert_eq!(rig.wheels.grounded(), 0);
                    for wheel in [2, 3] {
                        let spin = rig.spin(wheel);
                        assert!(
                            (0.0..=top * 1.001).contains(&spin),
                            "{name} {kind:?}: {spin}"
                        );
                        // It sits on the limiter, still.
                        if tick > 240 {
                            assert!((spin - top).abs() < top * 1e-3, "{name} {kind:?}: {spin}");
                        }
                    }
                    assert_eq!([rig.spin(0), rig.spin(1)], [0.0; 2], "undriven wheels rest");
                }
                // The brake stops them inside a few ticks and holds them, throttle or none.
                input = VehicleInput {
                    brake: 1.0,
                    ..VehicleInput::default()
                };
                for _ in 0..120 {
                    rig.step(&input);
                }
                assert_eq!([rig.spin(2), rig.spin(3)], [0.0; 2]);
            }
        }
    }
}

/// One driven wheel in the air and one on the ground: what each differential does about it.
#[test]
fn a_differential_decides_what_an_airborne_wheel_costs() {
    let pull = |kind: DiffKind| {
        // Ground under the right wheels only.
        let mut rig = Rig::new(with_diff(manual(), kind), Some((0.2, 40.0)), 0.0);
        let mut input = throttle(0.6);
        input.gear_request = GearRequest::Set(1);
        for _ in 0..180 {
            rig.step(&input);
        }
        assert_eq!(rig.wheels.grounded(), 2);
        (
            rig.force(3),
            rig.spin(2),
            rig.spin(3),
            *rig.wheels.drivetrain(),
        )
    };
    let (open, spun, ..) = pull(DiffKind::Open);
    let (slip, left, right, train) = pull(DiffKind::LimitedSlip);
    let (locked, one, other, _) = pull(DiffKind::Locked);
    println!("open {open} N with the wheel at {spun} rad/s; limited slip {slip} N at {left} and");
    println!("{right}; locked {locked} N at {one} and {other}; {train:?}");
    let radius = car().axles[1].wheel.radius_m;
    let rolling = 0.012 * G * 1350.0 / 4.0;
    assert!(
        spun > 10.0 && open.abs() < 2.0 * rolling,
        "an open one pulls with nothing"
    );
    // The example's: 60 N m of preload, and what of the engine's torque it adds.
    let least = 60.0 / radius;
    assert!(
        slip > 0.9 * least && slip < locked,
        "{slip} of at least {least}"
    );
    assert!(
        (one - other).abs() < 1e-2,
        "a locked one turns both alike: {one} {other}"
    );
    assert!(locked > 1_000.0);
}

#[test]
fn a_centre_differential_shares_between_the_axles() {
    let four = |kind: Option<DiffKind>| {
        let mut desc = with_diff(manual(), DiffKind::Open);
        desc.axles[0].drive_share = 0.4;
        desc.axles[1].drive_share = 0.6;
        desc.differentials.extend(kind.map(|kind| DiffDesc {
            location: DiffLocation::Centre,
            kind,
            preload_nm: 50.0,
            lock_ratio: 0.2,
        }));
        desc
    };
    // Rolling with grip to spare, each axle pulls by its share.
    let mut rig = Rig::new(four(None), Some((-50.0, 50.0)), 8.0);
    let mut input = throttle(0.5);
    input.gear_request = GearRequest::Set(2);
    for _ in 0..240 {
        rig.step(&input);
    }
    let radius = car().axles[1].wheel.radius_m;
    let rolling = |wheel: usize| 0.012 * rig.wheels.states()[wheel].load_n;
    let pulls: Vec<f32> = (0..4).map(|w| rig.force(w) + rolling(w)).collect();
    let nm = rig.wheels.drivetrain().clutch_nm * ratio(&car(), 2);
    println!("{pulls:?} N from {nm} N m");
    for (wheel, pull) in pulls.iter().enumerate() {
        let share = [0.2, 0.3][wheel / 2];
        assert!((pull * radius / nm - share).abs() < 0.005, "{pulls:?}");
    }
    // Front wheels held by a light brake: a locked centre keeps the axles together.
    let apart = |kind| {
        let mut desc = four(kind);
        desc.axles[1].brake_torque_nm = 0.0;
        let mut rig = Rig::new(desc, None, 0.0);
        let mut input = throttle(0.5);
        input.gear_request = GearRequest::Set(1);
        input.brake = 0.1;
        for _ in 0..240 {
            rig.step(&input);
        }
        (rig.spin(0) + rig.spin(1), rig.spin(2) + rig.spin(3))
    };
    let (open_front, open_rear) = apart(None);
    let (front, rear) = apart(Some(DiffKind::Locked));
    println!("open {open_front} and {open_rear}, locked {front} and {rear}");
    assert!(open_rear > open_front + 10.0);
    assert!((front - rear).abs() < 0.05 && front > 10.0);
}

#[test]
fn the_engine_idles_and_keeps_to_its_redline() {
    for desc in [car(), manual()] {
        let mut rig = Rig::new(desc, Some((-50.0, 50.0)), 0.0);
        // Neutral is asked for as long as the throttle is open: an automatic would pull away.
        let mut input = throttle(1.0);
        input.gear_request = GearRequest::Set(0);
        for _ in 0..240 {
            rig.step(&input);
        }
        let revving = *rig.wheels.drivetrain();
        println!("{revving:?} at {} rpm", revving.engine_rpm());
        assert!((revving.engine_rpm() - 7_000.0).abs() < 1.0);
        assert_eq!(revving.gear, 0);
        assert_eq!(rig.force(3), 0.0);
        input.throttle = 0.0;
        for _ in 0..1200 {
            rig.step(&input);
        }
        assert!((rig.wheels.drivetrain().engine_rpm() - 850.0).abs() < 1.0);
    }
}

#[test]
fn a_shift_cuts_the_drive_for_its_time() {
    let desc = manual();
    let speed = 4_500.0 * RAD_S_PER_RPM / ratio(&desc, 2) * desc.axles[1].wheel.radius_m;
    let (mut world, car) = drive(desc.clone(), speed);
    run(&mut world, 5);
    shift(&mut world, car, GearRequest::Set(2));
    input(&mut world, car, |input| input.throttle = 1.0);
    run(&mut world, 60);
    assert!(train(&world, car).clutch_nm > 150.0);
    let before = train(&world, car).engine_rpm();
    shift(&mut world, car, GearRequest::Up);
    let mut open = 0;
    while train(&world, car).shift_left_s > 0.0 {
        let state = train(&world, car);
        assert_eq!((state.gear, state.load), (3, 0.0));
        open += 1;
        run(&mut world, 1);
    }
    let after = train(&world, car);
    println!("{open} ticks open; {before} to {} rpm", after.engine_rpm());
    // 0.2 s at 60 Hz, the last of them ending it.
    assert!((11..=12).contains(&open), "{open}");
    // The engine comes out at the new gear's speed, so nothing jerks.
    let fits = spins(&world, car)[2] * ratio(&desc, 3) / RAD_S_PER_RPM;
    assert!((after.engine_rpm() / fits - 1.0).abs() < 0.02);
    run(&mut world, 3);
    assert!(train(&world, car).clutch_nm > 150.0, "it pulls again");
}

/// The clutch opens over the first quarter of a shift. Opened at once, it lets the bend of the
/// driven tyres spring back, which pulled the car up at 1.7 m/s² for a tick.
#[test]
fn a_shift_does_not_jerk_the_car_back() {
    let (mut world, car) = drive(car(), 0.0);
    input(&mut world, car, |input| input.throttle = 1.0);
    let forward = |world: &World| -world.get::<Velocity>(car).unwrap().linear.z;
    let (mut before, mut worst, mut shifts, mut ticks) = (0.0, 0.0f32, 0, 0);
    let mut back = 0;
    for _ in 0..700 {
        run(&mut world, 1);
        let now = forward(&world);
        let (gained, state) = ((now - before) / DT, train(&world, car));
        before = now;
        if state.shift_left_s <= 0.0 {
            ticks = 0;
            continue;
        }
        shifts += usize::from(ticks == 0);
        ticks += 1;
        worst = worst.min(gained);
        back += usize::from(gained < -0.2);
        // With the clutch open it rolls: 0.114 m/s² of rolling resistance.
        if ticks > 6 {
            assert!((gained + 0.115).abs() < 0.03, "{ticks} into it: {gained}");
        }
    }
    println!("{shifts} shifts, at worst {worst} m/s2");
    assert_eq!(shifts, 3);
    assert!(worst > -0.5, "{worst}");
    assert!(back <= shifts, "{back} ticks of it, more than one a shift");
}

#[test]
fn a_gear_asked_for_during_a_shift_comes_after_it() {
    let desc = manual();
    let speed = 4_500.0 * RAD_S_PER_RPM / ratio(&desc, 2) * desc.axles[1].wheel.radius_m;
    let (mut world, car) = drive(desc, speed);
    run(&mut world, 5);
    shift(&mut world, car, GearRequest::Set(2));
    run(&mut world, 60);
    // Two quick pulls: 2 to 3, and 3 to 4 when that is over.
    shift(&mut world, car, GearRequest::Up);
    run(&mut world, 3);
    shift(&mut world, car, GearRequest::Up);
    assert_eq!(train(&world, car).gear, 3);
    run(&mut world, 30);
    assert_eq!(train(&world, car).gear, 4);
    // It is taken once.
    run(&mut world, 60);
    let state = train(&world, car);
    assert_eq!((state.gear, state.asked), (4, GearRequest::None));
}

#[test]
fn an_automatic_shifts_by_speed_and_throttle_without_hunting() {
    // Gently, it shifts early; with the throttle down, late.
    let top_rpm = |open: f32| {
        let (mut world, car) = drive(car(), 0.0);
        input(&mut world, car, |input| input.throttle = open);
        let (mut highest, mut shifts, mut gear) = (0.0f32, 0, 0);
        for _ in 0..2400 {
            run(&mut world, 1);
            let state = train(&world, car);
            if state.gear != gear {
                shifts += 1;
                gear = state.gear;
            } else if state.gear == 2 {
                highest = highest.max(state.engine_rpm());
            }
        }
        println!("throttle {open}: second gear to {highest} rpm, {shifts} shifts, in {gear}");
        assert!(shifts <= 6, "each gear at most once: {shifts}");
        highest
    };
    let (gentle, half, full) = (top_rpm(0.25), top_rpm(0.5), top_rpm(1.0));
    assert!(gentle < half && half < full && (6_100.0..6_350.0).contains(&full));
    // Slowing down, it comes back down through the gears and idles at a stop.
    let (mut world, car) = drive(car(), 30.0);
    input(&mut world, car, |input| input.throttle = 0.3);
    run(&mut world, 60);
    let cruising = train(&world, car).gear;
    input(&mut world, car, |input| {
        input.throttle = 0.0;
        input.brake = 0.4;
    });
    let mut last = cruising;
    for _ in 0..600 {
        run(&mut world, 1);
        let gear = train(&world, car).gear;
        assert!(gear <= last, "{gear} after {last}");
        last = gear;
    }
    println!("from {cruising} to {last}");
    assert!(cruising > 2 && last == 1);
    assert!((train(&world, car).engine_rpm() - 850.0).abs() < 1.0);
    assert!(ahead(&world, car).abs() < 0.01);
    // In first with the brake off it stands: the clutch is open at idle.
    input(&mut world, car, |input| input.brake = 0.0);
    run(&mut world, 120);
    assert!(ahead(&world, car).abs() < 0.01);
}

#[test]
fn a_climb_does_not_make_an_automatic_hunt() {
    let mut most = 0;
    let (mut furthest, mut fastest_loss) = (0.0f64, 0.0f32);
    for degrees in [6.0f32, 10.0, 14.0] {
        for open in [0.4, 0.6, 1.0] {
            let desc = car();
            let y = height(&desc) as f32;
            let mut world = empty_world(desc);
            let tilt = Quat::from_axis_angle(Vec3::X, degrees.to_radians());
            let normal = tilt.rotate(Vec3::Y);
            // Slabs 100 m long, whose seams a fast chassis must not catch on (PHYS-57).
            for i in -3..12 {
                let at = tilt.rotate(-Vec3::Z) * (100.0 * i as f32) - normal;
                let half = Vec3::new(20.0, 1.0, 50.0);
                slab(&mut world, WorldPos::ORIGIN.offset(at), tilt, half);
            }
            let car = spawn_vehicle(
                &mut world,
                &VehicleSpawn {
                    rotation: tilt,
                    ..VehicleSpawn::at(CAR, WorldPos::ORIGIN.offset(normal * y))
                },
            )
            .unwrap();
            input(&mut world, car, |input| input.throttle = open);
            let (mut shifts, mut gear) = (0, 0);
            let mut speed = 0.0f32;
            for _ in 0..1200 {
                run(&mut world, 1);
                let now = train(&world, car).gear;
                shifts += i32::from(now != gear);
                gear = now;
                // No seam takes any speed.
                let v = ahead(&world, car);
                fastest_loss = fastest_loss.max(speed - v);
                speed = v;
            }
            let end = world.get::<WorldTransform>(car).unwrap().position;
            furthest = furthest.max(end.distance(WorldPos::ORIGIN));
            println!(
                "{degrees} degrees, throttle {open}: {shifts} shifts, gear {gear}, {} m/s",
                ahead(&world, car)
            );
            most = most.max(shifts);
        }
    }
    println!("the furthest climbed {furthest} m, at most {fastest_loss} m/s lost in a tick");
    assert!(fastest_loss < 0.5, "{fastest_loss} m/s lost in a tick");
    assert!(furthest > 400.0, "it crossed few seams: {furthest} m");
    assert!(most <= 6, "{most} shifts in 20 s of climbing");
}

/// The most speed the car loses in a tick on full throttle, over two slabs laid end to end that
/// climb by `degrees` with their seam at the origin, from `back` m before it.
fn lost_at_a_seam(desc: VehicleDesc, degrees: f32, speed: f32, back: f32, ticks: usize) -> f32 {
    let y = height(&desc) as f32;
    let mut world = empty_world(desc);
    let tilt = Quat::from_axis_angle(Vec3::X, degrees.to_radians());
    let (normal, ahead_of) = (tilt.rotate(Vec3::Y), tilt.rotate(-Vec3::Z));
    for side in [-50.0, 50.0] {
        let half = Vec3::new(20.0, 1.0, 50.0);
        let at = ahead_of * side - normal;
        slab(&mut world, WorldPos::ORIGIN.offset(at), tilt, half);
    }
    let car = spawn_vehicle(
        &mut world,
        &VehicleSpawn {
            rotation: tilt,
            velocity: Velocity {
                linear: ahead_of * speed,
                ..Velocity::default()
            },
            ..VehicleSpawn::at(CAR, WorldPos::ORIGIN.offset(normal * y - ahead_of * back))
        },
    )
    .unwrap();
    input(&mut world, car, |input| input.throttle = 1.0);
    let (mut now, mut most) = (speed, 0.0f32);
    for _ in 0..ticks {
        run(&mut world, 1);
        let next = ahead(&world, car);
        most = most.max(now - next);
        now = next;
    }
    let end = world.get::<WorldTransform>(car).unwrap().position;
    let past = end.relative_to(WorldPos::ORIGIN).dot(ahead_of);
    assert!(
        past > 2.0 || most > 0.5,
        "it did not reach the seam: {past}"
    );
    most
}

/// PHYS-57's gate on a whole car: level and up slopes to 20 degrees and down one, at 20 to 80 m/s,
/// with its box 0.28, 0.18 and 0.08 m over the road, from 60 starts spread over the way it goes in
/// a tick. The last starts are those that found the fault, 12 a centimetre apart.
#[test]
fn a_fast_chassis_passes_over_every_seam() {
    const TICKS: f32 = 16.0;
    let mut caught = 0;
    for degrees in [0.0f32, 6.0, 12.0, 20.0, -6.0] {
        for (speed, lower) in [
            (20.0f32, 0.2f32),
            (36.7, 0.0),
            (36.7, 0.2),
            (60.0, 0.1),
            (80.0, 0.0),
            (80.0, 0.1),
        ] {
            let mut worst = 0.0f32;
            for start in 0..60 {
                let mut desc = car();
                desc.chassis.half_extents_m[1] += lower;
                let back = speed / 60.0 * (TICKS + start as f32 / 60.0);
                let lost = lost_at_a_seam(desc, degrees, speed, back, TICKS as usize + 14);
                caught += u32::from(lost > 0.5);
                worst = worst.max(lost);
            }
            println!("{degrees} degrees, {speed} m/s, {lower} m lower: at most {worst} m/s a tick");
        }
    }
    for start in 0..12 {
        let back = 50.0 - 0.18 - 0.01 * start as f32;
        // The car the fault was found with: which start catches hangs on its weights.
        let mut desc = car();
        desc.chassis.com_offset[1] = -0.1;
        caught += u32::from(lost_at_a_seam(desc, 6.0, 36.7, back, 90) > 0.5);
    }
    assert_eq!(caught, 0);
}

#[test]
fn gears_are_asked_for_and_refused() {
    let gear_after = |desc: VehicleDesc, speed: f32, asks: &[GearRequest]| {
        let mut rig = Rig::new(desc, Some((-50.0, 50.0)), speed);
        for ask in asks {
            rig.step(&VehicleInput {
                gear_request: *ask,
                ..VehicleInput::default()
            });
            for _ in 0..15 {
                rig.step(&VehicleInput::default());
            }
        }
        rig.wheels.drivetrain().gear
    };
    use GearRequest::{Down, Set, Up};
    assert_eq!(gear_after(manual(), 0.0, &[]), 0, "a manual waits");
    assert_eq!(gear_after(manual(), 0.0, &[Up]), 1);
    assert_eq!(gear_after(manual(), 0.0, &[Down]), -1);
    assert_eq!(gear_after(manual(), 0.0, &[Down, Down]), -1);
    assert_eq!(gear_after(manual(), 0.0, &[Set(6), Up]), 6);
    assert_eq!(gear_after(manual(), 0.0, &[Set(400)]), 6);
    assert_eq!(gear_after(manual(), 0.0, &[Set(i32::MIN), Up, Up]), 1);
    // At 30 m/s first would turn the engine at 11,900 rpm, and reverse backwards.
    assert_eq!(gear_after(manual(), 30.0, &[Set(4), Set(1)]), 4);
    assert_eq!(gear_after(manual(), 30.0, &[Set(4), Set(-1)]), 4);
    assert_eq!(gear_after(manual(), 1.0, &[Set(1), Set(-1)]), -1);
    // The motorbike has no reverse.
    assert_eq!(gear_after(examples::motorbike().unwrap(), 0.0, &[Down]), 0);
    // An automatic leaves neutral with the throttle, in a gear that suits its speed.
    let mut rig = Rig::new(car(), Some((-50.0, 50.0)), 25.0);
    rig.step(&throttle(0.5));
    assert_eq!(rig.wheels.drivetrain().gear, 3);
}

#[test]
fn reverse_drives_backwards() {
    for desc in [car(), manual(), electric()] {
        let (mut world, car) = drive(desc, 0.0);
        run(&mut world, 30);
        shift(&mut world, car, GearRequest::Set(-1));
        input(&mut world, car, |input| input.throttle = 0.5);
        run(&mut world, 120);
        let state = train(&world, car);
        println!("{} m/s, {state:?}", ahead(&world, car));
        assert_eq!(state.gear, -1);
        assert!(ahead(&world, car) < -2.5 && state.engine_rad_s > 0.0);
    }
}

#[test]
fn a_closed_throttle_brakes_by_the_engine() {
    let desc = manual();
    let radius = desc.axles[1].wheel.radius_m;
    let speed = 5_000.0 * RAD_S_PER_RPM / ratio(&desc, 2) * radius;
    let slowed = |gear: i32| {
        let (mut world, car) = drive(desc.clone(), speed);
        shift(&mut world, car, GearRequest::Set(gear));
        run(&mut world, 60);
        let (from, rpm) = (ahead(&world, car), train(&world, car).engine_rpm());
        run(&mut world, 60);
        let rpm = 0.5 * (rpm + train(&world, car).engine_rpm());
        (from - ahead(&world, car), rpm)
    };
    let ((neutral, _), (second, rpm)) = (slowed(0), slowed(2));
    let engine = desc.engine.as_ref().unwrap();
    let ratio = ratio(&desc, 2);
    let turning = 4.0 * desc.axles[0].wheel.inertia + engine.inertia * ratio * ratio;
    let by_hand = (engine.engine_brake_nm * rpm / engine.redline_rpm * ratio / radius
        + 0.012 * desc.chassis.mass_kg * G)
        / (desc.chassis.mass_kg + turning / radius.powi(2));
    println!("neutral {neutral} m/s2, second {second} m/s2 at {rpm} rpm, by hand {by_hand}");
    assert!((second / by_hand - 1.0).abs() < 0.01);
    assert!(second > 2.0 * neutral);
}

#[test]
fn the_clutch_pedal_lets_go() {
    let (mut world, car) = drive(manual(), 10.0);
    shift(&mut world, car, GearRequest::Set(2));
    input(&mut world, car, |input| input.throttle = 1.0);
    run(&mut world, 60);
    assert!(train(&world, car).clutch_nm > 100.0);
    input(&mut world, car, |input| input.clutch = 1.0);
    run(&mut world, 60);
    let state = train(&world, car);
    assert_eq!(state.clutch_nm, 0.0);
    assert!(
        (state.engine_rpm() - 7_000.0).abs() < 1.0,
        "it races: {state:?}"
    );
    // Let in at the redline it slips at what it carries, and no wheel is thrown.
    input(&mut world, car, |input| input.clutch = 0.0);
    run(&mut world, 1);
    let most = 1.5 * 250.0;
    assert!(train(&world, car).clutch_nm <= most * 1.001);
    run(&mut world, 60);
    assert!(train(&world, car).clutch_nm > 100.0);
}

#[test]
fn an_electric_motor_pulls_from_standstill() {
    let (mut world, car) = drive(electric(), 0.0);
    run(&mut world, 30);
    assert_eq!(train(&world, car).engine_rad_s, 0.0, "it does not idle");
    input(&mut world, car, |input| input.throttle = 1.0);
    run(&mut world, 3);
    let early = train(&world, car);
    assert!(early.clutch_nm > 80.0, "{early:?}");
    run(&mut world, 1500);
    let state = train(&world, car);
    let wheels = spins(&world, car);
    println!("{} m/s, {} rpm", ahead(&world, car), state.engine_rpm());
    assert!(
        (state.engine_rpm() - 12_000.0).abs() < 1.0,
        "up to its redline"
    );
    assert!((0.5 * (wheels[2] + wheels[3]) * 9.0 / state.engine_rad_s - 1.0).abs() < 1e-3);
}

/// What a vehicle without a drivetrain does not have.
#[test]
fn a_cart_has_wheels_and_no_engine() {
    let mut rig = Rig::new(examples::gravity_cart().unwrap(), Some((-50.0, 50.0)), 5.0);
    for _ in 0..60 {
        rig.step(&throttle(1.0));
    }
    assert_eq!(*rig.wheels.drivetrain(), Drivetrain::default());
    // For a second in the air, where only its bearings slow it (VEH-22).
    let runs_down = rig.model.desc().axles[0].wheel.runs_down_rad_s2;
    let spin = rig.spin(0);
    assert!((spin - (5.0 / 0.15 - runs_down)).abs() < 0.01, "{spin}");
}

/// Launches on both fidelities, tyre models and substep counts come out alike.
#[test]
fn the_answer_does_not_hang_on_the_substeps() {
    let reached = |fidelity: Fidelity, tyres: TyreModelKind, substeps: u32| {
        let (mut world, car) = drive(car(), 0.0);
        world.get_mut::<Vehicle>(car).unwrap().fidelity = fidelity;
        let settings = world.resource_mut::<VehicleSettings>().unwrap();
        (settings.tyre_model, settings.substeps) = (tyres, substeps);
        input(&mut world, car, |input| input.throttle = 0.6);
        run(&mut world, 480);
        ahead(&world, car)
    };
    let fine = reached(Fidelity::Full, TyreModelKind::Brush, 16);
    for (fidelity, tyres, substeps) in [
        (Fidelity::Full, TyreModelKind::Brush, 4),
        (Fidelity::Full, TyreModelKind::Brush, 1),
        (Fidelity::Reduced, TyreModelKind::Brush, 4),
        (Fidelity::Full, TyreModelKind::MagicFormula, 4),
        (Fidelity::Reduced, TyreModelKind::MagicFormula, 4),
    ] {
        let speed = reached(fidelity, tyres, substeps);
        println!("{fidelity:?} {tyres:?} {substeps}: {speed} m/s, against {fine}");
        assert!((speed / fine - 1.0).abs() < 0.02);
    }
}

/// Random drivers, vehicles and motions: every number stays one, and no wheel passes what the
/// engine and the ground could turn it at.
#[test]
fn no_driver_makes_a_number_run_away() {
    let mut rng = Rng::stream(0x7665_6835, StreamId(1));
    let mut steps = 0;
    for round in 0..200 {
        let mut pick =
            |low: f32, high: f32| low + (high - low) * (rng.next_u32() as f32 / u32::MAX as f32);
        let mut desc = match round % 4 {
            0 => car(),
            1 => manual(),
            2 => electric(),
            _ => {
                let mut desc = manual();
                desc.axles[0].drive_share = 0.5;
                desc.axles[1].drive_share = 0.5;
                desc.differentials.push(DiffDesc {
                    location: DiffLocation::Centre,
                    kind: DiffKind::Locked,
                    ..DiffDesc::default()
                });
                desc
            }
        };
        desc.differentials[0].kind =
            [DiffKind::Open, DiffKind::LimitedSlip, DiffKind::Locked][round % 3];
        desc.engine.as_mut().unwrap().inertia = pick(0.005, 2.0);
        desc.gearbox.as_mut().unwrap().shift_time_s = pick(0.0, 0.5);
        for axle in &mut desc.axles {
            axle.wheel.inertia = pick(0.01, 20.0);
            axle.wheel.tyre.longitudinal_stiffness = pick(5_000.0, 400_000.0);
        }
        let least_ratio = desc
            .gearbox
            .as_ref()
            .map(|g| g.ratios.iter().fold(f32::MAX, |m, r| m.min(*r)) * g.final_drive)
            .unwrap();
        let redline = desc.engine.as_ref().unwrap().redline_rpm * RAD_S_PER_RPM;
        // Twice, for one side of a differential that turns while the other stands.
        let fastest = 2.0 * redline / least_ratio + 200.0;
        let ground = [None, Some((-50.0, 50.0)), Some((0.2, 50.0))][round / 4 % 3];
        let mut rig = Rig::new(desc, ground, 0.0);
        rig.fidelity = [Fidelity::Full, Fidelity::Reduced][round / 2 % 2];
        rig.substeps = [1, 4, 16][round / 7 % 3];
        rig.tyres = TyreModelKind::ALL[round / 5 % 2];
        for _ in 0..50 {
            let input = VehicleInput {
                throttle: pick(-0.2, 1.4),
                brake: pick(-1.0, 1.0),
                steer: pick(-1.0, 1.0),
                clutch: pick(-1.0, 1.0),
                handbrake: pick(0.0, 1.0) > 0.8,
                gear_request: match pick(0.0, 8.0) as u32 {
                    0 => GearRequest::Up,
                    1 => GearRequest::Down,
                    2 => GearRequest::Set(pick(-3.0, 9.0) as i32),
                    _ => GearRequest::None,
                },
                ..VehicleInput::default()
            };
            rig.chassis.linear = Vec3::new(pick(-10.0, 10.0), pick(-2.0, 2.0), pick(-60.0, 60.0));
            rig.chassis.angular = Vec3::new(0.0, pick(-2.0, 2.0), 0.0);
            let same = rig.wheels;
            rig.step(&input);
            let after = rig.wheels;
            rig.wheels = same;
            rig.step(&input);
            assert_eq!(after, rig.wheels, "pure");
            steps += 1;
            let state = after.drivetrain();
            assert!(state.engine_rad_s.is_finite() && state.clutch_nm.is_finite());
            assert!((0.0..=1.0).contains(&state.load), "{state:?}");
            for wheel in after.states() {
                let spin = wheel.spin_rad_s;
                assert!(
                    spin.is_finite() && spin.abs() < fastest,
                    "round {round}: {spin}"
                );
                assert!(wheel
                    .force_n
                    .iter()
                    .chain(&wheel.slip)
                    .all(|f| f.is_finite()));
            }
        }
    }
    println!("{steps} steps");
}

/// In gear with the throttle closed, a vehicle never gains energy: the engine keeps its idle and
/// gives nothing to the wheels.
#[test]
fn a_closed_throttle_gives_no_energy() {
    for speed in [0.0f32, 3.0, 8.0, 20.0, 35.0] {
        for gear in [-1, 1, 2, 4] {
            for desc in [car(), manual(), electric()] {
                let electric = desc.engine.as_ref().unwrap().electric;
                let inertia = desc.engine.as_ref().unwrap().inertia;
                let mass = desc.chassis.mass_kg;
                let (mut world, car) = drive(desc, speed);
                run(&mut world, 60);
                shift(&mut world, car, GearRequest::Set(gear));
                // Past the shift, in which the box speeds the engine up.
                run(&mut world, 20);
                let energy = |world: &World| {
                    let (v, train) = (ahead(world, car), train(world, car));
                    let spun: f32 = spins(world, car).iter().map(|s| 0.5 * s * s).sum();
                    0.5 * mass * v * v
                        + spun
                        + 0.5 * inertia * train.engine_rad_s * train.engine_rad_s
                };
                let start = energy(&world);
                let mut least = start;
                let mut gained = 0.0f32;
                for _ in 0..300 {
                    let mut shifting = train(&world, car).shift_left_s > 0.0;
                    run(&mut world, 1);
                    shifting |= train(&world, car).shift_left_s > 0.0;
                    let now = energy(&world);
                    if shifting {
                        least = now;
                        continue;
                    }
                    gained = gained.max(now - least);
                    least = least.min(now);
                }
                assert!(
                    gained <= 0.005 * start + 5.0,
                    "{speed} m/s in {gear}, electric {electric}: {gained} J of {start}"
                );
            }
        }
    }
}
