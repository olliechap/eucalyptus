//! A world whose traffic is vehicles, for the tests and the bench of POP-13.
// Each test program uses some of it.
#![allow(dead_code)]

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, ExecutorMode, World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Rng, Vec3, WorldPos};
use euc_nav::{LaneGraph, LaneKind};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, SimJobs, WorldTransform};
use euc_population::{
    install_population, population_tick_on_lanes, ActivityRef, AgentId, AgentKind, ArchetypeId,
    DriverParams, Errand, LiveMembers, MemberHooks, PopulationConfig, PopulationDriver,
    PopulationSources, PopulationStats, TierRules, TierSource, TrafficFlow, TrafficModel,
    TrafficVehicles, VirtualAgent, VirtualAgentStore, VirtualPlanner,
};
use euc_vehicles::{examples, Vehicle, VehicleModel, VehicleModels, VehiclesPlugin};
use euc_world::GridDesc;

pub const HZ: u32 = 60;
pub const HATCHBACK: AssetId = AssetId(1);
pub const SUV: AssetId = AssetId(2);
pub const TRUCK: AssetId = AssetId(3);
/// The archetypes that drive the three, in that order. This one has no model.
pub const NO_MODEL: ArchetypeId = ArchetypeId(9);

pub fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// Stays where it is for a long time.
pub struct Stay;

impl VirtualPlanner for Stay {
    fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
        Errand {
            activity: agent.activity,
            destination: agent.pos,
            dwell_s: 100_000.0,
        }
    }
}

/// Physics, vehicles and three models; no population yet.
pub fn world_of_vehicles(workers: usize) -> World {
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    world.insert_resource(SimJobs::new(workers));
    PhysicsPlugin::new(PhysicsWorldDesc {
        tick_hz: HZ,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    VehiclesPlugin.install(&mut world).unwrap();
    let models = world.resource_mut::<VehicleModels>().unwrap();
    for (id, desc) in [
        (HATCHBACK, examples::hatchback()),
        (SUV, examples::suv()),
        (TRUCK, examples::truck()),
    ] {
        models.insert(id, VehicleModel::new(desc.unwrap()).unwrap());
    }
    world
}

/// The three models, each with another driver.
pub fn models() -> BTreeMap<ArchetypeId, TrafficModel> {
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
    [(1, HATCHBACK, brisk), (2, SUV, calm), (3, TRUCK, slow)]
        .map(|(archetype, vehicle, driver)| {
            (ArchetypeId(archetype), TrafficModel { vehicle, driver })
        })
        .into()
}

pub struct Town {
    pub world: World,
    pub lanes: LaneGraph,
    pub tick: u64,
    pub jobs: Option<JobSystem>,
}

impl Town {
    pub fn new(lanes: LaneGraph, rules: TierRules, hooks: impl MemberHooks + 'static) -> Self {
        Self::with_workers(lanes, rules, hooks, 0)
    }

    pub fn with_workers(
        lanes: LaneGraph,
        rules: TierRules,
        hooks: impl MemberHooks + 'static,
        workers: usize,
    ) -> Self {
        let mut world = world_of_vehicles(workers);
        let config = PopulationConfig {
            tiers: rules,
            ..PopulationConfig::default()
        };
        let driver = PopulationDriver::new(Stay, hooks);
        install_population(&mut world, GridDesc::default(), config, driver).unwrap();
        world.insert_resource(TrafficVehicles::new(HZ, models()).unwrap());
        Self {
            world,
            lanes,
            tick: 0,
            jobs: (workers > 0).then(|| JobSystem::new(workers)),
        }
    }

    pub fn add(&mut self, agent: VirtualAgent) {
        let store = self.world.resource_mut::<VirtualAgentStore>().unwrap();
        store.insert(agent).unwrap();
    }

    /// Records of `count` cars, `every` metres apart in one lane after another.
    pub fn fill(&mut self, count: usize, every: f32, seed: u64) {
        let mut places = Vec::new();
        for (_, lane) in self.lanes.lanes() {
            if lane.kind() != LaneKind::Car {
                continue;
            }
            let mut s = every;
            while s < lane.length_m() - 2.0 {
                places.push(lane.point_at(s));
                s += every;
            }
        }
        // Spread over the whole of it.
        let step = (places.len() as f64 / count as f64).max(1.0);
        for i in 0..count {
            let Some(pos) = places.get((i as f64 * step) as usize) else {
                break;
            };
            let archetype = [1, 2, 1, 2, 3][i % 5];
            self.add(record(i as u64, archetype, *pos, seed));
        }
    }

    pub fn sources(&mut self, sources: Vec<TierSource>) {
        self.world.insert_resource(PopulationSources(sources));
    }

    pub fn populate(&mut self) -> PopulationStats {
        self.tick += 1;
        population_tick_on_lanes(
            &mut self.world,
            self.tick,
            &mut self.lanes,
            self.jobs.as_ref(),
        );
        *self.world.resource::<PopulationStats>().unwrap()
    }

    /// A whole tick.
    pub fn tick(&mut self) -> PopulationStats {
        let stats = self.populate();
        self.world.run_schedule();
        stats
    }

    pub fn flow(&self) -> &TrafficFlow {
        self.world.resource::<TrafficVehicles>().unwrap().flow()
    }

    pub fn live(&self) -> Vec<(AgentId, Entity)> {
        let live = self.world.resource::<LiveMembers>().unwrap();
        live.iter().collect()
    }

    pub fn entity(&self, id: u64) -> Option<Entity> {
        let live = self.world.resource::<LiveMembers>().unwrap();
        live.entity(AgentId(id))
    }

    pub fn slab(&self, entity: Entity) -> Slab {
        slab(&self.world, entity)
    }
}

pub fn record(id: u64, archetype: u32, pos: WorldPos, seed: u64) -> VirtualAgent {
    VirtualAgent::new(
        AgentId(id),
        AgentKind::Vehicle,
        ArchetypeId(archetype),
        seed,
        pos,
        ActivityRef(1),
        u64::MAX,
    )
}

/// A source with no view that everybody is near, and that keeps nobody from coming.
pub fn everywhere(x: f64, z: f64) -> Vec<TierSource> {
    vec![TierSource {
        pos: at(x, z),
        view: None,
    }]
}

/// Cars may come alive anywhere.
pub fn anywhere() -> TierRules {
    TierRules {
        min_spawn_m: 0.0,
        ..TierRules::default()
    }
}

/// A vehicle's box on the ground.
#[derive(Clone, Copy, Debug)]
pub struct Slab {
    pub middle: (f64, f64),
    pub ahead: (f64, f64),
    pub half: (f64, f64),
}

pub fn slab(world: &World, entity: Entity) -> Slab {
    let place = world.get::<WorldTransform>(entity).unwrap();
    let vehicle = world.get::<Vehicle>(entity).unwrap();
    let models = world.resource::<VehicleModels>().unwrap();
    let [width, _, length] = models
        .get(vehicle.model)
        .unwrap()
        .desc()
        .chassis
        .half_extents_m;
    let ahead = place.rotation.rotate(-Vec3::Z);
    let flat = f64::from(ahead.x).hypot(f64::from(ahead.z));
    Slab {
        middle: (place.position.0.x, place.position.0.z),
        ahead: (f64::from(ahead.x) / flat, f64::from(ahead.z) / flat),
        half: (f64::from(width), f64::from(length)),
    }
}

impl Slab {
    /// `m` ahead of the middle.
    pub fn along(&self, m: f64) -> (f64, f64) {
        (
            self.middle.0 + self.ahead.0 * m,
            self.middle.1 + self.ahead.1 * m,
        )
    }

    pub fn nose(&self) -> (f64, f64) {
        self.along(self.half.1)
    }

    /// How deep the two are in each other, in the direction where that is least; 0 apart.
    pub fn overlap(&self, other: &Slab) -> f64 {
        let d = (
            other.middle.0 - self.middle.0,
            other.middle.1 - self.middle.1,
        );
        let dot = |a: (f64, f64), b: (f64, f64)| a.0 * b.0 + a.1 * b.1;
        let side = |s: &Slab| (-s.ahead.1, s.ahead.0);
        let reach = |s: &Slab, axis| {
            s.half.1 * dot(s.ahead, axis).abs() + s.half.0 * dot(side(s), axis).abs()
        };
        [self.ahead, side(self), other.ahead, side(other)]
            .iter()
            .map(|axis| reach(self, *axis) + reach(other, *axis) - dot(d, *axis).abs())
            .fold(f64::INFINITY, f64::min)
            .max(0.0)
    }
}
