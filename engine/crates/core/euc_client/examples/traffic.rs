//! A small town whose streets are full of cars: population's traffic on a grid of nine
//! junctions, drawn as boxes, because the engine ships no art. The middle junction has no
//! lights: cars give way there.
//! Cars are parked along every street; those near the camera are vehicles that stand and sleep.
//! `docs/guide/traffic.md` says how a game does the same.
//!
//! ```text
//! cargo run --release -p euc_client --example traffic
//! cargo run --release -p euc_client --example traffic -- --film pictures@600-1020/60
//! EUC_TRAFFIC_CAMERA=street cargo run --release -p euc_client --example traffic
//! EUC_TRAFFIC_CAMERA=walk cargo run --release -p euc_client --example traffic
//! ```
//!
//! 1 looks from above the town, 2 from a street corner, 3 walks down a street and back, and Esc
//! quits.
//!
//! [`Town`] is the simulation: an ECS world with physics, vehicles and population, stepped at a
//! fixed rate with no window or GPU. [`TrafficGame`] steps it and draws it.

// The streets of population's own tests.
#[path = "../../../game-ai/euc_population/tests/support/roads.rs"]
mod roads;

use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;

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
    drawn_transform, publish_tick_alpha, Collider, PhysicsPlugin, PhysicsWorldDesc, ShapeRef,
    SimJobs, TickRecorder, WorldTransform,
};
use euc_platform::KeyCode;
use euc_population::{
    install_population, population_tick_on_lanes, AgentId, ArchetypeId, ArchetypeRole, CapacityMap,
    DensityCurve, DistrictId, DistrictMap, DistrictRules, DriverParams, Errand, LiveMembers,
    NoHooks, ParkedCars, PopulationConfig, PopulationDriver, PopulationProfile, PopulationSources,
    PopulationTables, PopulationTiers, ShownCar, SignalPlan, SpotKey, TierRules, TierSource,
    TileCapacity, TrafficDensity, TrafficModel, TrafficVehicles, ViewCone, VirtualAgent,
    VirtualPlanner, WeightedArchetype,
};
use euc_renderer::{GeometryId, InstanceDesc, InstanceId, MaterialId, MeshData};
use euc_vehicles::{examples, Vehicle, VehicleModel, VehicleModels, VehiclesPlugin};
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
const PARKED: f32 = 0.6;
/// From the middle of the widest street over its parking lane, and half a metre more.
const HALF_ROAD_M: f32 = 9.8;
/// The walk down a street: how fast, and from where to where along x.
const WALK_MPS: f32 = 1.5;
const WALK_M: (f32, f32) = (20.0, 180.0);
/// The pavement it goes along, outside the parked cars.
const WALK_Z_M: f32 = BLOCK_M + 11.0;
const FOV_Y: f32 = 0.9;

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
}

impl View {
    fn eye_and_target(self) -> (WorldPos, WorldPos) {
        match self {
            View::Above => (at(100.0, 135.0, 235.0), at(100.0, 0.0, 105.0)),
            // On the pavement of the middle junction, over a person's head.
            View::Street => (at(83.0, 3.2, 119.0), at(108.0, 0.4, 84.0)),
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

/// The simulation: the world, its streets, and the tick.
struct Town {
    world: World,
    lanes: LaneGraph,
    ticks: u64,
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

        let config = PopulationConfig::default();
        let driver = PopulationDriver::new(Stay, NoHooks);
        install_population(&mut world, GridDesc::default(), config, driver)
            .map_err(|e| e.to_string())?;
        let mut traffic =
            TrafficVehicles::new(TICK_HZ, table.clone()).map_err(|e| e.to_string())?;

        // How dense traffic is: one district everywhere, 30 cars a km and 0.6 of the parking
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
        Ok(Self {
            world,
            lanes,
            ticks: 0,
            places: TickRecorder::new(),
        })
    }

    /// One tick, seen from `view`. A game with streamed streets takes `StreamedLaneGraph` out of
    /// the world for the call and passes its graph.
    fn tick(&mut self, view: View) {
        self.places.record(&mut self.world);
        self.ticks += 1;
        let tiers = self.world.resource::<PopulationTiers>();
        let rules = &tiers.expect("population is installed").rules;
        let source = view.source(self.ticks > FILLS_TICKS, rules);
        self.world.insert_resource(PopulationSources(vec![source]));
        population_tick_on_lanes(&mut self.world, self.ticks, &mut self.lanes, None);
        self.world.run_schedule();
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
}

struct Paints {
    bodies: [MaterialId; 6],
    glass: MaterialId,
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
}

impl TrafficGame {
    fn new(client: &mut Client) -> Result<Self, String> {
        let town = Town::new(SimJobs(client.jobs().clone()))?;
        let view = match std::env::var("EUC_TRAFFIC_CAMERA").as_deref() {
            Ok("street") => View::Street,
            Ok("walk") => View::Walk(0.0),
            _ => View::Above,
        };
        let (cube, paints) = paint(client)?;
        let lights = add_signals(client, &town.lanes, cube, &paints)?;
        Ok(Self {
            town,
            clock: TickClock::new(TICK_HZ).map_err(|e| e.to_string())?,
            view,
            cube,
            paints,
            cars: BTreeMap::new(),
            lights,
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
                Some((
                    Drawn::Drives(id),
                    id.0,
                    place.position,
                    place.rotation,
                    half,
                ))
            });
        let parked = self.town.parked().into_iter();
        let parked = parked
            .map(|(spot, seed, pos, turned, half)| (Drawn::Parked(spot), seed, pos, turned, half));
        let cars: Vec<_> = driven.chain(parked).collect();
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
            let ids = match self.cars.get(&car) {
                Some(ids) => *ids,
                None => {
                    let paints = &self.paints;
                    let color = paints.bodies[(seed % paints.bodies.len() as u64) as usize];
                    let mut spawn = |material| {
                        let mut desc = InstanceDesc::new(self.cube, pos);
                        desc.material = material;
                        scene.spawn(desc).map_err(|e| e.to_string())
                    };
                    let ids = [
                        spawn(color)?,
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
            for (part, (middle, half)) in ids.into_iter().zip(boxes) {
                let position = pos.offset(turned.rotate(middle));
                scene
                    .set_transform(part, position, turned, half * 2.0)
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
const QUIT: InputAction = InputAction::button("town.quit").local();

fn input() -> InputDesc {
    let bind = |action: InputAction, key| Binding::new(action.id, Control::Key(key), Trigger::Down);
    InputDesc {
        actions: vec![ABOVE, STREET, WALK, QUIT],
        contexts: vec![InputContext::new("town", 10)
            .bind(bind(ABOVE, KeyCode::Digit1))
            .bind(bind(STREET, KeyCode::Digit2))
            .bind(bind(WALK, KeyCode::Digit3))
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
        ] {
            if pressed(action) {
                self.view = view;
            }
        }
        let due = self.clock.advance(f64::from(dt));
        let ticks = client.play_ticks(due);
        for _ in 0..ticks {
            self.town.tick(self.view);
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
        glass: material("glass", [0.02, 0.03, 0.04], 0.0)?,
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

    #[test]
    fn the_town_fills_and_drives() {
        for view in [View::Above, View::Street, View::Walk(0.0)] {
            let mut town = Town::new(SimJobs::new(0)).unwrap();
            for _ in 0..FILLS_TICKS {
                town.tick(view);
            }
            let cars = town.cars().len();
            assert!(cars * 10 >= CARS as usize * 8, "{cars}");
            for _ in 0..20 * TICK_HZ {
                town.tick(view);
            }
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
