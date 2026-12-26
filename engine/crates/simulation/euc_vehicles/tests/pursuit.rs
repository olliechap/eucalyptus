//! Pursuit: a chaser that is driven by `pursue` follows a vehicle and gets ahead of it (VEH-24).

mod support;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc,
    ShapeRef, SimJobs, SurfaceType, Velocity, WorldTransform,
};
use euc_vehicles::{
    capabilities, drive_towards, examples, pursue, spawn_vehicle, Body, Chaser, ChassisKinematics,
    DamageEffects, Fidelity, Pursuit, PursuitGoal, PursuitState, PursuitTuning, Quarry,
    SurfaceGripTable, TyreModelKind, Vehicle, VehicleCapabilities, VehicleDesc, VehicleInput,
    VehicleModel, VehicleModels, VehicleSettings, VehicleSpawn, VehicleTelemetry, VehiclesPlugin,
    WayPoint,
};
use support::DT;

const ICE: SurfaceType = SurfaceType(7);

/// Vehicles on 300 m by 2.4 km of level ground, all heading for -Z.
struct Chase {
    world: World,
    cars: Vec<(Entity, VehicleModel)>,
    able: VehicleCapabilities,
    state: PursuitState,
    tuning: PursuitTuning,
    goal: PursuitGoal,
    corridor: Vec<WayPoint>,
    neighbours: Vec<Body>,
    unseen_s: f32,
    known: Option<Body>,
    /// What stands for the quarry, if not the second car.
    ghost: Option<Body>,
    last: VehicleInput,
    /// The nearest the chaser came to the quarry, and the most it slid.
    nearest: f32,
    slid: f32,
}

fn pos(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

fn block(world: &mut World, middle: WorldPos, half: Vec3, turn: Quat, material: u16) {
    let entity = world.spawn();
    let at = WorldTransform {
        position: middle,
        rotation: turn,
    };
    world.insert(entity, at).unwrap();
    let collider = Collider {
        material: PhysicsMaterialId(material),
        ..Collider::new(ShapeRef::cuboid(half))
    };
    world.insert(entity, collider).unwrap();
}

/// Height of the origin over level ground.
fn stands(desc: &VehicleDesc) -> f32 {
    let axle = &desc.axles[0];
    let load = desc.chassis.mass_kg * 9.81 / desc.wheel_count() as f32;
    let suspension = &axle.wheel.suspension;
    suspension.rest_length_m + axle.wheel.radius_m
        - axle.position[1]
        - load / suspension.spring_n_per_m
}

impl Chase {
    /// The chaser `behind` metres behind the quarry from middle to middle, on ground that turns to
    /// ice `ice_m` ahead.
    fn new(
        chaser: (&VehicleDesc, f32),
        quarry: (&VehicleDesc, f32),
        behind: f32,
        tyres: TyreModelKind,
        ice_m: f32,
    ) -> Self {
        Self::on(chaser, quarry, behind, tyres, ice_m, false)
    }

    /// The same, on waves 0.2 m high if it `rolls`.
    fn on(
        chaser: (&VehicleDesc, f32),
        quarry: (&VehicleDesc, f32),
        behind: f32,
        tyres: TyreModelKind,
        ice_m: f32,
        rolls: bool,
    ) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(SimJobs::new(0));
        let mut desc = PhysicsWorldDesc::default();
        let ice = PhysicsMaterial {
            name: "ice".to_string(),
            surface: ICE,
            ..PhysicsMaterial::default()
        };
        assert_eq!(desc.materials.add(ice), Ok(PhysicsMaterialId(1)));
        PhysicsPlugin::new(desc).install(&mut world).unwrap();
        VehiclesPlugin.install(&mut world).unwrap();
        let ice = "(surfaces: [(surface: 7, grip: 0.2)])";
        world.insert_resource(SurfaceGripTable::from_ron(ice).unwrap());
        world.resource_mut::<VehicleSettings>().unwrap().tyre_model = tyres;
        for k in -3..24 {
            for side in -1..=1 {
                let middle = 100.0 * k as f32;
                if rolls {
                    let (x, z) = (100.0 * side as f32, -middle);
                    let entity = world.spawn();
                    let at = WorldTransform::at(pos(x, 0.0, z));
                    world.insert(entity, at).unwrap();
                    let shape = support::rolling((x, z));
                    world.insert(entity, Collider::new(shape)).unwrap();
                    continue;
                }
                let half = Vec3::new(50.0, 1.0, 50.0);
                let on_ice = u16::from(middle - 50.0 >= ice_m);
                let at = pos(100.0 * side as f32, -1.0, -middle);
                block(&mut world, at, half, Quat::IDENTITY, on_ice);
            }
        }
        let mut cars = Vec::new();
        for (id, (desc, speed), z) in [(1, chaser, behind), (2, quarry, 0.0)] {
            let model = VehicleModel::new(desc.clone()).unwrap();
            let models = world.resource_mut::<VehicleModels>().unwrap();
            models.insert(AssetId(id), model.clone());
            let spawn = VehicleSpawn {
                velocity: Velocity {
                    linear: Vec3::new(0.0, 0.0, -speed),
                    angular: Vec3::ZERO,
                },
                ..VehicleSpawn::at(
                    AssetId(id),
                    pos(0.0, stands(desc) + if rolls { 0.2 } else { 0.0 }, z),
                )
            };
            cars.push((spawn_vehicle(&mut world, &spawn).unwrap(), model));
        }
        let grip = if ice_m < 0.0 { 0.2 } else { 1.0 };
        let able = capabilities(&cars[0].1, &DamageEffects::default(), grip);
        Self {
            world,
            cars,
            able,
            state: PursuitState::default(),
            tuning: PursuitTuning::default(),
            goal: PursuitGoal::Follow,
            corridor: Vec::new(),
            neighbours: Vec::new(),
            unseen_s: 0.0,
            known: None,
            ghost: None,
            last: VehicleInput::default(),
            nearest: f32::INFINITY,
            slid: 0.0,
        }
    }

    fn cars(speeds: [f32; 2], behind: f32, tyres: TyreModelKind) -> Self {
        let car = examples::car().unwrap();
        Self::new((&car, speeds[0]), (&car, speeds[1]), behind, tyres, 1e6)
    }

    fn body(&self, car: usize) -> Body {
        let (entity, model) = &self.cars[car];
        let physics = self.world.resource::<PhysicsWorld>().unwrap();
        let half_extents_m = model.desc().chassis.half_extents_m;
        let body = physics.body_of(*entity);
        let motion = match body {
            Some(body) => {
                let (position, rotation) = physics.body_pose(body).unwrap();
                let (linear, angular) = physics.body_velocity(body).unwrap();
                ChassisKinematics {
                    position,
                    rotation,
                    linear,
                    angular,
                    body: None,
                }
            }
            None => {
                let at = self.world.get::<WorldTransform>(*entity).unwrap();
                ChassisKinematics {
                    position: at.position,
                    rotation: at.rotation,
                    linear: Vec3::ZERO,
                    angular: Vec3::ZERO,
                    body: None,
                }
            }
        };
        Body {
            motion,
            half_extents_m,
        }
    }

    fn quarry(&self) -> Body {
        self.ghost.unwrap_or_else(|| self.body(1))
    }

    fn speed(&self, car: usize) -> f32 {
        self.body(car).motion.linear.length()
    }

    fn at(&self, car: usize) -> Vec3 {
        self.body(car).motion.position.relative_to(WorldPos::ORIGIN)
    }

    fn telemetry(&self, car: usize) -> VehicleTelemetry {
        let telemetry = self.world.get::<VehicleTelemetry>(self.cars[car].0);
        telemetry.copied().unwrap_or_default()
    }

    /// What the chaser's driver does now.
    fn drives(&mut self) -> VehicleInput {
        let seen = self.unseen_s == 0.0 || self.known.is_none();
        if seen {
            self.known = Some(self.quarry());
        }
        let telemetry = self.telemetry(0);
        let pursuit = Pursuit {
            chaser: Chaser {
                desc: self.cars[0].1.desc(),
                able: self.able,
                motion: self.body(0).motion,
                gear: telemetry.gear,
                shifting: telemetry.shifting,
            },
            quarry: Quarry {
                body: self.known.unwrap(),
                seen_s_ago: self.unseen_s,
            },
            goal: self.goal,
            corridor: &self.corridor,
            neighbours: &self.neighbours,
            tuning: &self.tuning,
        };
        pursue(&pursuit, &mut self.state, DT)
    }

    fn step(&mut self, quarry: VehicleInput) {
        *self.world.get_mut(self.cars[1].0).unwrap() = quarry;
        self.step_alone();
    }

    /// A tick in which only the chaser is driven.
    fn step_alone(&mut self) {
        let input = self.drives();
        self.last = input;
        *self.world.get_mut(self.cars[0].0).unwrap() = input;
        self.world.run_schedule();
        self.nearest = self.nearest.min(self.gap());
        let body = self.body(0).motion;
        assert!(self.at(0).y > -1.0, "it drove off the ground");
        let local = body.rotation.inverse().rotate(body.linear);
        if local.length() > 3.0 {
            self.slid = self.slid.max(local.x.atan2(-local.z).abs().to_degrees());
        }
    }

    /// Between the nearest ends of the two boxes, on the level.
    fn gap(&self) -> f32 {
        apart(&self.body(0), &self.quarry())
    }
}

fn corners(body: &Body) -> [[f32; 2]; 4] {
    let at = body.motion.position.relative_to(WorldPos::ORIGIN);
    let [x, _, z] = body.half_extents_m;
    [(x, z), (-x, z), (-x, -z), (x, -z)].map(|(x, z)| {
        let corner = at + body.motion.rotation.rotate(Vec3::new(x, 0.0, z));
        [corner.x, corner.z]
    })
}

/// Between two boxes on the level: 0 where they touch.
fn apart(a: &Body, b: &Body) -> f32 {
    let (a, b) = (corners(a), corners(b));
    let sides = |c: &[[f32; 2]; 4]| [0, 1, 2, 3].map(|k| (c[k], c[(k + 1) % 4]));
    let inside = |c: &[[f32; 2]; 4], p: [f32; 2]| {
        let turns =
            sides(c).map(|(u, v)| (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0]));
        turns.iter().all(|t| *t >= 0.0) || turns.iter().all(|t| *t <= 0.0)
    };
    if a.iter().any(|p| inside(&b, *p)) || b.iter().any(|p| inside(&a, *p)) {
        return 0.0;
    }
    let to_side = |p: [f32; 2], (u, v): ([f32; 2], [f32; 2])| {
        let way = [v[0] - u[0], v[1] - u[1]];
        let off = [p[0] - u[0], p[1] - u[1]];
        let on = (off[0] * way[0] + off[1] * way[1]) / (way[0] * way[0] + way[1] * way[1]);
        let on = on.clamp(0.0, 1.0);
        (off[0] - way[0] * on).hypot(off[1] - way[1] * on)
    };
    let mut least = f32::INFINITY;
    for (corners, others) in [(&a, &b), (&b, &a)] {
        for p in corners {
            for side in sides(others) {
                least = least.min(to_side(*p, side));
            }
        }
    }
    least
}

/// The quarry's driver: holds a speed, and a steer.
fn holds(chase: &Chase, speed: f32, steer: f32) -> VehicleInput {
    let off = speed - chase.speed(1);
    VehicleInput {
        throttle: (0.5 * off + 0.1).clamp(0.0, 1.0),
        brake: (-0.1 * (off + 1.0)).clamp(0.0, 0.3),
        steer,
        ..VehicleInput::default()
    }
}

/// A slalom, as hard at any speed as over 10 m or so at 20 m/s.
fn slalom(tick: usize, speed: f32) -> f32 {
    let most = (0.12 * (20.0 / speed) * (20.0 / speed)).min(0.4);
    most * (tick as f32 * DT * 1.2).sin()
}

fn asked(chase: &Chase) -> f32 {
    chase.tuning.gap_m + chase.tuning.gap_s * chase.speed(1)
}

fn lying(chase: &Chase) -> bool {
    let turn = chase.body(0).motion.rotation;
    chase.telemetry(0).fallen || turn.rotate(Vec3::Y).y < 0.3
}

/// Drives until the gap is within `off` of what is asked, then for `seconds` more in which it stays
/// there. How long it took, and how far off it was at most.
fn catches_up(
    chase: &mut Chase,
    speed: f32,
    within_s: f32,
    seconds: [f32; 2],
    off: f32,
) -> (f32, f32) {
    let mut took = f32::INFINITY;
    let (mut worst, mut settled) = (0.0f32, 0.0f32);
    let mut tick = 0;
    loop {
        let now = tick as f32 * DT;
        let since = now - took;
        if took == f32::INFINITY && (chase.gap() - asked(chase)).abs() <= off {
            took = now;
        }
        if since >= seconds[0] + seconds[1] || took == f32::INFINITY && now > 2.0 * within_s {
            break;
        }
        let steer = if since > seconds[0] {
            slalom(tick, speed)
        } else {
            0.0
        };
        let input = holds(chase, speed, steer);
        chase.step(input);
        assert!(!lying(chase), "it lies after {now} s");
        if took < f32::INFINITY {
            let off = (chase.gap() - asked(chase)).abs();
            worst = worst.max(off);
            if now - took > 4.0 {
                settled = settled.max(off);
            }
        }
        tick += 1;
    }
    println!("after 4 s {settled:.2} m off at most");
    (took, worst)
}

#[test]
fn follows_at_its_gap() {
    for tyres in TyreModelKind::ALL {
        for (from, within_s) in [(20.0, 10.0), (0.0, 20.0)] {
            let mut chase = Chase::cars([from, 20.0], 64.2, tyres);
            let (took, worst) = catches_up(&mut chase, 20.0, within_s, [10.0, 15.0], 3.0);
            println!("{tyres:?} from {from}: {took:.1} s, then {worst:.2} m off");
            assert!(took <= within_s && worst <= 3.0 && chase.nearest > 0.5);
        }
        let car = examples::car().unwrap();
        for rolls in [false, true] {
            let mut chase = Chase::on((&car, 20.0), (&car, 20.0), 64.2, tyres, 1e6, rolls);
            if !rolls {
                let entity = chase.cars[0].0;
                chase.world.get_mut::<Vehicle>(entity).unwrap().fidelity = Fidelity::Reduced;
            }
            let (took, worst) = catches_up(&mut chase, 20.0, 10.0, [10.0, 15.0], 5.0);
            println!("{tyres:?} rolling {rolls}: {took:.1} s, then {worst:.2} m off");
            assert!(took <= 10.0 && worst <= 5.0 && chase.nearest > 0.5);
        }
    }
}

fn others() -> [(VehicleDesc, f32); 6] {
    [
        (examples::hatchback().unwrap(), 15.0),
        (examples::sports_car().unwrap(), 15.0),
        (examples::suv().unwrap(), 15.0),
        (examples::truck().unwrap(), 25.0),
        (examples::motorbike().unwrap(), 15.0),
        (examples::bicycle().unwrap(), 40.0),
    ]
}

/// 0.6 of the top speed of the slower of a vehicle and the example car.
fn chased_at(desc: &VehicleDesc) -> f32 {
    let top = |desc: &VehicleDesc| {
        let model = VehicleModel::new(desc.clone()).unwrap();
        capabilities(&model, &DamageEffects::default(), 1.0).max_speed_mps
    };
    0.6 * top(desc).min(top(&examples::car().unwrap()))
}

#[test]
fn every_wheeled_example_follows() {
    let car = examples::car().unwrap();
    for (desc, within_s) in others() {
        let speed = chased_at(&desc);
        for tyres in TyreModelKind::ALL {
            let mut chase = Chase::new((&desc, speed), (&car, speed), 65.0, tyres, 1e6);
            let (took, worst) = catches_up(&mut chase, speed, within_s, [8.0, 12.0], 5.0);
            println!(
                "{} {tyres:?} at {speed:.1}: {took:.1} s, then {worst:.2} m off, slid {:.1}",
                desc.name, chase.slid
            );
            assert!(took <= within_s && worst <= 5.0 && chase.nearest > 0.5);
        }
    }
}

#[test]
fn stops_behind_a_quarry_that_brakes() {
    let car = examples::car().unwrap();
    let mut drives: Vec<_> = others()
        .into_iter()
        .map(|(desc, _)| (chased_at(&desc), desc))
        .collect();
    drives.push((30.0, car.clone()));
    drives.push((20.0, car.clone()));
    for (speed, desc) in drives {
        for tyres in TyreModelKind::ALL {
            let reach = desc.chassis.half_extents_m[2] + car.chassis.half_extents_m[2];
            let behind = reach + 5.0 + speed;
            let mut chase = Chase::new((&desc, speed), (&car, speed), behind, tyres, 1e6);
            for tick in 0..1200 {
                let input = if tick < 240 {
                    holds(&chase, speed, 0.0)
                } else {
                    VehicleInput {
                        brake: 1.0,
                        ..VehicleInput::default()
                    }
                };
                chase.step(input);
                assert!(!lying(&chase));
            }
            println!(
                "{} {tyres:?} from {speed:.1}: nearest {:.2}, stands at {:.2}",
                desc.name,
                chase.nearest,
                chase.gap()
            );
            assert!(chase.nearest > 0.05 && chase.speed(0) < 0.5);
        }
    }
}

#[test]
fn a_cart_without_an_engine_holds_its_line_and_brakes() {
    let (cart, car) = (examples::gravity_cart().unwrap(), examples::car().unwrap());
    let mut chase = Chase::new((&cart, 10.0), (&car, 0.0), 60.0, TyreModelKind::Brush, 1e6);
    for _ in 0..900 {
        chase.step(VehicleInput {
            brake: 1.0,
            ..VehicleInput::default()
        });
        assert!(chase.at(0).x.abs() < 0.3 && !lying(&chase));
        assert_eq!(chase.last, chase.last.sanitised());
    }
    assert!(chase.nearest > 0.5);
}

#[test]
fn its_hands_and_feet_are_steady() {
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([20.0, 20.0], 29.2, tyres);
        let (mut steer, mut jumps, mut feet) = (0.0f32, 0.0f32, 0);
        let (mut changed, mut worst) = (Vec::new(), 0);
        for tick in 0..1700 {
            // It wags its tail once first, there and back, so that there is something to come to rest
            // from.
            let wags = if tick < 314 { slalom(tick, 20.0) } else { 0.0 };
            let input = holds(&chase, 20.0, wags);
            chase.step(input);
            assert!(chase.last.throttle == 0.0 || chase.last.brake == 0.0);
            if tick < 434 {
                steer = chase.last.steer;
                continue;
            }
            jumps = jumps.max((chase.last.steer - steer).abs());
            steer = chase.last.steer;
            let now = i32::from(chase.last.throttle > 0.0) - i32::from(chase.last.brake > 0.0);
            if now != 0 && now != feet {
                if feet != 0 {
                    changed.push(tick);
                }
                feet = now;
            }
            worst = worst.max(changed.iter().filter(|t| **t + 60 > tick).count());
        }
        println!("{tyres:?}: steer {jumps:.4} a tick, {worst} changes in a second");
        assert!(jumps < 0.05 && worst <= 1);
    }
}

/// A straight way along -Z from 40 m behind the quarry.
fn straight(half_width_m: f32) -> Vec<WayPoint> {
    (0..25)
        .map(|k| WayPoint {
            at: pos(0.0, 0.0, 60.0 - 40.0 * k as f32),
            half_width_m,
        })
        .collect()
}

#[test]
fn gets_ahead_where_there_is_room() {
    for tyres in TyreModelKind::ALL {
        for (half, passes) in [(5.0, true), (2.0, false)] {
            let mut chase = Chase::cars([15.0, 15.0], 19.2, tyres);
            chase.goal = PursuitGoal::GetAhead;
            chase.corridor = straight(half);
            let (mut took, mut wide) = (f32::INFINITY, 0.0f32);
            for tick in 0..900 {
                let input = holds(&chase, 15.0, 0.0);
                chase.step(input);
                let ahead = chase.at(1).z - chase.at(0).z;
                let now = tick as f32 * DT;
                if ahead > 4.2 && took == f32::INFINITY {
                    took = now;
                }
                assert!(now < took || ahead > 4.2, "it falls back after {now} s");
                for corner in corners(&chase.body(0)) {
                    wide = wide.max(corner[0].abs());
                }
            }
            println!(
                "{tyres:?} {half}: {took:.1} s, nearest {:.2}, {wide:.2} from the middle, ends {:.1} ahead",
                chase.nearest,
                chase.at(1).z - chase.at(0).z
            );
            assert!(chase.nearest > 0.05 && wide < half);
            assert_eq!(took <= 8.0, passes);
            assert_eq!(took == f32::INFINITY, !passes);
        }
    }
}

/// A way 8 m wide that turns to the right by 90 degrees, 60 m ahead of the quarry's place, and its
/// walls. Round or as one corner.
fn bend(round: bool) -> (Vec<WayPoint>, Vec<Body>) {
    let mut middle = vec![[0.0, 100.0], [0.0, 60.0], [0.0, 0.0]];
    if round {
        for k in 0..=18 {
            let turned = (5.0 * k as f32).to_radians();
            middle.push([15.0 * (1.0 - turned.cos()), -45.0 - 15.0 * turned.sin()]);
        }
    } else {
        middle.push([0.0, -60.0]);
    }
    middle.extend([[60.0, -60.0], [140.0, -60.0]]);
    let mut walls = Vec::new();
    for side in [-1.0f32, 1.0] {
        // Where the lines at the way's edge meet.
        let edge: Vec<[f32; 2]> = (0..middle.len())
            .map(|k| {
                let way = |a: [f32; 2], b: [f32; 2]| {
                    let (x, z) = (b[0] - a[0], b[1] - a[1]);
                    [x / x.hypot(z), z / x.hypot(z)]
                };
                let into = way(middle[k.max(1) - 1], middle[k.max(1)]);
                let out = way(
                    middle[k.min(middle.len() - 2)],
                    middle[k.min(middle.len() - 2) + 1],
                );
                let normal = [-into[1] - out[1], into[0] + out[0]];
                let long = normal[0].hypot(normal[1]);
                let by = side * 4.0 / (0.5 * long * long);
                [middle[k][0] + normal[0] * by, middle[k][1] + normal[1] * by]
            })
            .collect();
        for pair in edge.windows(2) {
            let (x, z) = (pair[1][0] - pair[0][0], pair[1][1] - pair[0][1]);
            let turn = Quat::from_axis_angle(Vec3::Y, (-x).atan2(-z));
            let out = turn.rotate(Vec3::X) * (side * 0.1);
            let at = pos(
                0.5 * (pair[0][0] + pair[1][0]) + out.x,
                1.0,
                0.5 * (pair[0][1] + pair[1][1]) + out.z,
            );
            let motion = ChassisKinematics {
                position: at,
                rotation: turn,
                linear: Vec3::ZERO,
                angular: Vec3::ZERO,
                body: None,
            };
            walls.push(Body {
                motion,
                half_extents_m: [0.1, 1.0, 0.5 * x.hypot(z)],
            });
        }
    }
    let points = middle
        .iter()
        .map(|[x, z]| WayPoint {
            at: pos(*x, 0.0, *z),
            half_width_m: 4.0,
        })
        .collect();
    (points, walls)
}

#[test]
fn takes_a_bend_between_walls() {
    for tyres in TyreModelKind::ALL {
        for round in [true, false] {
            let mut chase = Chase::cars([20.0, 0.0], 60.0, tyres);
            let (points, walls) = bend(round);
            for wall in &walls {
                let [x, y, z] = wall.half_extents_m;
                let half = Vec3::new(x, y, z);
                let motion = &wall.motion;
                block(&mut chase.world, motion.position, half, motion.rotation, 0);
            }
            chase.corridor = points;
            // The second car is out of the way; the quarry goes on ahead round the bend.
            let entity = chase.cars[1].0;
            chase.world.despawn(entity).unwrap();
            let mut quarry = chase.body(0);
            quarry.motion.rotation = Quat::from_axis_angle(Vec3::Y, -std::f32::consts::FRAC_PI_2);
            quarry.motion.linear = Vec3::X * 20.0;
            quarry.motion.position = pos(-30.0, 0.6, -60.0);
            let (mut near, mut slowest, mut out) = (f32::INFINITY, f32::INFINITY, f32::INFINITY);
            for tick in 0..1200 {
                let along = (30.0 + 20.0 * tick as f32 * DT).min(130.0);
                quarry.motion.position = pos(along, 0.6, -60.0);
                chase.ghost = Some(quarry);
                chase.step_alone();
                let at = chase.at(0);
                near = walls
                    .iter()
                    .fold(near, |near, wall| near.min(apart(&chase.body(0), wall)));
                if at.x > 25.0 {
                    out = tick as f32 * DT;
                    break;
                }
                slowest = slowest.min(chase.speed(0));
            }
            println!(
                "{tyres:?} round {round}: {near:.2} m from a wall, {slowest:.1} m/s, {out:.1} s"
            );
            assert!(near > 0.0 && out < 20.0);
            assert!(!round || slowest >= 9.0);
        }
    }
}

#[test]
fn turns_after_a_quarry_that_passes_the_other_way() {
    let car = examples::car().unwrap();
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([15.0, 0.0], 60.0, tyres);
        let mut quarry = chase.body(1);
        quarry.motion.rotation = Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI);
        quarry.motion.linear = Vec3::Z * 15.0;
        quarry.half_extents_m = car.chassis.half_extents_m;
        let entity = chase.cars[1].0;
        chase.world.despawn(entity).unwrap();
        let mut took = f32::INFINITY;
        for tick in 0..720 {
            quarry.motion.position = pos(5.0, 0.6, 40.0 + 15.0 * tick as f32 * DT);
            chase.ghost = Some(quarry);
            chase.step_alone();
            let to = chase.body(0).motion.linear;
            let off = to.x.atan2(to.z).abs().to_degrees();
            // From when they are side by side.
            let since = tick as f32 * DT - 20.0 / 30.0;
            if off < 20.0 && to.z > 1.0 && took == f32::INFINITY {
                took = since;
            }
        }
        println!("{tyres:?}: {took:.1} s, slid {:.1}", chase.slid);
        assert!(took <= 8.0);
    }
}

#[test]
fn never_drives_into_one_that_stands_or_backs() {
    let still = VehicleInput {
        brake: 1.0,
        ..VehicleInput::default()
    };
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([15.0, 0.0], 60.0, tyres);
        for _ in 0..1200 {
            chase.step(still);
        }
        println!(
            "{tyres:?}: stands at {:.2}, nearest {:.2}",
            chase.gap(),
            chase.nearest
        );
        assert!((chase.gap() - 5.0).abs() < 1.0 && chase.speed(0) < 0.1);
        // It backs at 3 m/s, and the chaser waits where it is.
        let mut quarry = chase.body(1);
        let entity = chase.cars[1].0;
        chase.world.despawn(entity).unwrap();
        quarry.motion.linear = Vec3::Z * 3.0;
        while chase.gap() > 0.1 {
            quarry.motion.position = quarry.motion.position.offset(Vec3::Z * (3.0 * DT));
            chase.ghost = Some(quarry);
            chase.step_alone();
            assert!(chase.speed(0) < 0.1 && chase.last.throttle == 0.0);
        }
    }
}

#[test]
fn goes_on_after_one_it_does_not_see() {
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([15.0, 15.0], 24.2, tyres);
        let mut back = f32::INFINITY;
        for tick in 0..1500 {
            // Unseen from 6 s to 7 s, in a bend.
            chase.unseen_s = match tick {
                360..420 => (tick - 359) as f32 * DT,
                _ => 0.0,
            };
            let steer = if tick > 240 { 0.12 } else { 0.0 };
            let input = holds(&chase, 15.0, steer);
            chase.step(input);
            let off = (chase.gap() - asked(&chase)).abs();
            if tick >= 420 {
                back = if off > 3.0 {
                    f32::INFINITY
                } else {
                    back.min((tick - 420) as f32 * DT)
                };
            }
            assert!(!chase.state.has_lost());
        }
        println!(
            "{tyres:?}: back after {back:.1} s, nearest {:.2}",
            chase.nearest
        );
        assert!(back <= 5.0 && chase.nearest > 0.5);

        // Never seen again: on a straight it was 3 s further on.
        let mut chase = Chase::cars([15.0, 15.0], 24.2, tyres);
        let mut ends = Vec3::ZERO;
        for tick in 0..1500 {
            if tick >= 120 {
                chase.unseen_s = (tick - 119) as f32 * DT;
            } else {
                ends = chase.at(1) + chase.body(1).motion.linear * 3.0;
            }
            // It turned off to the side where nobody saw it.
            let steer = if tick > 130 { 0.4 } else { 0.0 };
            let input = holds(&chase, 15.0, steer);
            chase.step(input);
        }
        let off = (chase.at(0) - ends).length();
        println!(
            "{tyres:?}: stands {off:.2} m off, at {:.2} m/s",
            chase.speed(0)
        );
        assert!(chase.state.has_lost() && off <= 3.0 && chase.speed(0) < 0.1);
    }
}

#[test]
fn gets_away_from_a_wall() {
    let still = VehicleInput {
        brake: 1.0,
        ..VehicleInput::default()
    };
    let (car, bike) = (examples::car().unwrap(), examples::motorbike().unwrap());
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::new((&car, 0.0), (&car, 0.0), -40.0, tyres, 1e6);
        let nose = -40.0 - 2.1;
        let wall = pos(0.0, 1.0, nose - 0.6);
        block(
            &mut chase.world,
            wall,
            Vec3::new(10.0, 1.0, 0.5),
            Quat::IDENTITY,
            0,
        );
        let mut away = f32::INFINITY;
        for tick in 0..900 {
            chase.step(still);
            let gear = chase.telemetry(0).gear;
            let body = chase.body(0).motion;
            let ahead = body.linear.dot(body.rotation.rotate(-Vec3::Z));
            if ahead > 2.0 && gear > 0 && away == f32::INFINITY {
                away = tick as f32 * DT;
            }
        }
        println!(
            "{tyres:?}: under way after {away:.1} s, ends {:.1} m off",
            chase.gap()
        );
        assert!(away <= 6.0 && chase.gap() < 8.0);

        // One without a reverse gear waits, and says so.
        let mut chase = Chase::new((&bike, 0.0), (&car, 0.0), -40.0, tyres, 1e6);
        let reach = bike.chassis.half_extents_m[2].max(1.1);
        let wall = pos(0.0, 1.0, -40.0 - reach - 0.6);
        block(
            &mut chase.world,
            wall,
            Vec3::new(10.0, 1.0, 0.5),
            Quat::IDENTITY,
            0,
        );
        for _ in 0..360 {
            chase.step(still);
        }
        println!(
            "{tyres:?}: the motorbike is stuck: {}",
            chase.state.is_stuck()
        );
        assert!(chase.state.is_stuck());
    }
}

#[test]
fn does_not_spin_on_ice() {
    let car = examples::car().unwrap();
    for tyres in TyreModelKind::ALL {
        // All of it ice, and then from the dry onto it, which the chaser finds out late.
        for ice_m in [-1e6, 100.0] {
            let start = if ice_m < 0.0 { 10.0 } else { 20.0 };
            let behind = 4.2 + 5.0 + start;
            let mut chase = Chase::new((&car, start), (&car, start), behind, tyres, ice_m);
            let slippery = capabilities(&chase.cars[0].1, &DamageEffects::default(), 0.2);
            let mut on_ice = 0;
            for tick in 0..1800 {
                on_ice += i32::from(-chase.at(0).z > ice_m);
                if on_ice > 30 {
                    chase.able = slippery;
                }
                let steer = if tick > 300 {
                    0.5 * slalom(tick, 20.0)
                } else {
                    0.0
                };
                let input = holds(&chase, 10.0, steer);
                chase.step(input);
            }
            println!(
                "{tyres:?} ice from {ice_m}: slid {:.1}, nearest {:.2}, gap {:.1}",
                chase.slid,
                chase.nearest,
                chase.gap()
            );
            assert!(chase.slid < 15.0 && chase.nearest > 0.05);
        }
    }
}

#[test]
fn drives_round_what_stands_in_the_way() {
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([15.0, 15.0], 24.2, tyres);
        let mut wreck = chase.body(0);
        wreck.motion.linear = Vec3::ZERO;
        wreck.motion.position = pos(0.3, 0.6, -80.0);
        chase.neighbours = vec![wreck];
        let mut near = f32::INFINITY;
        for tick in 0..1200 {
            // The quarry goes round it too.
            let steer = 0.15
                * (f32::from(u8::from((120..180).contains(&tick)))
                    - f32::from(u8::from((180..240).contains(&tick))));
            let input = holds(&chase, 15.0, steer);
            chase.step(input);
            near = near.min(apart(&chase.body(0), &wreck));
        }
        println!(
            "{tyres:?}: {near:.2} m from it, gap {:.1} of {:.1}",
            chase.gap(),
            asked(&chase)
        );
        assert!(near > 0.1 && (chase.gap() - asked(&chase)).abs() < 3.0);
    }
}

fn moving(at: WorldPos, speed: f32) -> ChassisKinematics {
    ChassisKinematics {
        position: at,
        rotation: Quat::from_axis_angle(Vec3::Y, 0.2),
        linear: Vec3::new(-0.2 * speed, 0.0, -0.98 * speed),
        angular: Vec3::new(0.0, 0.1, 0.0),
        body: None,
    }
}

/// One call, everything moved by `by`, changed as `change` says.
fn asks(by: Vec3, state: &mut PursuitState, change: impl FnOnce(&mut Pursuit<'_>)) -> VehicleInput {
    let model = VehicleModel::new(examples::car().unwrap()).unwrap();
    let half_extents_m = model.desc().chassis.half_extents_m;
    let place = |x: f32, z: f32| pos(x, 0.6, z).offset(by);
    let tuning = PursuitTuning::default();
    let corridor = [100.0, 40.0, -30.0, -90.0].map(|z| WayPoint {
        at: place(-0.05 * z, z),
        half_width_m: 5.0,
    });
    let neighbours = [Body {
        motion: moving(place(1.0, -18.0), 8.0),
        half_extents_m,
    }];
    let mut pursuit = Pursuit {
        chaser: Chaser {
            desc: model.desc(),
            able: capabilities(&model, &DamageEffects::default(), 1.0),
            motion: moving(place(0.0, 0.0), 18.0),
            gear: 3,
            shifting: false,
        },
        quarry: Quarry {
            body: Body {
                motion: moving(place(2.0, -40.0), 15.0),
                half_extents_m,
            },
            seen_s_ago: 0.3,
        },
        goal: PursuitGoal::Follow,
        corridor: &corridor,
        neighbours: &neighbours,
        tuning: &tuning,
    };
    change(&mut pursuit);
    pursue(&pursuit, state, DT)
}

#[test]
fn is_the_same_far_from_the_origin_and_under_a_bridge() {
    for goal in [PursuitGoal::Follow, PursuitGoal::GetAhead] {
        let near = asks(Vec3::ZERO, &mut PursuitState::default(), |p| p.goal = goal);
        let by = Vec3::new(150_000.0, 0.0, -150_000.0);
        let far = asks(by, &mut PursuitState::default(), |p| p.goal = goal);
        let off = [
            near.steer - far.steer,
            near.throttle - far.throttle,
            near.brake - far.brake,
        ];
        println!("{near:?}\n{off:?}");
        assert!(off.iter().all(|off| off.abs() < 1e-3));
    }
    let alone = asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
        p.neighbours = &[]
    });
    let under = asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
        let mut over = p.neighbours[0];
        over.motion.position = over.motion.position.offset(Vec3::Y * 6.0);
        p.neighbours = Box::leak(Box::new([over]));
    });
    let beside = asks(Vec3::ZERO, &mut PursuitState::default(), |_| ());
    assert_eq!(alone, under);
    assert_ne!(alone, beside);
}

const EXTREMES: [f32; 8] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::MAX,
    f32::MIN,
    f32::MIN_POSITIVE,
    0.0,
    -1.0,
];

#[test]
fn takes_any_number() {
    type Change = fn(&mut Pursuit<'_>, f32);
    let changes: [Change; 21] = [
        |p, v| p.chaser.able.max_accel_mps2 = v,
        |p, v| p.chaser.able.max_decel_mps2 = v,
        |p, v| p.chaser.able.max_lateral_g = v,
        |p, v| p.chaser.able.min_turn_radius_m = Some(v),
        |p, v| p.chaser.able.max_speed_mps = v,
        |p, v| p.quarry.seen_s_ago = v,
        |p, v| p.quarry.body.motion.linear.x = v,
        |p, v| p.quarry.body.motion.angular.y = v,
        |p, v| p.quarry.body.motion.position.0.z = f64::from(v),
        |p, v| p.quarry.body.motion.rotation.y = v,
        |p, v| p.quarry.body.half_extents_m = [v; 3],
        |p, v| p.chaser.motion.linear.z = v,
        |p, v| p.chaser.motion.angular.y = v,
        |p, v| p.chaser.motion.position.0.x = f64::from(v),
        |p, v| p.chaser.motion.rotation.w = v,
        |p, v| {
            let mut body = p.neighbours[0];
            body.motion.position.0.z = f64::from(v);
            p.neighbours = Box::leak(Box::new([body]));
        },
        |p, v| {
            let mut body = p.neighbours[0];
            body.motion.linear.z = v;
            body.half_extents_m[0] = v;
            p.neighbours = Box::leak(Box::new([body]));
        },
        |p, v| {
            let mut points = p.corridor.to_vec();
            points[2].at.0.x = f64::from(v);
            p.corridor = points.leak();
        },
        |p, v| {
            let mut points = p.corridor.to_vec();
            points[1].half_width_m = v;
            p.corridor = points.leak();
        },
        |p, v| {
            p.tuning = Box::leak(Box::new(PursuitTuning {
                gap_m: v,
                side_gap_m: v,
                look_s: v,
                stuck_mps: v,
                back_out_s: v,
                ..PursuitTuning::default()
            }));
        },
        |p, v| {
            p.tuning = Box::leak(Box::new(PursuitTuning {
                gap_s: v,
                share_of_grip: v,
                forgets_s: v,
                stuck_s: v,
                ..PursuitTuning::default()
            }));
        },
    ];
    for goal in [PursuitGoal::Follow, PursuitGoal::GetAhead] {
        let mut state = PursuitState::default();
        asks(Vec3::ZERO, &mut state, |p| p.goal = goal);
        let good = asks(Vec3::ZERO, &mut state.clone(), |p| p.goal = goal);
        for (k, change) in changes.iter().enumerate() {
            for value in EXTREMES {
                let mut now = state;
                let input = asks(Vec3::ZERO, &mut now, |p| {
                    p.goal = goal;
                    change(p, value);
                });
                assert_eq!(input, input.sanitised(), "{k} with {value}");
                if value.is_nan() {
                    if (11..15).contains(&k) {
                        assert!(input.brake == 1.0 && input.steer == 0.0, "{k}: {input:?}");
                    }
                    let after = asks(Vec3::ZERO, &mut now, |p| p.goal = goal);
                    assert_eq!(after, good, "{k} is remembered");
                }
                let mut state = state;
                for dt in EXTREMES {
                    let model = VehicleModel::new(examples::motorbike().unwrap()).unwrap();
                    let chaser = Chaser {
                        desc: model.desc(),
                        able: VehicleCapabilities {
                            max_lateral_g: value,
                            ..VehicleCapabilities::default()
                        },
                        motion: moving(WorldPos::ORIGIN, 10.0),
                        gear: value as i8,
                        shifting: false,
                    };
                    let tuning = PursuitTuning::default();
                    let point = pos(value, 0.0, -30.0);
                    let input = drive_towards(&chaser, point, dt, &tuning);
                    assert_eq!(input, input.sanitised());
                    let _ = &mut state;
                }
            }
        }
    }
}

#[test]
fn is_the_same_twice_and_from_a_saved_state() {
    let run = |saves: bool| {
        let mut chase = Chase::cars([10.0, 15.0], 30.0, TyreModelKind::Brush);
        chase.goal = PursuitGoal::GetAhead;
        let mut inputs = Vec::new();
        for tick in 0..600 {
            if saves && tick % 50 == 0 {
                let saved = serde_json::to_string(&chase.state).unwrap();
                chase.state = serde_json::from_str(&saved).unwrap();
            }
            let input = holds(&chase, 15.0, slalom(tick, 15.0));
            chase.step(input);
            let VehicleInput {
                steer,
                throttle,
                brake,
                ..
            } = chase.last;
            inputs.push([steer, throttle, brake].map(f32::to_bits));
        }
        inputs
    };
    let once = run(false);
    assert!(once == run(false) && once == run(true));
}

/// `drive_towards` alone: round four corners of a square, at the speed asked for.
#[test]
fn drives_to_a_place() {
    let bike = examples::motorbike().unwrap();
    for desc in [examples::car().unwrap(), bike] {
        let mut chase = Chase::new((&desc, 0.0), (&desc, 0.0), 0.0, TyreModelKind::Brush, 1e6);
        let entity = chase.cars[1].0;
        chase.world.despawn(entity).unwrap();
        let mut places = [(0.0, -80.0), (80.0, -80.0), (80.0, 0.0), (0.0, 0.0)]
            .into_iter()
            .map(|(x, z)| pos(x, 0.6, z));
        let mut to = places.next().unwrap();
        let mut fastest = 0.0f32;
        for tick in 0.. {
            let telemetry = chase.telemetry(0);
            let motion = chase.body(0).motion;
            let left = to.relative_to(motion.position);
            if left.x.hypot(left.z) < 6.0 {
                let Some(next) = places.next() else {
                    println!("{}: {:.1} s, {fastest:.1} m/s", desc.name, tick as f32 * DT);
                    break;
                };
                to = next;
            }
            let chaser = Chaser {
                desc: &desc,
                able: chase.able,
                motion,
                gear: telemetry.gear,
                shifting: telemetry.shifting,
            };
            let input = drive_towards(&chaser, to, 12.0, &chase.tuning);
            *chase.world.get_mut(chase.cars[0].0).unwrap() = input;
            chase.world.run_schedule();
            fastest = fastest.max(chase.speed(0));
            assert!(tick < 3600 && !lying(&chase));
        }
        assert!((11.0..13.0).contains(&fastest));
    }
}
