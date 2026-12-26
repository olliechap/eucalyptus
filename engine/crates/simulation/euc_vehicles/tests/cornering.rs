//! VEH-03: a rolling wheel corners as hard as its tyre model says, whatever its brake takes.

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, ShapeRef, Velocity,
    WorldTransform,
};
use euc_vehicles::{
    examples, spawn_vehicle, step_vehicle, AssistMask, ChassisKinematics, DamageEffects, Fidelity,
    SurfaceGripTable, TyreContext, TyreForces, TyreModelKind, TyreParams, VehicleInput,
    VehicleModel, VehicleModels, VehicleSettings, VehicleSpawn, VehicleStepContext, VehiclesPlugin,
    WheelState, Wheels,
};

const DT: f32 = 1.0 / 60.0;

/// Free, three brakes the tyres hold, and one that locks every wheel.
const BRAKES: [f32; 5] = [0.0, 0.1, 0.25, 0.4, 1.0];
/// How far the car goes, over a seam between slabs every [`SLAB_M`]: at 40 m/s the four seconds that
/// a brake just stronger than the tyre takes to lock it.
const DISTANCE_M: f32 = 160.0;
const SLAB_M: f32 = 5.0;

/// Level ground, its top at 0, in slabs laid side by side.
fn ground() -> World {
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    for i in -4..(DISTANCE_M / SLAB_M) as i32 + 4 {
        let entity = world.spawn();
        let position = WorldPos(DVec3::new(0.0, -1.0, -f64::from(SLAB_M) * f64::from(i)));
        world.insert(entity, WorldTransform::at(position)).unwrap();
        let half_extents = Vec3::new(50.0, 1.0, 0.5 * SLAB_M);
        world
            .insert(entity, Collider::new(ShapeRef::Box { half_extents }))
            .unwrap();
    }
    world.run_schedule();
    world
}

/// Every wheel of the example car once it has settled, with the car carried at one velocity
/// over level ground at a fixed height, pointing along −Z.
fn carried(
    world: &World,
    model: &VehicleModel,
    (tyres, fidelity): (TyreModelKind, Fidelity),
    speed_mps: f32,
    slip_angle: f32,
    brake: f32,
) -> Vec<WheelState> {
    let physics = world.resource::<PhysicsWorld>().unwrap();
    let query = physics.query();
    let surfaces = SurfaceGripTable::default();
    let ctx = VehicleStepContext {
        query: &query,
        filter: QueryFilter::default(),
        materials: &physics.desc().materials,
        surfaces: &surfaces,
        tyres,
        wetness: 0.0,
        substeps: 4,
        assists: AssistMask::NONE,
        damage: DamageEffects::default(),
        ground: None,
        water: None,
        dt: DT,
        tick_dt: DT,
    };
    let axle = &model.desc().axles[0];
    let height = axle.wheel.suspension.rest_length_m + axle.wheel.radius_m - axle.position[1];
    let velocity = Vec3::new(
        speed_mps * slip_angle.sin(),
        0.0,
        -speed_mps * slip_angle.cos(),
    );
    let start = WorldPos(DVec3::new(0.0, f64::from(height) - 0.08, 0.0));
    let mut wheels = Wheels::default();
    let ticks = ((DISTANCE_M / speed_mps / DT) as usize).min(300);
    for tick in 0..ticks {
        // Pressed over the first half: stamped on, a brake locks a wheel that it could not hold.
        let input = VehicleInput {
            brake: brake * (2.0 * tick as f32 / ticks as f32).min(1.0),
            ..VehicleInput::default()
        };
        let chassis = ChassisKinematics {
            position: start.offset(velocity * (tick as f32 * DT)),
            rotation: Quat::IDENTITY,
            linear: velocity,
            angular: Vec3::ZERO,
            body: None,
        };
        step_vehicle(&ctx, model, fidelity, &input, &chassis, &mut wheels);
    }
    assert_eq!(wheels.grounded(), 4);
    wheels.states().to_vec()
}

fn ask(tyres: TyreModelKind, tyre: &TyreParams, load_n: f32, ratio: f32, angle: f32) -> TyreForces {
    tyres.model().forces(
        tyre,
        &TyreContext {
            load_n,
            slip_ratio: ratio,
            slip_angle: angle,
            surface_grip: 1.0,
            camber: 0.0,
            speed_mps: 0.0,
        },
    )
}

/// By hand from the tyre model alone: a wheel slows until its tyre pushes back as hard as
/// `held_n`, what the brake holds its rim with. A tyre that never does locks it. `None` within
/// 5 % of the most the tyre pushes back with at this angle, where the wheel takes seconds to
/// settle and a newton decides whether it locks. The force along the wheel and across it.
fn by_hand(
    tyres: TyreModelKind,
    tyre: &TyreParams,
    load_n: f32,
    angle: f32,
    held_n: f32,
) -> Option<[f32; 2]> {
    let at = |step: usize| ask(tyres, tyre, load_n, -(step as f32) / 10_000.0, angle);
    let (mut most, mut settled) = (0.0f32, None);
    for step in 0..=10_000 {
        let forces = at(step);
        most = most.max(-forces.fx);
        if settled.is_none() && (-forces.fx >= held_n || step == 10_000) {
            settled = Some([forces.fx, forces.fy]);
        }
    }
    settled.filter(|_| (held_n / most - 1.0).abs() >= 0.05)
}

/// The review's finding 1: the steady force along the wheel and across it against the tyre model,
/// for free, partly braked and locked wheels, slipping either way.
#[test]
fn a_rolling_wheel_corners_as_its_tyre_says() {
    let world = ground();
    let mut desc = examples::car().unwrap();
    // Whatever the example is tuned to: with these no share in `BRAKES` holds a wheel close to
    // where it locks.
    (desc.axles[0].brake_torque_nm, desc.axles[1].brake_torque_nm) = (1900.0, 1000.0);
    let model = VehicleModel::new(desc).unwrap();
    let mut failed = Vec::new();
    for tyres in TyreModelKind::ALL {
        for fidelity in [Fidelity::Full, Fidelity::Reduced] {
            let (mut worst, mut compared) = (0.0f32, 0);
            for speed in [1.0, 2.0, 3.0, 4.0, 5.0, 8.0, 12.0, 20.0, 30.0, 40.0] {
                for degrees in [
                    -12.0f32, -7.0, -4.0, -2.0, -1.0, -0.5, 0.5, 1.0, 2.0, 4.0, 7.0, 12.0,
                ] {
                    for brake in BRAKES {
                        let angle = degrees.to_radians();
                        let kind = (tyres, fidelity);
                        let states = carried(&world, &model, kind, speed, angle, brake);
                        for (index, state) in states.iter().enumerate() {
                            let axle = &model.desc().axles[index / 2];
                            let tyre = &axle.wheel.tyre;
                            let held = brake * axle.brake_torque_nm / axle.wheel.radius_m
                                + tyre.rolling_resistance * state.load_n;
                            let Some(expected) = by_hand(tyres, tyre, state.load_n, angle, held)
                            else {
                                continue;
                            };
                            compared += 1;
                            let [along, across] =
                                [0, 1].map(|i| (state.force_n[i] - expected[i]).abs());
                            let off = along.max(across) / state.load_n;
                            worst = worst.max(off);
                            if off > 0.01 {
                                failed.push(format!(
                                    "{tyres:?} {fidelity:?} {speed} m/s, {degrees} degrees, \
                                     brake {brake}, wheel {index}: {:?} N, by hand {expected:?} \
                                     of {} N; slip {:?}",
                                    state.force_n, state.load_n, state.slip
                                ));
                            }
                        }
                    }
                }
            }
            println!(
                "{tyres:?} {fidelity:?}: {compared} wheels, off by at most {worst} of the load"
            );
            assert!(compared > 2200, "of 2400: {compared}");
        }
    }
    assert!(
        failed.is_empty(),
        "{}:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// Through the schedule, on a steady circle, with Reduced's steps two ticks long: every tyre pushes
/// as its model says for the load and the slip it has.
#[test]
fn a_car_on_a_circle_corners_as_its_tyres_say() {
    const CAR: AssetId = AssetId(1);
    let mut turns = Vec::new();
    for fidelity in [Fidelity::Full, Fidelity::Reduced] {
        for (tyres, steer) in TyreModelKind::ALL
            .into_iter()
            .flat_map(|tyres| [-0.1, 0.1].map(|steer| (tyres, steer)))
        {
            let mut world = ground();
            VehiclesPlugin.install(&mut world).unwrap();
            let floor = world.spawn();
            let place = WorldTransform::at(WorldPos(DVec3::new(0.0, -1.0, 2000.0)));
            world.insert(floor, place).unwrap();
            let shape = ShapeRef::cuboid(Vec3::new(300.0, 1.0, 300.0));
            world.insert(floor, Collider::new(shape)).unwrap();
            let settings = world.resource_mut::<VehicleSettings>().unwrap();
            settings.tyre_model = tyres;
            settings.assists = AssistMask::NONE;
            let model = VehicleModel::new(examples::car().unwrap()).unwrap();
            let models = world.resource_mut::<VehicleModels>().unwrap();
            models.insert(CAR, model.clone());
            let spawn = VehicleSpawn {
                fidelity,
                velocity: Velocity {
                    linear: Vec3::new(0.0, 0.0, -14.0),
                    angular: Vec3::ZERO,
                },
                ..VehicleSpawn::at(CAR, WorldPos(DVec3::new(0.0, 0.75, 2000.0)))
            };
            let car = spawn_vehicle(&mut world, &spawn).unwrap();
            let input = VehicleInput {
                steer,
                throttle: 0.1,
                ..VehicleInput::default()
            };
            world.insert(car, input).unwrap();
            let mut steps = 0;
            for tick in 0..300 {
                let before = *world.get::<Wheels>(car).unwrap_or(&Wheels::default());
                world.run_schedule();
                let stepped = *world.get::<Wheels>(car).unwrap() != before;
                steps += i32::from(tick >= 240 && stepped);
            }
            let wanted = if fidelity == Fidelity::Full { 60 } else { 30 };
            assert_eq!(steps, wanted, "{fidelity:?}");
            let wheels = world.get::<Wheels>(car).unwrap();
            let mut worst = 0.0f32;
            for (index, state) in wheels.states().iter().enumerate() {
                let tyre = &model.desc().axles[index / 2].wheel.tyre;
                let [ratio, tangent] = state.slip;
                let by_hand = ask(tyres, tyre, state.load_n, ratio, tangent.atan());
                let off = (state.force_n[0] - by_hand.fx)
                    .abs()
                    .max((state.force_n[1] - by_hand.fy).abs());
                worst = worst.max(off / state.load_n);
            }
            let turning = world.get::<Velocity>(car).unwrap();
            println!(
                "{fidelity:?} {tyres:?} {steer}: off by {worst} of the load, {} rad/s at {} m/s",
                turning.angular.y,
                turning.linear.length()
            );
            assert!(worst < 0.01, "{fidelity:?} {tyres:?} {steer}: {worst}");
            turns.push(turning.angular.y);
        }
    }
    // And it turns as fast at both.
    let (full, reduced) = turns.split_at(turns.len() / 2);
    for (full, reduced) in full.iter().zip(reduced) {
        assert!((reduced / full - 1.0).abs() < 0.02, "{reduced} of {full}");
    }
}
