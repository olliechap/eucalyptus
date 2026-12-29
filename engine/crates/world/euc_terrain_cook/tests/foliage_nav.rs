//! TERR-45: the navmesh of a forest knows its trees and rocks. Cooked terrain, a cell's instances
//! and the navmesh builder meet here, as in a world's nav cook: each `TerrainNavGrid` becomes a
//! `HeightGrid`, and each `FoliageFootprint` an `Obstacle`.

use std::sync::Arc;

use euc_math::{Aabb, DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;
use euc_physics::PhysicsMaterialId;
use euc_terrain::{
    ConvexHull, FoliageCellData, FoliageColliders, FoliageFootprint, FoliageInstance,
    FoliageNavAgent, FoliageShape, FootprintOutline, Terrain, TerrainNavConfig,
};
use euc_terrain_cook::forest::{forest_dense, BROADLEAF, BUSH, CONIFER, FERN, ROCK};
use euc_world::{CellId, GridDesc};

const L: NavLayer = NavLayer(0);
/// The bake's ground is the forest's middle cell, 128 m a side.
const SIDE_M: f32 = 128.0;

fn cell(dx: u32, dz: u32) -> CellId {
    CellId::new(0, 512 + dx, 512 + dz, 0).unwrap()
}

/// A rock of 20 points, 1.6 m across: its foot in its middle, its flat top 0.8 m up.
fn rock() -> FoliageShape {
    let mut vertices = Vec::new();
    for (y, r) in [(-0.3, 0.5), (0.0, 0.8), (0.5, 0.7), (0.8, 0.45)] {
        for k in 0..5 {
            let about = std::f32::consts::TAU * k as f32 / 5.0;
            let (s, c) = (euc_math::det::sin(about), euc_math::det::cos(about));
            vertices.push([r * c, y, r * s]);
        }
    }
    let mut triangles = Vec::new();
    for ring in 0..3u16 {
        for k in 0..5u16 {
            let (a, b) = (ring * 5 + k, ring * 5 + (k + 1) % 5);
            triangles.extend([[a, a + 5, b + 5], [a, b + 5, b]]);
        }
    }
    for k in 1..4u16 {
        triangles.push([0, k, k + 1]);
        triangles.push([15, 15 + k + 1, 15 + k]);
    }
    FoliageShape::Hull(Arc::new(ConvexHull {
        vertices,
        triangles,
    }))
}

fn shapes() -> FoliageColliders {
    let trunk = |radius_m, height_m| FoliageShape::Trunk { radius_m, height_m };
    let material = PhysicsMaterialId::DEFAULT;
    FoliageColliders::new()
        .with_shape(CONIFER, trunk(0.25, 12.0), material)
        .and_then(|c| c.with_shape(BROADLEAF, trunk(0.35, 9.0), material))
        .and_then(|c| c.with_shape(ROCK, rock(), material))
        .unwrap()
}

fn agent() -> FoliageNavAgent {
    let profile = AgentProfile::default();
    FoliageNavAgent {
        step_m: profile.max_step_m,
        height_m: profile.height_m,
    }
}

/// What a world's nav cook does with a footprint.
fn obstacle(from: &FoliageFootprint, origin: WorldPos) -> Obstacle {
    let center = from.base.relative_to(origin);
    let height = from.height_m;
    match from.outline {
        FootprintOutline::Round { radius_m } => Obstacle::Cylinder {
            center,
            radius: radius_m,
            height,
        },
        FootprintOutline::Box {
            half_x_m,
            half_z_m,
            yaw_rad,
        } => Obstacle::Turned {
            center,
            half_x: half_x_m,
            half_z: half_z_m,
            yaw_rad,
            height,
        },
    }
}

fn is_solid(tree: &FoliageInstance) -> bool {
    ![BUSH, FERN].contains(&tree.type_index)
}

/// The forest of nine cells, its ground and each cell's trees.
struct Wood {
    grid: GridDesc,
    terrain: Terrain,
    trees: Vec<FoliageCellData>,
}

impl Wood {
    fn new() -> Wood {
        let forest = forest_dense(3);
        let terrain = forest.terrain();
        Wood {
            grid: forest.grid,
            trees: forest.scatter.cook_all(&terrain).unwrap(),
            terrain,
        }
    }

    fn list(&self, c: CellId) -> &FoliageCellData {
        self.trees.iter().find(|data| data.cell == c).unwrap()
    }

    fn origin(&self, c: CellId) -> WorldPos {
        let min = c.bounds(&self.grid).min.0;
        WorldPos(DVec3::new(min.x, 0.0, min.z))
    }

    /// The ground of `c` and its neighbours, 4 m past its edges, in metres from its corner.
    fn ground(&self, c: CellId) -> NavInput {
        let origin = self.origin(c);
        let grids: Vec<HeightGrid> = (self.terrain.resident_cells().into_iter())
            .map(|from| {
                let nav = (self.terrain)
                    .nav_grid(from, &TerrainNavConfig::default())
                    .unwrap();
                let areas = (nav.quads.iter())
                    .map(|q| q.area().map_or(AreaId::NULL, |_| AreaId::WALKABLE))
                    .collect();
                HeightGrid::new(
                    nav.origin.relative_to(origin),
                    nav.spacing_m,
                    u32::from(nav.resolution),
                    nav.heights.clone(),
                    areas,
                )
                .unwrap()
            })
            .collect();
        let sources: Vec<&dyn NavGeometrySource> =
            grids.iter().map(|g| g as &dyn NavGeometrySource).collect();
        let bounds = Aabb::from_min_max(
            Vec3::new(-4.0, -1_000.0, -4.0),
            Vec3::new(SIDE_M + 4.0, 1_000.0, SIDE_M + 4.0),
        );
        NavInput::gather(&sources, bounds)
    }

    /// `trees` of `c`, each on the ground, as obstacles from the corner of `c`.
    fn obstacles(&self, c: CellId, trees: &[FoliageInstance]) -> Vec<Obstacle> {
        let prints = shapes().footprints(&self.grid, c, (0..).zip(trees), &agent());
        let origin = self.origin(c);
        prints.iter().map(|p| obstacle(p, origin)).collect()
    }

    /// `columns` by `rows` of trees and rocks, three to two, so far apart, on the ground of `c`, in 16
    /// sizes from the scale code `smallest` up.
    fn thick(
        &self,
        c: CellId,
        (columns, rows): (u32, u32),
        apart: (f32, f32),
        smallest: u8,
    ) -> Vec<FoliageInstance> {
        let middle = c.bounds(&self.grid).center().0;
        (0..columns * rows)
            .map(|n| {
                let (column, row) = (n % columns, n / columns);
                let x = (column as f32 - (columns - 1) as f32 / 2.0) * apart.0;
                let z = (row as f32 - (rows - 1) as f32 / 2.0) * apart.1;
                let at = DVec3::new(middle.x + f64::from(x), 0.0, middle.z + f64::from(z));
                let y = self.terrain.sample(WorldPos(at)).height_m as f32;
                let kind = if n % 5 < 3 { CONIFER } else { ROCK };
                let rock = n / 5 * 2 + n % 5 % 3;
                let turn = Quat::from_axis_angle(Vec3::Y, n as f32 * 0.7);
                FoliageInstance {
                    scale_code: smallest + (rock % 16) as u8,
                    ..FoliageInstance::new(kind, [x, y, z], turn, 1.0)
                }
            })
            .collect()
    }
}

/// Whether feet at `at`, in metres from the bake's corner, are inside a solid outline, where its
/// top is more than a step up.
fn is_inside(obstacles: &[Obstacle], at: Vec3) -> bool {
    let step = agent().step_m;
    obstacles.iter().any(|o| match *o {
        Obstacle::Cylinder {
            center,
            radius,
            height,
        } => {
            let (dx, dz) = (at.x - center.x, at.z - center.z);
            dx * dx + dz * dz < radius * radius && at.y + step < center.y + height
        }
        Obstacle::Turned {
            center,
            half_x,
            half_z,
            yaw_rad,
            height,
        } => {
            let (s, c) = (euc_math::det::sin(yaw_rad), euc_math::det::cos(yaw_rad));
            let (dx, dz) = (at.x - center.x, at.z - center.z);
            (dx * c - dz * s).abs() < half_x
                && (dx * s + dz * c).abs() < half_z
                && at.y + step < center.y + height
        }
        Obstacle::Box { min, max } => {
            at.x > min.x && at.x < max.x && at.z > min.z && at.z < max.z && at.y + step < max.y
        }
    })
}

/// The figures that `reviews/terr45-ruling.md` asks for: what trees and rocks cost in the
/// navmesh. By hand, alone: `cargo test --release -p euc_terrain_cook --test foliage_nav --
/// --ignored --nocapture`.
#[test]
#[ignore = "a measurement: run it with --release -- --ignored"]
// It measures wall time.
#[allow(clippy::disallowed_methods)]
fn measure_trees_in_the_navmesh() {
    use std::time::Instant;
    let _alone = euc_verify_harness::bench::exclusive();
    let ms = |from: Instant| from.elapsed().as_secs_f64() * 1e3;
    let median = |mut all: Vec<f64>| {
        all.sort_by(f64::total_cmp);
        all[all.len() / 2]
    };
    let wood = Wood::new();
    let c = cell(1, 1);
    let origin = wood.origin(c);
    let (profile, config) = (AgentProfile::default(), NavBuildConfig::default());
    let ground = wood.ground(c);
    let forest: Vec<FoliageInstance> = (wood.list(c).instances.iter().copied())
        .filter(is_solid)
        .collect();
    let cells = [
        ("empty", Vec::new()),
        ("forest", forest),
        ("thick", wood.thick(c, (50, 30), (2.5, 3.4), 85)),
        ("thicker", wood.thick(c, (70, 70), (1.8, 1.8), 85)),
        ("thick, full size", wood.thick(c, (50, 30), (2.5, 3.4), 118)),
    ];
    let filter = QueryFilter::default();
    let everywhere = |x: f32, z: f32| {
        let at = origin.offset(Vec3::new(x, 0.0, z));
        let y = wood.terrain.sample(at).height_m;
        WorldPos(DVec3::new(at.0.x, y, at.0.z))
    };
    for (name, trees) in cells {
        let obstacles = wood.obstacles(c, &trees);
        let mut input = ground.clone();
        input.obstacles = obstacles.clone();
        println!(
            "== {name}: {} solid, {} obstacles",
            trees.len(),
            obstacles.len()
        );

        // The bake, a tile at a time, three times over.
        let bake = |input: &NavInput| {
            let from = Instant::now();
            let tiles = bake_block(input, origin, (0, 0), (4, 4), &profile, &config).unwrap();
            (ms(from) / 16.0, tiles)
        };
        let times: Vec<f64> = (0..3).map(|_| bake(&input).0).collect();
        let (_, tiles) = bake(&input);
        let bytes: Vec<usize> = tiles.iter().map(|t| encode_tiles(&[t]).len()).collect();
        let resident: Vec<u64> = (tiles.iter())
            .map(|t| t.arena_bytes() + t.heap_bytes())
            .collect();
        let sum = |f: &dyn Fn(&NavTile) -> usize| tiles.iter().map(f).sum::<usize>();
        println!(
            "tiles {}, polygons {} (most in a tile {}), vertices {}, detail triangles {}",
            tiles.len(),
            sum(&|t| t.polys().len()),
            tiles.iter().map(|t| t.polys().len()).max().unwrap(),
            sum(&|t| t.verts().len()),
            sum(&NavTile::detail_tri_count),
        );
        println!(
            "file: mean tile {:.1} KB, largest {:.1} KB, cell {:.3} MB; resident: {:.1}, {:.1} KB, {:.3} MB",
            bytes.iter().sum::<usize>() as f64 / bytes.len() as f64 / 1e3,
            *bytes.iter().max().unwrap() as f64 / 1e3,
            bytes.iter().sum::<usize>() as f64 / 1e6,
            resident.iter().sum::<u64>() as f64 / resident.len() as f64 / 1e3,
            *resident.iter().max().unwrap() as f64 / 1e3,
            resident.iter().sum::<u64>() as f64 / 1e6,
        );
        println!("bake {:.1} ms a tile", median(times));
        // The cache's stats are the bake's; one tree out of it, and the tiles it is on again.
        let (mut cache, level) = TileCache::build(&input, origin, &profile, &config).unwrap();
        let s = level.stats;
        println!(
            "regions {}, split {}, dropped contours {}",
            s.regions, s.split_regions, s.dropped_contours
        );
        let mut one = level.into_mesh().unwrap();
        let mut felled = Vec::new();
        for index in (0..obstacles.len()).step_by((obstacles.len() / 40).max(1)) {
            let id = cache.baked_obstacle(index).unwrap();
            let from = Instant::now();
            cache.remove_obstacle(id).unwrap();
            let rebuilt = cache.update(&mut one, 16).unwrap().len();
            felled.push(ms(from) / rebuilt as f64);
        }
        if !felled.is_empty() {
            println!(
                "one felled: {:.2} ms for each tile it is on",
                median(felled)
            );
        }

        let mut mesh = NavMesh::new();
        for tile in tiles {
            mesh.add_tile(Arc::new(tile)).unwrap();
        }
        // 1,000 paths from edge to edge.
        let mut rng = Rng::stream(45, StreamId::from_name("paths"));
        let near = Vec3::new(2.0, 4.0, 2.0);
        let mut query = PathCostQuery::new();
        let limits = PathCostLimits {
            max_nodes: usize::MAX,
            max_cost: f32::INFINITY,
        };
        let (mut found, mut spent, mut nodes, mut longer, mut inside) = (0, 0.0, 0, 0.0, 0);
        for _ in 0..1_000 {
            let mut z = || 4.0 + rng.f32() * (SIDE_M - 8.0);
            let (a, b) = (everywhere(3.0, z()), everywhere(SIDE_M - 3.0, z()));
            let from = Instant::now();
            let path = mesh.find_path(L, a, b, near, &filter);
            spent += ms(from);
            nodes += query.run(&mesh, L, a, b, near, &filter, limits).expanded;
            let Ok(path) = path else { continue };
            found += 1;
            longer += path.length_m() / a.distance(b);
            let points: Vec<Vec3> = std::iter::once(path.pos())
                .chain(path.corners(&mesh, 4_096).iter().map(|w| w.pos))
                .map(|p| p.relative_to(origin))
                .collect();
            inside += points
                .windows(2)
                .flat_map(|w| {
                    let n = ((w[1] - w[0]).length() / 0.05).ceil().max(1.0) as usize;
                    (0..=n).map(move |k| w[0].lerp(w[1], k as f32 / n as f32))
                })
                .filter(|p| is_inside(&obstacles, *p))
                .count();
        }
        println!(
            "paths: {found} of 1,000 found, {:.3} ms, {:.0} nodes, {:.3} times the straight line, {inside} points inside",
            spent / 1e3,
            f64::from(nodes as u32) / 1e3,
            longer / f64::from(found),
        );

        // 200 agents from one side to one goal on the other.
        let mut crowd = Crowd::new(CrowdConfig::default());
        let mut requests = PathRequests::deterministic();
        let goal = everywhere(SIDE_M - 6.0, SIDE_M / 2.0);
        let mut ids: Vec<CrowdAgentId> = (0..200)
            .map(|n| {
                let at = everywhere(3.0 + (n % 5) as f32 * 1.5, 6.0 + (n / 5) as f32 * 2.9);
                let (_, at) = mesh.nearest_poly(L, at, near, &filter).unwrap();
                let id = crowd
                    .add_agent(&mesh, at, CrowdAgentParams::default())
                    .unwrap();
                crowd.set_target(id, MoveTarget::Point(goal)).unwrap();
                id
            })
            .collect();
        let (mut steps, mut covered, mut arrived, mut inside) = (Vec::new(), None, None, 0);
        let (mut looked, mut overlapped, mut deepest) = (0u32, 0u32, 0.0f64);
        for tick in 1..=12_000u32 {
            let from = Instant::now();
            requests.update(&mesh, &PathBudget::default());
            crowd.update(&mesh, &mut requests, 1.0 / 60.0);
            steps.push(ms(from));
            if covered.is_none() && crowd.flow_stats().followers == ids.len() {
                covered = Some(tick);
            }
            // How far any two are in each other.
            let at: Vec<WorldPos> = (ids.iter())
                .map(|id| crowd.agent(*id).unwrap().position())
                .collect();
            for (n, a) in at.iter().enumerate() {
                let others = at.iter().enumerate().filter(|(m, _)| *m != n);
                let most = others
                    .map(|(_, b)| 2.0 * f64::from(profile.radius_m) - a.distance(*b))
                    .fold(0.0, f64::max);
                deepest = deepest.max(most);
                overlapped += u32::from(most > 0.1 * f64::from(profile.radius_m));
                looked += 1;
            }
            // Who is there makes room, so that this measures the way and not the place.
            ids.retain(|id| {
                let at = crowd.agent(*id).unwrap().position();
                inside += u32::from(is_inside(&obstacles, at.relative_to(origin)));
                let is_there = at.distance(goal) < 6.0;
                if is_there {
                    crowd.remove_agent(*id).unwrap();
                }
                !is_there
            });
            if ids.len() <= 10 {
                arrived = Some(tick);
                break;
            }
        }
        if arrived.is_none() {
            let alone = |id: &&CrowdAgentId| {
                let at = crowd.agent(**id).unwrap().position();
                let mut others = ids.iter().filter(|o| o != id);
                others.all(|o| crowd.agent(*o).unwrap().position().distance(at) > 1.5)
            };
            let alone = ids.iter().filter(alone).count();
            println!(
                "{} are still on the way, {alone} of them with nobody near",
                ids.len()
            );
        }
        println!(
            "overlap by over 5 % of the radii: {:.2} % of agents and ticks, {deepest:.2} m at most",
            100.0 * f64::from(overlapped) / f64::from(looked)
        );
        let worst = steps.iter().copied().fold(0.0, f64::max);
        println!(
            "crowd: a step {:.3} ms, worst {worst:.3}; all on the field after {covered:?} ticks, 95 % there after {arrived:?}; {inside} times inside",
            median(steps),
        );
    }
}
