//! A chaser and a quarry on level ground, for the tests of `pursue`.
#![allow(dead_code)]

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{
    Collider, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc,
    ShapeRef, SimJobs, SurfaceType, Velocity, WorldTransform,
};
use euc_vehicles::{
    capabilities, examples, pursue, spawn_vehicle, Body, Chaser, ChassisKinematics, DamageEffects,
    Neighbour, Pursuit, PursuitGoal, PursuitState, PursuitTuning, Quarry, SurfaceGripTable,
    TyreModelKind, VehicleCapabilities, VehicleDesc, VehicleInput, VehicleModel, VehicleModels,
    VehicleSettings, VehicleSpawn, VehicleTelemetry, VehiclesPlugin, WayPoint,
};

use super::support::{self, DT};

pub const ICE: SurfaceType = SurfaceType(7);

/// Vehicles on 300 m by 2.4 km of level ground, all heading for -Z.
pub struct Chase {
    pub world: World,
    pub cars: Vec<(Entity, VehicleModel)>,
    pub able: VehicleCapabilities,
    pub state: PursuitState,
    pub tuning: PursuitTuning,
    pub goal: PursuitGoal,
    pub corridor: Vec<WayPoint>,
    pub neighbours: Vec<Body>,
    pub unseen_s: f32,
    pub known: Option<Body>,
    /// What stands for the quarry, if not the second car.
    pub ghost: Option<Body>,
    pub last: VehicleInput,
    /// The nearest the chaser came to the quarry, and the most it slid.
    pub nearest: f32,
    pub slid: f32,
}

pub fn pos(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

pub fn block(world: &mut World, middle: WorldPos, half: Vec3, turn: Quat, material: u16) {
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
pub fn stands(desc: &VehicleDesc) -> f32 {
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
    pub fn new(
        chaser: (&VehicleDesc, f32),
        quarry: (&VehicleDesc, f32),
        behind: f32,
        tyres: TyreModelKind,
        ice_m: f32,
    ) -> Self {
        Self::on(chaser, quarry, behind, tyres, ice_m, false)
    }

    /// The same, on waves 0.2 m high if it `rolls`.
    pub fn on(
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

    pub fn cars(speeds: [f32; 2], behind: f32, tyres: TyreModelKind) -> Self {
        let car = examples::car().unwrap();
        Self::new((&car, speeds[0]), (&car, speeds[1]), behind, tyres, 1e6)
    }

    pub fn body(&self, car: usize) -> Body {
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

    pub fn quarry(&self) -> Body {
        self.ghost.unwrap_or_else(|| self.body(1))
    }

    pub fn speed(&self, car: usize) -> f32 {
        self.body(car).motion.linear.length()
    }

    pub fn at(&self, car: usize) -> Vec3 {
        self.body(car).motion.position.relative_to(WorldPos::ORIGIN)
    }

    pub fn telemetry(&self, car: usize) -> VehicleTelemetry {
        let telemetry = self.world.get::<VehicleTelemetry>(self.cars[car].0);
        telemetry.copied().unwrap_or_default()
    }

    /// What the chaser's driver does now.
    pub fn drives(&mut self) -> VehicleInput {
        let seen = self.unseen_s == 0.0 || self.known.is_none();
        if seen {
            self.known = Some(self.quarry());
        }
        let mut state = self.state;
        let input = self.driver_of(0, self.able, &self.neighbours, &mut state);
        self.state = state;
        input
    }

    /// What the driver of any of the cars does, for one that knows of the quarry what the chaser does.
    pub fn driver_of(
        &self,
        car: usize,
        able: VehicleCapabilities,
        neighbours: &[Body],
        state: &mut PursuitState,
    ) -> VehicleInput {
        let neighbours: Vec<Neighbour> = neighbours.iter().map(|b| (*b).into()).collect();
        self.driver_for(car, able, self.goal, &neighbours, state)
    }

    /// The same, with a goal of its own, and neighbours that may hold the quarry too.
    pub fn driver_for(
        &self,
        car: usize,
        able: VehicleCapabilities,
        goal: PursuitGoal,
        neighbours: &[Neighbour],
        state: &mut PursuitState,
    ) -> VehicleInput {
        let telemetry = self.telemetry(car);
        let pursuit = Pursuit {
            chaser: Chaser {
                desc: self.cars[car].1.desc(),
                able,
                motion: self.body(car).motion,
                gear: telemetry.gear,
                shifting: telemetry.shifting,
            },
            quarry: Quarry {
                body: self.known.unwrap(),
                seen_s_ago: self.unseen_s,
            },
            goal,
            corridor: &self.corridor,
            neighbours,
            tuning: &self.tuning,
        };
        pursue(&pursuit, state, DT)
    }

    /// Another vehicle, `x` to the right and `z` behind where the quarry began. Its number.
    pub fn joins(&mut self, desc: &VehicleDesc, x: f32, z: f32, speed: f32) -> usize {
        let model = VehicleModel::new(desc.clone()).unwrap();
        let id = AssetId(self.cars.len() as u128 + 1);
        let models = self.world.resource_mut::<VehicleModels>().unwrap();
        models.insert(id, model.clone());
        let spawn = VehicleSpawn {
            velocity: Velocity {
                linear: Vec3::new(0.0, 0.0, -speed),
                angular: Vec3::ZERO,
            },
            ..VehicleSpawn::at(id, pos(x, stands(desc), z))
        };
        let vehicle = spawn_vehicle(&mut self.world, &spawn).unwrap();
        self.cars.push((vehicle, model));
        self.cars.len() - 1
    }

    /// Level ground for 2 km to all sides.
    pub fn widens(&mut self) {
        for (x, z, half_x, half_z) in [
            (-1150.0, -1050.0, 1000.0, 1350.0),
            (1150.0, -1050.0, 1000.0, 1350.0),
            (0.0, -3400.0, 2150.0, 1000.0),
            (0.0, 1350.0, 2150.0, 1000.0),
        ] {
            let half = Vec3::new(half_x, 1.0, half_z);
            block(&mut self.world, pos(x, -1.0, z), half, Quat::IDENTITY, 0);
        }
    }

    /// Takes the second car away: what is chased is a ghost from then on.
    pub fn without_a_quarry(&mut self) {
        let entity = self.cars[1].0;
        self.world.despawn(entity).unwrap();
    }

    pub fn step(&mut self, quarry: VehicleInput) {
        *self.world.get_mut(self.cars[1].0).unwrap() = quarry;
        self.step_alone();
    }

    /// A tick in which only the chaser is driven.
    pub fn step_alone(&mut self) {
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
    pub fn gap(&self) -> f32 {
        apart(&self.body(0), &self.quarry())
    }
}

pub fn corners(body: &Body) -> [[f32; 2]; 4] {
    let at = body.motion.position.relative_to(WorldPos::ORIGIN);
    let [x, _, z] = body.half_extents_m;
    [(x, z), (-x, z), (-x, -z), (x, -z)].map(|(x, z)| {
        let corner = at + body.motion.rotation.rotate(Vec3::new(x, 0.0, z));
        [corner.x, corner.z]
    })
}

/// Between two boxes on the level: 0 where they touch.
pub fn apart(a: &Body, b: &Body) -> f32 {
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
pub fn holds(chase: &Chase, speed: f32, steer: f32) -> VehicleInput {
    let off = speed - chase.speed(1);
    VehicleInput {
        throttle: (0.5 * off + 0.1).clamp(0.0, 1.0),
        brake: (-0.1 * (off + 1.0)).clamp(0.0, 0.3),
        steer,
        ..VehicleInput::default()
    }
}

/// A slalom, as hard at any speed as over 10 m or so at 20 m/s.
pub fn slalom(tick: usize, speed: f32) -> f32 {
    let most = (0.12 * (20.0 / speed) * (20.0 / speed)).min(0.4);
    most * (tick as f32 * DT * 1.2).sin()
}

pub fn asked(chase: &Chase) -> f32 {
    chase.tuning.gap_m + chase.tuning.gap_s * chase.speed(1)
}

pub fn lying(chase: &Chase) -> bool {
    let turn = chase.body(0).motion.rotation;
    chase.telemetry(0).fallen || turn.rotate(Vec3::Y).y < 0.3
}

/// The middle of a way, a point for each metre: where, and its heading to the right of -Z.
pub struct Track(pub Vec<([f32; 2], f32)>, f32);

impl Track {
    /// From 100 m behind the origin and straight to it, then stretches of so long by so much of a turn
    /// to the right for each metre.
    pub fn new(stretches: &[(f32, f32)]) -> Self {
        Self::from_behind(100.0, stretches)
    }

    /// The same from further behind the origin, in whole metres.
    pub fn from_behind(behind: f32, stretches: &[(f32, f32)]) -> Self {
        let (mut at, mut heading) = ([0.0f32, behind], 0.0f32);
        let mut points = vec![(at, heading)];
        for (long, turns) in [(behind, 0.0)].iter().chain(stretches) {
            for _ in 0..*long as usize {
                let half = heading + 0.5 * turns;
                at = [at[0] + half.sin(), at[1] - half.cos()];
                heading += turns;
                points.push((at, heading));
            }
        }
        Self(points, behind)
    }

    /// Something that goes along it at `speed`, so far from the origin, `right` of its middle.
    pub fn body(&self, along: f32, right: f32, speed: f32, half_extents_m: [f32; 3]) -> Body {
        let on = (along + self.1).clamp(0.0, self.0.len() as f32 - 1.001);
        let k = on as usize;
        let ((a, from), (b, to)) = (self.0[k], self.0[k + 1]);
        let part = on - k as f32;
        let heading = from + (to - from) * part;
        let (sin, cos) = heading.sin_cos();
        let x = a[0] + (b[0] - a[0]) * part + right * cos;
        let z = a[1] + (b[1] - a[1]) * part + right * sin;
        let speed = speed * (1.0 + right * (from - to));
        Body {
            motion: ChassisKinematics {
                position: pos(x, 0.6, z),
                rotation: Quat::from_axis_angle(Vec3::Y, -heading),
                linear: Vec3::new(sin, 0.0, -cos) * speed,
                angular: Vec3::new(0.0, (from - to) * speed, 0.0),
                body: None,
            },
            half_extents_m,
        }
    }

    /// A point for every 5 m of it.
    pub fn way(&self, half_width_m: f32) -> Vec<WayPoint> {
        let points = self.0.iter().step_by(5);
        points
            .map(|([x, z], _)| WayPoint {
                at: pos(*x, 0.0, *z),
                half_width_m,
            })
            .collect()
    }

    /// How far the corner of a box that is furthest off is from the middle.
    pub fn off(&self, body: &Body) -> f32 {
        let mut worst = 0.0f32;
        for [x, z] in corners(body) {
            let near = self.0.windows(2).map(|pair| {
                let ([a, b], [c, d]) = (pair[0].0, pair[1].0);
                let (u, v) = (c - a, d - b);
                let on = (((x - a) * u + (z - b) * v) / (u * u + v * v)).clamp(0.0, 1.0);
                (x - a - u * on).hypot(z - b - v * on)
            });
            worst = worst.max(near.fold(f32::INFINITY, f32::min));
        }
        worst
    }
}

pub fn some(names: &[&'static str]) -> Vec<(&'static str, VehicleDesc)> {
    let desc = |name: &str| match name {
        "car" => examples::car(),
        "sports car" => examples::sports_car(),
        "suv" => examples::suv(),
        "truck" => examples::truck(),
        _ => examples::motorbike(),
    };
    let all = names.iter().map(|name| (*name, desc(name).unwrap()));
    all.collect()
}

/// Runs them all, four at a time.
pub fn each<C: Sync, T: Send>(cases: &[C], run: impl Fn(&C) -> T + Sync) -> Vec<T> {
    let mut found = Vec::new();
    for four in cases.chunks(4) {
        std::thread::scope(|scope| {
            let run = &run;
            let threads: Vec<_> = four.iter().map(|c| scope.spawn(move || run(c))).collect();
            found.extend(threads.into_iter().map(|t| t.join().unwrap()));
        });
    }
    found
}

/// A chaser that goes at `speed`, alone, with its middle `x` to the right and `behind` the origin.
pub fn alone(desc: &VehicleDesc, speed: f32, x: f32, behind: f32) -> Chase {
    let car = examples::car().unwrap();
    let brush = TyreModelKind::Brush;
    let mut chase = Chase::new((desc, speed), (&car, 0.0), 300.0, brush, 1e6);
    chase.without_a_quarry();
    chase.widens();
    let joined = chase.joins(desc, x, behind, speed);
    let first = chase.cars[0].0;
    chase.world.despawn(first).unwrap();
    chase.cars.swap(0, joined);
    chase
}
