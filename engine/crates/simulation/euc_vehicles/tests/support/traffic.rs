//! A stream of traffic past a player, at every fidelity (VEH-09).

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::{Collider, PhysicsPlugin, PhysicsWorldDesc, ShapeRef, SimJobs, WorldTransform};
use euc_vehicles::{
    examples, spawn_vehicle, Fidelity, KinematicPath, Vehicle, VehicleFocus, VehicleInput,
    VehicleLod, VehicleLodStats, VehicleModel, VehicleModels, VehicleSettings, VehicleSpawn,
    VehiclesPlugin, Wheels,
};

const CAR: AssetId = AssetId(1);
/// The ground: a square of tiles, each a grid of 2.5 m.
const TILES: i32 = 8;
const TILE_M: f32 = 100.0;
const CELLS: usize = 40;
/// How far apart the lanes along Z are, and the cars in one.
const LANE_M: f32 = 7.0;
const GAP_M: f32 = 20.0;
/// Where the lanes begin, and how long they are.
const START_M: f32 = 350.0;
const LANE_POINTS: usize = 1360;
pub const SPEED: f32 = 15.0;

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

/// Low waves, over which every ray and every wheel finds another height.
fn height(x: f32, z: f32) -> f32 {
    0.2 * (x * 0.05).sin() * (z * 0.04).sin()
}

fn tile(middle: (f32, f32), mesh: bool) -> ShapeRef {
    let n = CELLS + 1;
    let place = |i: usize| (i as f32 / CELLS as f32 - 0.5) * TILE_M;
    let grid = || (0..n).flat_map(move |row| (0..n).map(move |col| (place(col), place(row))));
    let heights = grid().map(|(x, z)| height(middle.0 + x, middle.1 + z));
    if !mesh {
        return ShapeRef::HeightField {
            rows: n as u32,
            cols: n as u32,
            heights: heights.collect(),
            scale: Vec3::new(TILE_M, 1.0, TILE_M),
        };
    }
    let vertices = grid()
        .zip(heights)
        .map(|((x, z), y)| Vec3::new(x, y, z))
        .collect();
    let mut indices = Vec::new();
    for (row, col) in (0..CELLS).flat_map(|row| (0..CELLS).map(move |col| (row, col))) {
        let [a, b] = [row * n + col, (row + 1) * n + col].map(|i| i as u32);
        indices.extend([[a, b, a + 1], [a + 1, b, b + 1]]);
    }
    ShapeRef::TriMesh { vertices, indices }
}

/// How many cars a stream has, in how many lanes, and how many of them may be Full and Reduced.
#[derive(Clone, Copy)]
pub struct Stream {
    pub cars: usize,
    pub lanes: usize,
    pub full: u32,
    pub reduced: u32,
}

/// A client of P4's sandbox.
pub const SANDBOX: Stream = Stream {
    cars: 150,
    lanes: 10,
    full: 32,
    reduced: 60,
};

pub struct Traffic {
    pub world: World,
}

impl Traffic {
    /// `count` cars at 15 m/s in ten lanes round a player who drives along with them.
    pub fn new(count: usize, mesh: bool, workers: usize) -> Self {
        Self::in_lanes(count, 10, mesh, workers)
    }

    pub fn of(stream: Stream, mesh: bool, workers: usize) -> Self {
        let mut traffic = Self::in_lanes(stream.cars, stream.lanes, mesh, workers);
        let settings = traffic.settings();
        (settings.max_full, settings.max_reduced) = (stream.full, stream.reduced);
        traffic
    }

    fn in_lanes(count: usize, lanes: usize, mesh: bool, workers: usize) -> Self {
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(SimJobs::new(workers));
        PhysicsPlugin::new(PhysicsWorldDesc::default())
            .install(&mut world)
            .unwrap();
        VehiclesPlugin.install(&mut world).unwrap();
        let model = VehicleModel::new(examples::car().unwrap()).unwrap();
        world
            .resource_mut::<VehicleModels>()
            .unwrap()
            .insert(CAR, model);
        let half = TILES / 2;
        for (x, z) in (-half..half).flat_map(|x| (-half..half).map(move |z| (x, z))) {
            let middle = ((x as f32 + 0.5) * TILE_M, (z as f32 + 0.5) * TILE_M);
            let entity = world.spawn();
            let place = WorldTransform::at(at(middle.0, 0.0, middle.1));
            world.insert(entity, place).unwrap();
            let collider = Collider::new(tile(middle, mesh));
            world.insert(entity, collider).unwrap();
        }
        for i in 0..count {
            let (lane, place) = (i % lanes, i / lanes);
            let x = (lane as f32 - 0.5 * lanes as f32) * LANE_M;
            let points: Vec<WorldPos> = (0..LANE_POINTS)
                .map(|p| START_M - 0.5 * p as f32)
                .map(|z| at(x, height(x, z), z))
                .collect();
            let ahead = 10.0 + (lane % 10) as f32 + place as f32 * GAP_M;
            let path = KinematicPath::new(&points, SPEED)
                .unwrap()
                .starting_at(ahead);
            let spawn = VehicleSpawn {
                fidelity: Fidelity::Kinematic,
                ..VehicleSpawn::at(CAR, WorldPos::ORIGIN)
            };
            let car = spawn_vehicle(&mut world, &spawn).unwrap();
            world.insert(car, path).unwrap();
            world.insert(car, VehicleLod::default()).unwrap();
            let input = VehicleInput {
                throttle: 0.15,
                ..VehicleInput::default()
            };
            world.insert(car, input).unwrap();
        }
        Self { world }
    }

    pub fn settings(&mut self) -> &mut VehicleSettings {
        self.world.resource_mut::<VehicleSettings>().unwrap()
    }

    /// A tick, with a player over the road at `z`.
    pub fn tick(&mut self, z: f32) {
        let focus = self.world.resource_mut::<VehicleFocus>().unwrap();
        focus.0.clear();
        focus.0.push(at(0.0, 0.0, z));
        self.world.run_schedule();
    }

    /// As many Full and Reduced as may be and the rest Kinematic, but for the few that wait to give
    /// their body up.
    pub fn is_split(&self, stream: Stream) -> bool {
        let stats = self.world.resource::<VehicleLodStats>().unwrap();
        stats.full == stream.full
            && stats.reduced == stream.reduced + stats.over_reduced
            && stats.over_reduced <= 4
    }

    /// How many Reduced vehicles a tick left as they were: twice that step every other tick.
    pub fn steps_every_other_tick(&mut self) -> usize {
        let mut reduced = self.world.query::<(Entity, &'static Vehicle)>();
        let reduced: Vec<Entity> = reduced
            .iter(&self.world)
            .filter(|(_, vehicle)| vehicle.fidelity == Fidelity::Reduced)
            .map(|(entity, _)| entity)
            .collect();
        let wheels = |world: &World| -> Vec<Option<Wheels>> {
            reduced
                .iter()
                .map(|entity| world.get::<Wheels>(*entity).copied())
                .collect()
        };
        let before = wheels(&self.world);
        self.world.run_schedule();
        let after = wheels(&self.world);
        2 * before.iter().zip(&after).filter(|(a, b)| a == b).count()
    }

    /// Where the middle of a stream is, `ticks` in.
    pub fn middle(stream: Stream, ticks: usize) -> f32 {
        let rows = stream.cars / stream.lanes;
        START_M - 10.0 - 0.5 * rows as f32 * GAP_M - SPEED * ticks as f32 / 60.0
    }
}
