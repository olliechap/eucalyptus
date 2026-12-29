//! A small town whose streets are full of cars: population's traffic on a grid of nine
//! junctions, drawn as boxes, because the engine ships no art. The middle junction has no
//! lights: cars give way there.
//! Cars are parked along every street; those near the camera are vehicles that stand and sleep.
//! Now and then one of them pulls out and drives away.
//! Somebody walks across a street and back, and the cars stop for them. A car that is not
//! population's stands in another street, and the traffic goes round it.
//! Cars near the camera have a body: in one street they push loose crates about, and somebody who
//! walks to and fro without looking, whom the traffic is not told of. In another, a car is driven
//! into the back of a queue: those it strikes are thrown, and the others stay behind them.
//! Somebody at the edge of a street calls a taxi: a car of the traffic drives to them, pulls in to
//! the kerb, waits, and pulls out again to where it is sent.
//! `docs/guide/traffic.md` says how a game does the same.
//!
//! ```text
//! cargo run --release -p euc_client --example traffic
//! cargo run --release -p euc_client --example traffic -- --film pictures@600-1020/60
//! EUC_TRAFFIC_CAMERA=street cargo run --release -p euc_client --example traffic
//! EUC_TRAFFIC_CAMERA=walk cargo run --release -p euc_client --example traffic
//! EUC_TRAFFIC_CAMERA=crossing cargo run --release -p euc_client --example traffic
//! EUC_TRAFFIC_CAMERA=bodies cargo run --release -p euc_client --example traffic
//! EUC_TRAFFIC_CAMERA=crash cargo run --release -p euc_client --example traffic
//! EUC_TRAFFIC_CAMERA=taxi cargo run --release -p euc_client --example traffic
//! ```
//!
//! 1 looks from above the town, 2 from a street corner, 3 walks down a street and back, 4 looks at
//! the one who crosses, 5 at the crates and the one who does not look, with every car orange that
//! has a body, 6 at a queue behind somebody who stands in the road, and a car that comes too fast (6
//! again sends another), 7 at somebody who calls a taxi (7 again calls another), and Esc quits.
//!
//! [`Town`] is the simulation: an ECS world with physics, vehicles and population, stepped at a
//! fixed rate with no window or GPU. [`TrafficGame`] steps it and draws it.

// The streets of population's own tests.
#[path = "../../../game-ai/euc_population/tests/support/roads.rs"]
mod roads;

use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_client::{Camera, Client, ClientArgs, ClientDesc, Game, InputDesc, CLIENT_USAGE, PLAYER};
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_input::{Binding, Control, InputAction, InputContext, Trigger};
use euc_kernel::TickClock;
use euc_lighting::LightDesc;
use euc_materials::PbrMaterialData;
use euc_math::{DVec3, Quat, Rng, Vec3, WorldPos};
use euc_nav::{LaneGraph, SignalSlotId, SignalState};
use euc_physics::{
    drawn_transform, move_and_slide, publish_tick_alpha, CharacterShape, Collider, MassProps,
    MoveSettings, PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, QueryFilter, RigidBody, ShapeRef,
    SimJobs, TickRecorder, Velocity, WorldTransform,
};
use euc_platform::KeyCode;
use euc_population::{
    install_population, population_tick_on_lanes, send_member, ActivityRef, AgentId, ArchetypeId,
    ArchetypeRole, CapacityMap, DensityCurve, DistrictId, DistrictMap, DistrictRules, DriverParams,
    Errand, LiveMembers, MemberHooks, ParkedCars, PopulationConfig, PopulationDriver,
    PopulationMember, PopulationProfile, PopulationSources, PopulationTables, PopulationTiers,
    RoadUser, RoadUsers, ShownCar, SignalPlan, SpotKey, TierRules, TierSource, TileCapacity,
    TrafficDensity, TrafficModel, TrafficPose, TrafficVehicles, TripEnd, ViewCone, VirtualAgent,
    VirtualPlanner, WeightedArchetype,
};
use euc_renderer::{GeometryId, InstanceDesc, InstanceId, MaterialId, MeshData};
use euc_vehicles::{
    examples, has_path_body, spawn_standing_vehicle, spawn_vehicle, Fidelity, Vehicle,
    VehicleInput, VehicleModel, VehicleModels, VehicleSpawn, VehiclesPlugin,
};
use euc_world::GridDesc;

/// Simulation ticks a second.
const TICK_HZ: u32 = 60;
/// Junctions a side of the grid, and how far apart they are.
const SIDE: usize = 3;
const BLOCK_M: f32 = 100.0;
/// The junction without lights.
const MIDDLE: usize = SIDE * SIDE / 2;
/// The most cars there are.
const CARS: u32 = 60;
/// How long the source has no view, so that the town fills.
const FILLS_TICKS: u64 = 5 * TICK_HZ as u64;
/// The share of the parking spots that are taken.
const PARKED: f32 = 0.4;
/// How often a parked car that can get out drives off, an hour.
const LEAVE_PER_H: f32 = 4.0;
/// From the middle of the widest street over its parking lane, and half a metre more.
const HALF_ROAD_M: f32 = 9.8;
/// The walk down a street: how fast, and from where to where along x.
const WALK_MPS: f32 = 1.5;
const WALK_M: (f32, f32) = (20.0, 180.0);
/// The pavement it goes along, outside the parked cars.
const WALK_Z_M: f32 = BLOCK_M + 11.0;
const FOV_Y: f32 = 0.9;
/// Who crosses a street, in front of the line where its cars stand: the middle of it where they do,
/// how fast, how long they wait at each side, and how far off a car that drives must be when they
/// go.
const CROSSES: (f32, f32) = (BLOCK_M, BLOCK_M + 12.0);
const CROSS_MPS: f32 = 1.4;
const CROSS_HALF_M: f32 = 6.8;
const CROSS_WAITS_S: f32 = 4.0;
const CROSS_CLEAR_M: f32 = 22.0;
/// Where the car stands that is not population's: in the outer of two lanes.
const STANDS: (f32, f32) = (1.55 * BLOCK_M, BLOCK_M + 5.25);
/// Where somebody walks to and fro over a street without looking, and how far to each side.
const DREAMS: (f32, f32) = (56.0, BLOCK_M);
const DREAMS_HALF_M: f32 = 8.0;
/// The loose crates in the same street, how big and how heavy each is.
const CRATES: [(f32, f32); 6] = [
    (44.0, BLOCK_M + 1.6),
    (45.0, BLOCK_M + 5.4),
    (50.0, BLOCK_M + 4.9),
    (62.0, BLOCK_M - 1.9),
    (66.0, BLOCK_M - 5.2),
    (70.0, BLOCK_M - 4.8),
];
const CRATE_M: f32 = 0.7;
const CRATE_KG: f32 = 25.0;
/// Where somebody stands in the road so that cars queue, how many must stand there before one is
/// driven into the last, from how far behind it, and how fast.
const QUEUE: (f32, f32) = (172.0, 2.0 * BLOCK_M + 1.75);
const QUEUE_CARS: usize = 3;
const RUN_UP_M: f32 = 14.0;
const CRASH_MPS: f32 = 14.0;
/// Who calls a taxi: where they stand, at the edge of a street, how long it waits there, and where it
/// takes them.
const CALLS: (f32, f32) = (56.0, 6.6);
/// One nearer than this would be past before it could pull in.
const CALLS_FROM_M: f64 = 60.0;
const TAXI_WAITS_S: f32 = 6.0;
const TAXI_GOES: (f32, f32) = (2.0 * BLOCK_M + 6.0, 1.5 * BLOCK_M);
/// The archetype that is no taxi.
const LORRY: ArchetypeId = ArchetypeId(3);
/// How high the hatchback's middle is over the road.
const HATCHBACK_UP_M: f32 = 0.82;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// Where the player looks from.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Above,
    Street,
    /// For so many seconds.
    Walk(f32),
    /// At the one who crosses.
    Crossing,
    /// At the crates, and at the one who does not look.
    Bodies,
    /// At the queue that somebody drives into.
    Crash,
    /// At the one who calls a taxi.
    Taxi,
}

impl View {
    fn eye_and_target(self) -> (WorldPos, WorldPos) {
        match self {
            View::Above => (at(100.0, 135.0, 235.0), at(100.0, 0.0, 105.0)),
            // On the pavement of the middle junction, over a person's head.
            View::Street => (at(83.0, 3.2, 119.0), at(108.0, 0.4, 84.0)),
            // From the corner, along the street that they cross.
            View::Crossing => (at(112.0, 3.6, 102.0), at(99.0, 0.6, 118.0)),
            View::Bodies => (at(40.0, 5.5, 115.0), at(58.0, 0.2, 99.0)),
            View::Crash => (at(143.0, 8.5, 221.0), at(147.0, 0.2, 202.0)),
            // From across the street.
            View::Taxi => (at(66.0, 4.6, -13.0), at(56.0, 0.3, 3.5)),
            View::Walk(seconds) => {
                let (x, way) = Self::walked(seconds);
                let z = WALK_Z_M;
                (at(x, 1.7, z), at(x + 20.0 * way, 0.9, z - 9.0))
            }
        }
    }

    /// How far along the walk is, and which way it goes.
    fn walked(seconds: f32) -> (f32, f32) {
        let long = WALK_M.1 - WALK_M.0;
        let gone = (seconds * WALK_MPS) % (2.0 * long);
        if gone < long {
            (WALK_M.0 + gone, 1.0)
        } else {
            (WALK_M.1 + long - gone, -1.0)
        }
    }

    fn velocity_mps(self) -> Vec3 {
        match self {
            View::Walk(seconds) => Vec3::X * (WALK_MPS * Self::walked(seconds).1),
            _ => Vec3::ZERO,
        }
    }

    /// The same view a tick later.
    fn next(self) -> Self {
        match self {
            View::Walk(seconds) => View::Walk(seconds + 1.0 / TICK_HZ as f32),
            other => other,
        }
    }

    /// A view that reaches further than the cars come alive would keep the far streets empty.
    fn source(self, sees: bool, rules: &TierRules) -> TierSource {
        let (eye, target) = self.eye_and_target();
        // The cone round a picture twice as wide as it is high.
        let across = 2.0 * ((FOV_Y * 0.5).tan() * 2.0).atan();
        let range_m = rules.distances.minimal_m * 7.0 / 8.0;
        TierSource {
            pos: eye,
            view: sees.then(|| ViewCone::from_fov(target.relative_to(eye), across, range_m)),
            velocity_mps: self.velocity_mps(),
        }
    }
}

/// Nobody in this town has anywhere to be but the cars, which wander.
struct Stay;

impl VirtualPlanner for Stay {
    fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
        Errand {
            activity: agent.activity,
            destination: agent.pos,
            dwell_s: 3_600.0,
        }
    }
}

/// Somebody on foot, who is no part of population: it knows of them through [`RoadUsers`].
struct Walker {
    /// From the middle of the street, along x.
    x_m: f32,
    way: f32,
    waits_s: f32,
}

impl Walker {
    fn pos(&self) -> WorldPos {
        at(CROSSES.0 + self.x_m, 0.0, CROSSES.1)
    }

    /// A tick: over the street, and back after a while. They step out when no car that comes is
    /// near.
    fn walk(&mut self, cars: &[TrafficPose]) -> RoadUser {
        let dt = 1.0 / TICK_HZ as f32;
        let mut mps = 0.0;
        self.waits_s = (self.waits_s - dt).max(0.0);
        let comes = |car: &TrafficPose| {
            let to = self.pos().relative_to(car.pos);
            let beside = to.dot(car.forward.cross(Vec3::Y)).abs();
            car.speed_mps > 1.0
                && beside < 9.0
                && (-6.0..CROSS_CLEAR_M).contains(&to.dot(car.forward))
        };
        // One that has its nose over their way goes first.
        let is_over = |car: &TrafficPose| {
            let to = car.pos.relative_to(self.pos());
            (0.0..4.0).contains(&(to.x * self.way)) && (-0.6..9.0).contains(&to.dot(car.forward))
        };
        let is_on = self.x_m.abs() < CROSS_HALF_M;
        let goes = is_on || (self.waits_s <= 0.0 && !cars.iter().any(comes));
        if goes && !cars.iter().any(is_over) {
            mps = CROSS_MPS * self.way;
            self.x_m += mps * dt;
        }
        if self.x_m * self.way >= CROSS_HALF_M {
            self.x_m = CROSS_HALF_M * self.way;
            self.way = -self.way;
            self.waits_s = CROSS_WAITS_S;
        }
        RoadUser::person(self.pos(), Vec3::X * mps)
    }
}

/// Somebody on foot of whom the traffic is not told. What moves pushes them, as it does a player.
struct Dreamer {
    feet: WorldPos,
    way: f32,
}

impl Dreamer {
    /// A tick, after the world's own.
    fn walk(&mut self, world: &World) {
        let Some(physics) = world.resource::<PhysicsWorld>() else {
            return;
        };
        let to = at(DREAMS.0, 0.0, DREAMS.1 + DREAMS_HALF_M * self.way).relative_to(self.feet);
        if to.z * self.way < 0.1 {
            self.way = -self.way;
        }
        let wish = Vec3::new(to.x, 0.0, to.z).normalize_or_zero() * CROSS_MPS;
        let shape = CharacterShape {
            radius: 0.35,
            half_height: 0.55,
            ..CharacterShape::default()
        };
        let moved = move_and_slide(
            &physics.query(),
            &shape,
            self.feet,
            (wish - Vec3::Y * 6.0) * (1.0 / TICK_HZ as f32),
            &MoveSettings::default(),
            &QueryFilter::default(),
        );
        self.feet = moved.position;
    }
}

/// Somebody who drives into the queue and then brakes.
struct Crasher {
    car: Entity,
    brakes: bool,
}

impl Crasher {
    /// Its pedals for a tick. Once it has struck something it is far slower, and brakes.
    fn drive(&mut self, world: &mut World) -> Result<(), String> {
        let velocity = world.get::<Velocity>(self.car).copied();
        let mps = velocity.unwrap_or_default().linear.length();
        self.brakes |= mps < 0.75 * CRASH_MPS;
        let input = VehicleInput {
            throttle: f32::from(u8::from(!self.brakes && mps < CRASH_MPS)),
            brake: f32::from(u8::from(self.brakes)),
            ..VehicleInput::default()
        };
        world.insert(self.car, input).map_err(|e| e.to_string())
    }
}

/// The car that was called.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Taxi {
    /// On its way to who called it.
    Comes(AgentId),
    /// It stands there, for so long still.
    Waits(AgentId, f32),
    /// On its way with them.
    Goes(AgentId),
    There(AgentId),
}

impl Taxi {
    fn id(self) -> AgentId {
        match self {
            Taxi::Comes(id) | Taxi::Waits(id, _) | Taxi::Goes(id) | Taxi::There(id) => id,
        }
    }
}

/// Whose trips ended, as population tells it.
#[derive(Clone, Default)]
struct Arrivals(Arc<Mutex<Vec<(AgentId, TripEnd)>>>);

impl MemberHooks for Arrivals {
    fn arrived(&self, _: &mut World, _: Entity, member: &PopulationMember, end: TripEnd) {
        if let Ok(mut arrivals) = self.0.lock() {
            arrivals.push((member.id, end));
        }
    }
}

/// The simulation: the world, its streets, and the tick.
struct Town {
    world: World,
    lanes: LaneGraph,
    ticks: u64,
    walker: Walker,
    dreamer: Dreamer,
    crates: Vec<Entity>,
    /// The car that is not population's.
    stands: Entity,
    crasher: Option<Crasher>,
    taxi: Option<Taxi>,
    arrivals: Arrivals,
    /// Each tick's places before it ran, which the drawing blends from.
    places: TickRecorder,
}

impl Town {
    fn new(jobs: SimJobs) -> Result<Self, String> {
        let mut world = World::new(WorldDesc::default());
        world.set_executor(ExecutorMode::Deterministic);
        world.insert_resource(jobs);
        PhysicsPlugin::new(PhysicsWorldDesc {
            tick_hz: TICK_HZ,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut world)
        .map_err(|e| e.to_string())?;
        VehiclesPlugin
            .install(&mut world)
            .map_err(|e| e.to_string())?;

        // Three models, and who drives each: the table that makes population's vehicles traffic.
        let calm = DriverParams::default();
        let brisk = DriverParams {
            desired_speed_factor: 1.15,
            time_headway_s: 1.0,
            max_accel_m_s2: 2.5,
            ..calm
        };
        let slow = DriverParams {
            desired_speed_factor: 0.85,
            max_accel_m_s2: 1.0,
            ..calm
        };
        let descs = [
            (examples::hatchback(), brisk),
            (examples::suv(), calm),
            (examples::truck(), slow),
        ];
        let mut table = BTreeMap::new();
        let models = world
            .resource_mut::<VehicleModels>()
            .ok_or("no vehicle models")?;
        for (k, (desc, driver)) in (1u16..).zip(descs) {
            let vehicle = AssetId(k.into());
            let model = desc
                .and_then(VehicleModel::new)
                .map_err(|e| e.to_string())?;
            models.insert(vehicle, model);
            table.insert(ArchetypeId(k.into()), TrafficModel { vehicle, driver });
        }

        // Flat ground, for the parked cars to stand on.
        let ground = world.spawn();
        let half = Vec3::new(500.0, 1.0, 500.0);
        let collider = Collider::new(ShapeRef::cuboid(half));
        let middle = WorldTransform::at(at(0.0, -1.0, 0.0));
        world.insert(ground, middle).map_err(|e| e.to_string())?;
        world.insert(ground, collider).map_err(|e| e.to_string())?;

        // Physics has the ground after its first tick.
        world.run_schedule();
        let stands = spawn_standing_vehicle(
            &mut world,
            AssetId(2),
            at(STANDS.0, 0.0, STANDS.1),
            -std::f32::consts::FRAC_PI_2,
            Fidelity::Reduced,
        )
        .map_err(|e| e.to_string())?;

        let mut crates = Vec::new();
        for _ in CRATES {
            let crate_ = world.spawn();
            let mut body = RigidBody::dynamic();
            body.mass = MassProps::Explicit {
                mass: CRATE_KG,
                center_of_mass: Vec3::ZERO,
                inertia: Vec3::ONE * (CRATE_KG * CRATE_M * CRATE_M / 6.0),
            };
            let half = Vec3::ONE * (0.5 * CRATE_M);
            let collider = Collider::new(ShapeRef::cuboid(half));
            world.insert(crate_, body).map_err(|e| e.to_string())?;
            world.insert(crate_, collider).map_err(|e| e.to_string())?;
            crates.push(crate_);
        }

        let arrivals = Arrivals::default();
        let config = PopulationConfig::default();
        let driver = PopulationDriver::new(Stay, arrivals.clone());
        install_population(&mut world, GridDesc::default(), config, driver)
            .map_err(|e| e.to_string())?;
        let mut traffic =
            TrafficVehicles::new(TICK_HZ, table.clone()).map_err(|e| e.to_string())?;

        // How dense traffic is: one district everywhere, 30 cars a km and 0.4 of the parking
        // spots taken all day, and who drives.
        // A game whose streets stream gets the map and the capacity from its cells.
        let drivers = [(1, 2.0), (2, 2.0), (3, 1.0)].map(|(archetype, weight)| WeightedArchetype {
            archetype: ArchetypeId(archetype),
            role: ArchetypeRole::Vehicle,
            weight,
        });
        let profile = PopulationProfile {
            name: "town".into(),
            archetypes: drivers.into(),
            vehicles: DensityCurve::flat(30.0),
            parked: DensityCurve::flat(PARKED),
            parked_leave_per_h: LEAVE_PER_H,
            ..PopulationProfile::default()
        };
        let town = DistrictId(1);
        let rules = DistrictRules::new(town, "Town", "town");
        let tables =
            PopulationTables::new(vec![profile], vec![rules]).map_err(|e| e.to_string())?;
        let lanes = roads::parked_grid(SIDE, SIDE, BLOCK_M).graph();
        traffic
            .signals_mut()
            .set_plan(roads::junction(MIDDLE), SignalPlan::none())
            .map_err(|e| e.to_string())?;
        world.insert_resource(traffic);
        let mut capacity = CapacityMap::new(GridDesc::default(), TileCapacity::default())
            .map_err(|e| e.to_string())?;
        capacity.set_lanes(&lanes).map_err(|e| e.to_string())?;
        world.insert_resource(tables);
        world.insert_resource(DistrictMap::new(GridDesc::default(), town));
        world.insert_resource(capacity);
        let mut density = TrafficDensity::new(7);
        density.max_cars = CARS;
        world.insert_resource(density);
        // Who parks: the same models.
        let parks = table.iter().map(|(archetype, m)| (*archetype, m.vehicle));
        world.insert_resource(ParkedCars::new(7, parks.collect()));
        let mut town = Self {
            world,
            lanes,
            ticks: 0,
            walker: Walker {
                x_m: CROSS_HALF_M,
                way: -1.0,
                waits_s: CROSS_WAITS_S,
            },
            dreamer: Dreamer {
                feet: at(DREAMS.0, 0.0, DREAMS.1 + DREAMS_HALF_M),
                way: -1.0,
            },
            crates,
            stands,
            crasher: None,
            taxi: None,
            arrivals,
            places: TickRecorder::new(),
        };
        town.set_out_crates()?;
        Ok(town)
    }

    /// Puts the crates back where they were at first.
    fn set_out_crates(&mut self) -> Result<(), String> {
        for (crate_, (x, z)) in self.crates.iter().zip(CRATES) {
            let place = WorldTransform::at(at(x, 0.5 * CRATE_M, z));
            let world = &mut self.world;
            world.insert(*crate_, place).map_err(|e| e.to_string())?;
            world
                .insert(*crate_, Velocity::default())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// One tick, seen from `view`. A game with streamed streets takes `StreamedLaneGraph` out of
    /// the world for the call and passes its graph.
    fn tick(&mut self, view: View) -> Result<(), String> {
        self.places.record(&mut self.world);
        self.ticks += 1;
        let tiers = self.world.resource::<PopulationTiers>();
        let rules = &tiers.expect("population is installed").rules;
        let source = view.source(self.ticks > FILLS_TICKS, rules);
        self.world.insert_resource(PopulationSources(vec![source]));
        // Everybody on foot. The car that stands is a vehicle, which population sees by itself.
        let flow = self.world.resource::<TrafficVehicles>().map(|t| t.flow());
        let cars: Vec<TrafficPose> = flow.map_or(Vec::new(), |flow| {
            let poses = flow.ids().filter_map(|id| flow.pose(&self.lanes, id));
            poses.collect()
        });
        let walker = self.walker.walk(&cars);
        let mut users = vec![walker];
        if view == View::Crash {
            users.push(RoadUser::person(at(QUEUE.0, 0.0, QUEUE.1), Vec3::ZERO));
            self.crash()?;
        }
        if view == View::Taxi {
            self.call_taxi();
        }
        self.world.insert_resource(RoadUsers(users));
        population_tick_on_lanes(&mut self.world, self.ticks, &mut self.lanes, None);
        self.world.run_schedule();
        self.dreamer.walk(&self.world);
        self.drive_taxi()
    }

    /// Sends the nearest car that is no lorry, and not too near, to who stands at the edge of the
    /// street, unless one is called already.
    fn call_taxi(&mut self) {
        if self.taxi.is_some() || self.ticks < FILLS_TICKS {
            return;
        }
        let there = at(CALLS.0, 0.0, CALLS.1);
        let cars = self.cars().into_iter().filter_map(|(id, car, _)| {
            let member = self.world.get::<PopulationMember>(car)?;
            let place = self.world.get::<WorldTransform>(car)?;
            let traffic = self.world.resource::<TrafficVehicles>()?;
            let drives = traffic.flow().pose(&self.lanes, id).is_some();
            (drives && member.archetype != LORRY).then(|| (place.position.distance(there), id))
        });
        let nearest = cars.filter(|(m, _)| *m > CALLS_FROM_M);
        let nearest = nearest.min_by(|a, b| a.0.total_cmp(&b.0));
        // It would wait there for a minute, at the kerb or in its lane: it is sent on before.
        let is_sent = |id: &AgentId| {
            let errand = Errand {
                activity: ActivityRef::NONE,
                destination: there,
                dwell_s: 60.0,
            };
            send_member(&mut self.world, *id, errand, true).is_ok()
        };
        let id = nearest.map(|(_, id)| id).filter(is_sent);
        self.taxi = id.map(Taxi::Comes);
    }

    /// What the taxi does next. Another one is called if it gave up or is gone.
    fn drive_taxi(&mut self) -> Result<(), String> {
        let ended = self
            .arrivals
            .0
            .lock()
            .map(|mut told| std::mem::take(&mut *told));
        let ended = ended.map_err(|e| e.to_string())?;
        let Some(taxi) = self.taxi else {
            return Ok(());
        };
        let id = taxi.id();
        let end = ended.iter().find(|end| end.0 == id).map(|end| end.1);
        let live = self.world.resource::<LiveMembers>();
        let is_gone = live.is_none_or(|live| live.entity(id).is_none());
        self.taxi = match (taxi, end) {
            (Taxi::There(_), _) => Some(taxi),
            (_, Some(TripEnd::GaveUp)) => None,
            _ if is_gone => None,
            (Taxi::Comes(_), Some(TripEnd::There)) => Some(Taxi::Waits(id, TAXI_WAITS_S)),
            (Taxi::Goes(_), Some(TripEnd::There)) => Some(Taxi::There(id)),
            (Taxi::Waits(_, left_s), _) if left_s > 0.0 => {
                Some(Taxi::Waits(id, left_s - 1.0 / TICK_HZ as f32))
            }
            (Taxi::Waits(..), _) => {
                let errand = Errand {
                    activity: ActivityRef::NONE,
                    destination: at(TAXI_GOES.0, 0.0, TAXI_GOES.1),
                    dwell_s: 0.0,
                };
                send_member(&mut self.world, id, errand, false).map_err(|e| e.to_string())?;
                Some(Taxi::Goes(id))
            }
            _ => Some(taxi),
        };
        Ok(())
    }

    /// Drives a car into the queue, once enough cars stand in it. Population finds that car by
    /// itself, and lets the one it strikes go.
    fn crash(&mut self) -> Result<(), String> {
        if let Some(crasher) = &mut self.crasher {
            return crasher.drive(&mut self.world);
        }
        let Some(traffic) = self.world.resource::<TrafficVehicles>() else {
            return Ok(());
        };
        // Who is in that lane: how far before the front, how fast, and how long.
        let lane = self.cars().into_iter().filter_map(|(id, _, half)| {
            let car = traffic.flow().pose(&self.lanes, id)?;
            let off = car.pos.relative_to(at(QUEUE.0, 0.0, QUEUE.1));
            let is_in = off.z.abs() < 1.0 && (-90.0..0.0).contains(&off.x);
            is_in.then_some((off.x, car.speed_mps, 2.0 * half[2]))
        });
        let mut lane: Vec<(f32, f32, f32)> = lane.collect();
        lane.sort_by(|a, b| b.0.total_cmp(&a.0));
        let queue = lane.iter().take_while(|car| car.1 < 0.1).count();
        if queue < QUEUE_CARS {
            return Ok(());
        }
        // Not into a lorry, nor into a car right behind one: it is fifteen times as heavy, and stands
        // as a wall.
        if lane[queue - 2..queue].iter().any(|car| car.2 > 6.0) {
            return Ok(());
        }
        // From behind the last one, while nobody else comes there.
        let (nose, _, long_m) = lane[queue - 1];
        let x = nose - long_m - RUN_UP_M;
        if lane.get(queue).is_some_and(|next| next.0 > x - 20.0) {
            return Ok(());
        }
        let spawn = VehicleSpawn {
            rotation: Quat::from_axis_angle(Vec3::Y, -std::f32::consts::FRAC_PI_2),
            velocity: Velocity {
                linear: Vec3::X * CRASH_MPS,
                ..Velocity::default()
            },
            ..VehicleSpawn::at(AssetId(1), at(QUEUE.0 + x, HATCHBACK_UP_M, QUEUE.1))
        };
        let car = spawn_vehicle(&mut self.world, &spawn).map_err(|e| e.to_string())?;
        self.crasher = Some(Crasher { car, brakes: false });
        Ok(())
    }

    /// Another one comes, if one came already.
    fn crash_again(&mut self) -> Result<(), String> {
        match self.crasher.take() {
            Some(old) => self.world.despawn(old.car).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    /// The parked cars: what paints each, where it is drawn and the half extents of its boxes. One
    /// that is a vehicle is drawn where that is.
    fn parked(&self) -> Vec<(SpotKey, u64, WorldPos, Quat, [f32; 3])> {
        let (Some(parked), Some(models)) = (
            self.world.resource::<ParkedCars>(),
            self.world.resource::<VehicleModels>(),
        ) else {
            return Vec::new();
        };
        let drawn = |shown: &ShownCar| {
            let vehicle = shown.entity.and_then(|e| drawn_transform(&self.world, e));
            let (pos, turned) = vehicle.map_or((shown.pos, shown.rotation), |place| {
                (place.position, place.rotation)
            });
            let size = models.get(shown.vehicle)?.desc().chassis.half_extents_m;
            let car = shown.car;
            Some((car.spot, car.appearance_seed, pos, turned, size))
        };
        parked.shown().iter().filter_map(drawn).collect()
    }

    /// Where a car that is not population's is drawn, and the half extents of its box.
    fn other(&self, car: Entity) -> Option<(WorldPos, Quat, [f32; 3])> {
        let place = drawn_transform(&self.world, car)?;
        let model = self.world.get::<Vehicle>(car)?.model;
        let models = self.world.resource::<VehicleModels>()?;
        let size = models.get(model)?.desc().chassis.half_extents_m;
        Some((place.position, place.rotation, size))
    }

    /// The cars, with the half extents of their boxes.
    fn cars(&self) -> Vec<(AgentId, Entity, [f32; 3])> {
        let (Some(live), Some(models)) = (
            self.world.resource::<LiveMembers>(),
            self.world.resource::<VehicleModels>(),
        ) else {
            return Vec::new();
        };
        let size = |id: AgentId, entity: Entity| {
            let vehicle = self.world.get::<Vehicle>(entity)?;
            let model = models.get(vehicle.model)?;
            Some((id, entity, model.desc().chassis.half_extents_m))
        };
        live.iter().filter_map(|(id, e)| size(id, e)).collect()
    }
}

/// A car's body, its cabin, its two rear lights, and its wheels: a box for each axle.
type CarBoxes = [InstanceId; 6];

/// Whose boxes they are.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Drawn {
    Drives(AgentId),
    Parked(SpotKey),
    Stands,
    Crasher,
}

struct Paints {
    bodies: [MaterialId; 6],
    glass: MaterialId,
    skin: MaterialId,
    /// The one driven into the queue, and a car that has a body, in the view that shows those.
    solid: MaterialId,
    taxi: MaterialId,
    wood: MaterialId,
    tail: MaterialId,
    red: MaterialId,
    amber: MaterialId,
    green: MaterialId,
}

struct TrafficGame {
    town: Town,
    clock: TickClock,
    view: View,
    cube: GeometryId,
    paints: Paints,
    cars: BTreeMap<Drawn, CarBoxes>,
    lights: Vec<(SignalSlotId, InstanceId)>,
    /// Legs, coat and head of the one who crosses, of the one who does not look, and of the one who
    /// calls a taxi.
    walkers: [[InstanceId; 3]; 3],
    crates: Vec<InstanceId>,
}

impl TrafficGame {
    fn new(client: &mut Client) -> Result<Self, String> {
        let town = Town::new(SimJobs(client.jobs().clone()))?;
        let view = match std::env::var("EUC_TRAFFIC_CAMERA").as_deref() {
            Ok("street") => View::Street,
            Ok("walk") => View::Walk(0.0),
            Ok("crossing") => View::Crossing,
            Ok("bodies") => View::Bodies,
            Ok("crash") => View::Crash,
            Ok("taxi") => View::Taxi,
            _ => View::Above,
        };
        let (cube, paints) = paint(client)?;
        let lights = add_signals(client, &town.lanes, cube, &paints)?;
        let mut part = |material| {
            let mut desc = InstanceDesc::new(cube, town.walker.pos());
            desc.material = material;
            let scene = client.renderer.scene_mut();
            scene.spawn(desc).map_err(|e| e.to_string())
        };
        let mut walker = |coat: usize| -> Result<[InstanceId; 3], String> {
            Ok([
                part(paints.glass)?,
                part(paints.bodies[coat])?,
                part(paints.skin)?,
            ])
        };
        let walkers = [walker(4)?, walker(5)?, walker(2)?];
        let crates = town.crates.iter().map(|_| part(paints.wood));
        let crates = crates.collect::<Result<_, _>>()?;
        Ok(Self {
            town,
            clock: TickClock::new(TICK_HZ).map_err(|e| e.to_string())?,
            view,
            cube,
            paints,
            cars: BTreeMap::new(),
            lights,
            walkers,
            crates,
        })
    }

    /// Puts the boxes where the cars are drawn, `self.clock.alpha()` of the way to the next tick.
    fn place(&mut self, client: &mut Client, ticks: u32) -> Result<(), String> {
        publish_tick_alpha(&mut self.town.world, self.clock.alpha(), ticks, ticks);
        let driven = self
            .town
            .cars()
            .into_iter()
            .filter_map(|(id, entity, half)| {
                let place = drawn_transform(&self.town.world, entity)?;
                // As it was painted when it was parked.
                let member = self.town.world.get::<PopulationMember>(entity)?;
                Some((
                    Drawn::Drives(id),
                    member.appearance_seed,
                    place.position,
                    place.rotation,
                    half,
                ))
            });
        let parked = self.town.parked().into_iter();
        let parked = parked
            .map(|(spot, seed, pos, turned, half)| (Drawn::Parked(spot), seed, pos, turned, half));
        let crasher = self.town.crasher.as_ref();
        let crasher = crasher.map(|c| (Drawn::Crasher, 0, c.car));
        let others = [Some((Drawn::Stands, 2, self.town.stands)), crasher];
        let others = others
            .into_iter()
            .flatten()
            .filter_map(|(drawn, seed, car)| {
                let (pos, turned, half) = self.town.other(car)?;
                Some((drawn, seed, pos, turned, half))
            });
        let cars: Vec<_> = driven.chain(parked).chain(others).collect();
        let shows_bodies = self.view == View::Bodies;
        let solid: BTreeSet<Drawn> = self
            .town
            .cars()
            .into_iter()
            .filter(|car| shows_bodies && has_path_body(&self.town.world, car.1))
            .map(|car| Drawn::Drives(car.0))
            .collect();
        let crates: Vec<_> = self
            .town
            .crates
            .iter()
            .map(|e| drawn_transform(&self.town.world, *e))
            .collect();
        let scene = client.renderer.scene_mut();
        let here: BTreeSet<Drawn> = cars.iter().map(|c| c.0).collect();
        self.cars.retain(|car, boxes| {
            let stays = here.contains(car);
            if !stays {
                boxes.iter().for_each(|b| scene.despawn(*b));
            }
            stays
        });
        for (car, seed, pos, turned, [width, height, length]) in cars {
            // Its boxes: middles and half sizes. The front is -Z.
            let (low, light) = (0.55 * height, Vec3::new(0.18 * width, 0.08, 0.03));
            // The town is flat, at height 0.
            let under = (pos.0.y as f32 - height).max(0.04);
            let wheels = Vec3::new(0.94 * width, under, 0.34);
            let boxes = [
                (
                    Vec3::new(0.0, low - height, 0.0),
                    Vec3::new(width, low, length),
                ),
                (
                    Vec3::new(0.0, low, -0.12 * length),
                    Vec3::new(0.85 * width, height - low, 0.45 * length),
                ),
                (Vec3::new(-0.75 * width, 0.0, length), light),
                (Vec3::new(0.75 * width, 0.0, length), light),
                (Vec3::new(0.0, -height - 0.02, -0.62 * length), wheels),
                (Vec3::new(0.0, -height - 0.02, 0.62 * length), wheels),
            ];
            let paint = self.paints.bodies[(seed % self.paints.bodies.len() as u64) as usize];
            let ids = match self.cars.get(&car) {
                Some(ids) => *ids,
                None => {
                    let paints = &self.paints;
                    let mut spawn = |material| {
                        let mut desc = InstanceDesc::new(self.cube, pos);
                        desc.material = material;
                        scene.spawn(desc).map_err(|e| e.to_string())
                    };
                    let ids = [
                        spawn(paint)?,
                        spawn(paints.glass)?,
                        spawn(paints.tail)?,
                        spawn(paints.tail)?,
                        spawn(paints.glass)?,
                        spawn(paints.glass)?,
                    ];
                    self.cars.insert(car, ids);
                    ids
                }
            };
            let taxi = self.town.taxi.map(|taxi| Drawn::Drives(taxi.id()));
            let color = if taxi == Some(car) {
                self.paints.taxi
            } else if solid.contains(&car) || car == Drawn::Crasher {
                self.paints.solid
            } else {
                paint
            };
            scene
                .set_material(ids[0], color)
                .map_err(|e| e.to_string())?;
            for (part, (middle, half)) in ids.into_iter().zip(boxes) {
                let position = pos.offset(turned.rotate(middle));
                scene
                    .set_transform(part, position, turned, half * 2.0)
                    .map_err(|e| e.to_string())?;
            }
        }
        for (crate_, place) in self.crates.iter().zip(crates) {
            let Some(place) = place else { continue };
            scene
                .set_transform(*crate_, place.position, place.rotation, Vec3::ONE * CRATE_M)
                .map_err(|e| e.to_string())?;
        }
        // Who called the taxi is in it while it goes.
        let calls = match self.town.taxi {
            Some(Taxi::Goes(_) | Taxi::There(_)) => at(CALLS.0, -5.0, CALLS.1),
            _ => at(CALLS.0, 0.0, CALLS.1),
        };
        let feet = [self.town.walker.pos(), self.town.dreamer.feet, calls];
        for (walker, feet) in self.walkers.into_iter().zip(feet) {
            for (part, (up, size)) in walker.into_iter().zip([
                (0.43, Vec3::new(0.24, 0.86, 0.32)),
                (1.15, Vec3::new(0.30, 0.62, 0.48)),
                (1.62, Vec3::new(0.22, 0.26, 0.20)),
            ]) {
                scene
                    .set_transform(part, feet.offset(Vec3::Y * up), Quat::IDENTITY, size)
                    .map_err(|e| e.to_string())?;
            }
        }
        for (slot, light) in &self.lights {
            let color = match self.town.lanes.signal_state(*slot) {
                SignalState::Green => self.paints.green,
                SignalState::Amber => self.paints.amber,
                _ => self.paints.red,
            };
            scene
                .set_material(*light, color)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

const ABOVE: InputAction = InputAction::button("town.above").local();
const STREET: InputAction = InputAction::button("town.street").local();
const WALK: InputAction = InputAction::button("town.walk").local();
const CROSSING: InputAction = InputAction::button("town.crossing").local();
const BODIES: InputAction = InputAction::button("town.bodies").local();
const CRASH: InputAction = InputAction::button("town.crash").local();
const TAXI: InputAction = InputAction::button("town.taxi").local();
const QUIT: InputAction = InputAction::button("town.quit").local();

fn input() -> InputDesc {
    let bind = |action: InputAction, key| Binding::new(action.id, Control::Key(key), Trigger::Down);
    InputDesc {
        actions: vec![ABOVE, STREET, WALK, CROSSING, BODIES, CRASH, TAXI, QUIT],
        contexts: vec![InputContext::new("town", 10)
            .bind(bind(ABOVE, KeyCode::Digit1))
            .bind(bind(STREET, KeyCode::Digit2))
            .bind(bind(WALK, KeyCode::Digit3))
            .bind(bind(CROSSING, KeyCode::Digit4))
            .bind(bind(BODIES, KeyCode::Digit5))
            .bind(bind(CRASH, KeyCode::Digit6))
            .bind(bind(TAXI, KeyCode::Digit7))
            .bind(bind(QUIT, KeyCode::Escape))],
    }
}

impl Game for TrafficGame {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        let dt = client.begin_frame();
        client.input.sample(false);
        let pressed = |action: InputAction| client.input.map().pressed(PLAYER, action.id);
        if pressed(QUIT) {
            return Ok(false);
        }
        for (action, view) in [
            (ABOVE, View::Above),
            (STREET, View::Street),
            (WALK, View::Walk(0.0)),
            (CROSSING, View::Crossing),
            (BODIES, View::Bodies),
            (CRASH, View::Crash),
            (TAXI, View::Taxi),
        ] {
            if pressed(action) {
                self.view = view;
                if view == View::Bodies {
                    self.town.set_out_crates()?;
                }
                if view == View::Crash {
                    self.town.crash_again()?;
                }
                if view == View::Taxi {
                    self.town.taxi = None;
                }
            }
        }
        let due = self.clock.advance(f64::from(dt));
        let ticks = client.play_ticks(due);
        for _ in 0..ticks {
            self.town.tick(self.view)?;
            self.view = self.view.next();
        }
        self.place(client, ticks)?;
        let (eye, target) = self.view.eye_and_target();
        client.render(&Camera::looking_at(eye, target, FOV_Y), None)?;
        Ok(true)
    }
}

/// The ground, the streets with their white lines, the sun, and the paints of the rest.
fn paint(client: &mut Client) -> Result<(GeometryId, Paints), String> {
    let features = client.features.world()?.clone();
    let device = client.renderer.device().clone();
    let scene = client.renderer.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .map_err(|e| e.to_string())?;
    let cube = scene.meshes_mut().single(mesh).map_err(|e| e.to_string())?;
    let mut material = |name: &str, [r, g, b]: [f32; 3], glow: f32| -> Result<MaterialId, String> {
        let instance = PbrMaterialData {
            name: format!("town.{name}"),
            base_color: [r, g, b, 1.0],
            // The default is bare metal.
            metallic: 0.0,
            roughness: 0.8,
            emissive: [r * glow, g * glow, b * glow],
            ..PbrMaterialData::default()
        }
        .to_instance()
        .map_err(|e| e.to_string())?;
        let mut materials = features.materials.lock().map_err(|e| e.to_string())?;
        materials
            .add_instance(scene, instance)
            .map_err(|e| e.to_string())
    };
    let grass = material("grass", [0.16, 0.24, 0.10], 0.0)?;
    let road = material("road", [0.09, 0.09, 0.10], 0.0)?;
    let line = material("line", [0.75, 0.75, 0.72], 0.0)?;
    let paints = Paints {
        bodies: [
            material("blue", [0.05, 0.16, 0.45], 0.0)?,
            material("white", [0.75, 0.75, 0.73], 0.0)?,
            material("wine", [0.40, 0.03, 0.05], 0.0)?,
            material("silver", [0.38, 0.40, 0.42], 0.0)?,
            material("yellow", [0.70, 0.45, 0.04], 0.0)?,
            material("teal", [0.03, 0.30, 0.28], 0.0)?,
        ],
        solid: material("solid", [0.95, 0.22, 0.02], 0.3)?,
        taxi: material("taxi", [1.0, 0.62, 0.0], 0.15)?,
        wood: material("wood", [0.42, 0.26, 0.12], 0.0)?,
        glass: material("glass", [0.02, 0.03, 0.04], 0.0)?,
        skin: material("skin", [0.45, 0.28, 0.20], 0.0)?,
        tail: material("tail", [0.60, 0.01, 0.01], 0.5)?,
        red: material("red", [1.0, 0.02, 0.01], 4.0)?,
        amber: material("amber", [1.0, 0.45, 0.02], 4.0)?,
        green: material("green", [0.02, 0.9, 0.15], 4.0)?,
    };

    // Flat boxes from corner to corner; each a little higher than what is under it.
    let mut slab = |low: (f32, f32), high: (f32, f32), top: f32, material| {
        let middle = at((low.0 + high.0) * 0.5, top - 0.05, (low.1 + high.1) * 0.5);
        let mut desc = InstanceDesc::new(cube, middle);
        desc.scale = Vec3::new(high.0 - low.0, 0.1, high.1 - low.1);
        desc.material = material;
        scene.spawn(desc).map(|_| ()).map_err(|e| e.to_string())
    };
    let end = (SIDE - 1) as f32 * BLOCK_M;
    slab((-60.0, -60.0), (end + 60.0, end + 60.0), -0.02, grass)?;
    for k in 0..SIDE {
        let side = k as f32 * BLOCK_M;
        let (from, to) = (-HALF_ROAD_M, end + HALF_ROAD_M);
        slab(
            (from, side - HALF_ROAD_M),
            (to, side + HALF_ROAD_M),
            0.0,
            road,
        )?;
        slab(
            (side - HALF_ROAD_M, from),
            (side + HALF_ROAD_M, to),
            -0.004,
            road,
        )?;
        for block in 0..SIDE - 1 {
            // Dashes between the junctions.
            let mut s = block as f32 * BLOCK_M + roads::RADIUS_M + 2.0;
            while s < (block + 1) as f32 * BLOCK_M - roads::RADIUS_M - 4.0 {
                slab((s, side - 0.08), (s + 3.0, side + 0.08), 0.01, line)?;
                slab((side - 0.08, s), (side + 0.08, s + 3.0), 0.01, line)?;
                s += 7.0;
            }
        }
    }
    let sun = LightDesc::directional(Vec3::new(-0.45, -0.75, -0.5), 80_000.0);
    features
        .lighting
        .set_light(1, sun.with_color([1.0, 0.96, 0.9]));
    Ok((cube, paints))
}

/// A post beside each lane's line, with a light on it, and the line. No post where there are no
/// lights.
fn add_signals(
    client: &mut Client,
    lanes: &LaneGraph,
    cube: GeometryId,
    paints: &Paints,
) -> Result<Vec<(SignalSlotId, InstanceId)>, String> {
    let scene = client.renderer.scene_mut();
    let mut lights = Vec::new();
    let mut add = |middle: WorldPos, rotation: Quat, size: Vec3, material| {
        let mut desc = InstanceDesc::new(cube, middle);
        desc.rotation = rotation;
        desc.scale = size;
        desc.material = material;
        scene.spawn(desc).map_err(|e| e.to_string())
    };
    for (junction, _, _) in lanes.junctions() {
        for (id, lane) in lanes.lanes() {
            let Some(slot) = lanes.signal_slot(junction, id) else {
                continue;
            };
            let end = lane.length_m();
            let (line, ahead) = (lane.point_at(end), lane.direction_at(end));
            let right = ahead.cross(Vec3::Y);
            let turned = Quat::from_axis_angle(Vec3::Y, (-ahead.x).atan2(-ahead.z));
            let post = line.offset(right * 2.1);
            let white = paints.bodies[1];
            add(line, turned, Vec3::new(3.2, 0.03, 0.4), white)?;
            if junction == roads::junction(MIDDLE) {
                continue;
            }
            let up = |m: f32| post.offset(Vec3::Y * m);
            add(up(1.3), turned, Vec3::new(0.12, 2.6, 0.12), paints.glass)?;
            let light = add(up(2.8), turned, Vec3::new(0.45, 0.6, 0.45), paints.red)?;
            lights.push((slot, light));
        }
    }
    Ok(lights)
}

fn main() -> ExitCode {
    let args = match ClientArgs::take(std::env::args().skip(1)) {
        Ok((args, rest)) if rest.is_empty() => args,
        Ok((_, rest)) => {
            eprintln!("traffic: unknown arguments {rest:?}\n{CLIENT_USAGE}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("traffic: {e}\n{CLIENT_USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let mut desc = ClientDesc::new("Traffic", "traffic");
    desc.input = input();
    args.apply(&mut desc);
    match euc_client::run(desc, TrafficGame::new) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("traffic: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_population::TrafficFlow;

    impl Town {
        /// Whether no car's front is in the walker or the car that stands.
        fn is_clear(&self, flow: &TrafficFlow) -> bool {
            let (stands, _, half) = self.other(self.stands).unwrap();
            let mut fronts = flow.ids().filter_map(|id| flow.pose(&self.lanes, id));
            fronts.all(|p| {
                let to = |other: WorldPos| p.pos.relative_to(other);
                let off = to(stands);
                to(self.walker.pos()).length() > 0.3
                    && (off.x.abs() > half[2] || off.z.abs() > half[0] + 0.2)
            })
        }
    }

    /// Cars push the crates about, and the one who does not look, and go through nobody.
    #[test]
    fn cars_near_the_camera_are_solid() {
        let mut town = Town::new(SimJobs::new(0)).unwrap();
        let (mut pushed, mut nearest) = (0, f32::INFINITY);
        for _ in 0..60 * TICK_HZ {
            let before = town.dreamer.feet;
            town.tick(View::Bodies).unwrap();
            let feet = town.dreamer.feet;
            let mps = feet.relative_to(before).length() * TICK_HZ as f32;
            pushed += u32::from(mps > 3.0);
            for (_, car, half) in town.cars() {
                if !has_path_body(&town.world, car) {
                    continue;
                }
                let place = town.world.get::<WorldTransform>(car).unwrap();
                let to = feet.relative_to(place.position);
                let along = |axis: Vec3| to.dot(place.rotation.rotate(axis)).abs();
                let out = (along(Vec3::X) - half[0]).max(along(Vec3::Z) - half[2]);
                nearest = nearest.min(out);
            }
        }
        let gone = |(e, (x, z)): &(&Entity, (f32, f32))| {
            let place = town.world.get::<WorldTransform>(**e).unwrap();
            place.position.relative_to(at(*x, 0.35, *z)).length() > 2.0
        };
        let gone = town.crates.iter().zip(CRATES).filter(gone).count();
        println!("{nearest} m at least, pushed for {pushed} ticks, {gone} crates moved");
        // They are 0.35 m to each side, and between a lorry and a car there is less.
        assert!(nearest > 0.25, "{nearest} m from a car's box");
        assert!(pushed > 10 && gone >= 3, "{pushed} {gone}");
    }

    /// Somebody drives into the queue: those they strike leave the traffic, brake and stand, and the
    /// others stay behind them.
    #[test]
    fn a_car_is_driven_into_the_queue() {
        let mut town = Town::new(SimJobs::new(0)).unwrap();
        let struck = |town: &Town| -> Vec<Entity> {
            let flow = town.world.resource::<TrafficVehicles>().unwrap().flow();
            let drives: BTreeSet<AgentId> = flow.ids().collect();
            let cars = town.cars().into_iter();
            cars.filter(|c| !drives.contains(&c.0))
                .map(|c| c.1)
                .collect()
        };
        let mut first = None;
        while first.is_none_or(|tick| town.ticks < tick + 10 * u64::from(TICK_HZ)) {
            town.tick(View::Crash).unwrap();
            assert!(town.ticks < 180 * u64::from(TICK_HZ), "nobody is struck");
            if first.is_none() && !struck(&town).is_empty() {
                first = Some(town.ticks);
            }
        }
        let wrecks = struck(&town);
        println!("{} struck, the first in tick {first:?}", wrecks.len());
        assert!((1..=3).contains(&wrecks.len()));
        let crasher = town.crasher.as_ref().unwrap().car;
        for car in wrecks.into_iter().chain([crasher]) {
            let mps = town.world.get::<Velocity>(car).unwrap().linear.length();
            assert!(mps < 0.2, "it still moves at {mps} m/s");
        }
    }

    /// The taxi pulls in to the kerb near who called it, waits, and brings them to the far corner.
    #[test]
    fn a_taxi_is_called() {
        let mut town = Town::new(SimJobs::new(0)).unwrap();
        let mut stands = None;
        let mut was = None;
        let mut called = 0;
        while !matches!(town.taxi, Some(Taxi::There(_))) {
            town.tick(View::Taxi).unwrap();
            if called == 0 && town.taxi.is_some() {
                called = town.ticks;
            }
            if let Some(Taxi::Waits(id, _)) = town.taxi {
                let traffic = town.world.resource::<TrafficVehicles>().unwrap();
                let front = traffic.flow().pose(&town.lanes, id).unwrap();
                let off = front.pos.relative_to(at(CALLS.0, 0.0, CALLS.1));
                // In the parking lane, beside or up to 30 m from who called.
                assert!(off.x.abs() < 30.0 && off.z.abs() < 3.0, "{off:?}");
                assert!(front.speed_mps < 0.1);
                stands = stands.or(Some(town.ticks));
            }
            if town.taxi.map(Taxi::id) != was {
                was = town.taxi.map(Taxi::id);
                println!("{:?} in tick {}", town.taxi, town.ticks);
            }
            let first = stands.unwrap_or(town.ticks) - called;
            assert!(first < 180 * u64::from(TICK_HZ), "it does not come");
            assert!(town.ticks < 400 * u64::from(TICK_HZ), "it does not go");
        }
        println!(
            "it stands in tick {stands:?} and is there in {}",
            town.ticks
        );
        assert!(stands.is_some());
    }

    #[test]
    fn the_town_fills_and_drives() {
        for view in [
            View::Above,
            View::Street,
            View::Walk(0.0),
            View::Crossing,
            View::Bodies,
            View::Taxi,
        ] {
            let mut town = Town::new(SimJobs::new(0)).unwrap();
            for _ in 0..FILLS_TICKS {
                town.tick(view).unwrap();
            }
            let cars = town.cars().len();
            assert!(cars * 10 >= CARS as usize * 8, "{cars}");
            let mut crossed = 0;
            for _ in 0..60 * TICK_HZ {
                let way = town.walker.way;
                town.tick(view).unwrap();
                crossed += u32::from(town.walker.way != way);
                let traffic = town.world.resource::<TrafficVehicles>().unwrap();
                assert!(town.is_clear(traffic.flow()), "a car is in the way");
            }
            assert!(crossed >= 2, "{crossed}");
            let traffic = town.world.resource::<TrafficVehicles>().unwrap();
            let stats = traffic.flow().stats();
            assert_eq!(stats.cars as usize, town.cars().len());
            assert!(stats.cars - stats.standing > 10, "{stats:?}");
            let parked = town.world.resource::<ParkedCars>().unwrap().stats();
            assert!(parked.shown > 80 && parked.bodies > 5, "{parked:?}");
            assert_eq!(town.parked().len(), parked.shown as usize);
        }
    }
}
