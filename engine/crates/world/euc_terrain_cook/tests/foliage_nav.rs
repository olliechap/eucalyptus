//! TERR-45: the navmesh of a forest knows its trees and rocks. Cooked terrain, a cell's instances
//! and the navmesh builder meet here, as in a world's nav cook: each `TerrainNavGrid` becomes a
//! `HeightGrid`, and each `FoliageFootprint` an `Obstacle`.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{det, Aabb, DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;
use euc_physics::PhysicsMaterialId;
use euc_terrain::{
    register_payload_kinds, remove_foliage, ConvexHull, FoliageCellData, FoliageColliders,
    FoliageFootprint, FoliageInstance, FoliageInstanceId, FoliageInstances, FoliageNavAgent,
    FoliageRemoval, FoliageShape, FootprintOutline, Terrain, TerrainNavConfig, FOLIAGE_KIND,
};
use euc_terrain_cook::forest::{forest_dense, BROADLEAF, BUSH, CONIFER, FERN, ROCK};
use euc_world::{
    payload_kind_hash, Activation, CellId, CellState, CellStreamer, GridDesc, PartitionRole,
    PayloadRecord, ScriptedIo, StreamConfig, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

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
            let (s, c) = (det::sin(about), det::cos(about));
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

/// What a world's nav cook does with a footprint: with `Wood::ground` and `Wood::obstacles_from`, the
/// code of "Keep characters off the trees" in `docs/guide/ground-3d.md`. Change one with the other.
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
        self.obstacles_from(self.origin(c), c, trees)
    }

    /// The same, from anywhere.
    fn obstacles_from(
        &self,
        origin: WorldPos,
        c: CellId,
        trees: &[FoliageInstance],
    ) -> Vec<Obstacle> {
        let prints = shapes().footprints(&self.grid, c, (0..).zip(trees), &agent());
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
            let (s, c) = (det::sin(yaw_rad), det::cos(yaw_rad));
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

/// Whether `at`, from the instance's foot, is in `print`, seen from above, to within 1 mm.
fn is_over(print: &FoliageFootprint, foot: WorldPos, at: Vec3) -> bool {
    let d = foot.offset(at).relative_to(print.base);
    match print.outline {
        FootprintOutline::Round { radius_m } => (d.x * d.x + d.z * d.z).sqrt() <= radius_m + 1e-3,
        FootprintOutline::Box {
            half_x_m,
            half_z_m,
            yaw_rad,
        } => {
            let (s, c) = (det::sin(yaw_rad), det::cos(yaw_rad));
            (d.x * c - d.z * s).abs() <= half_x_m + 1e-3
                && (d.x * s + d.z * c).abs() <= half_z_m + 1e-3
        }
    }
}

#[test]
fn footprints_hold_the_shapes() {
    let grid = GridDesc::default();
    let c = cell(1, 1);
    let ball = FoliageShape::Ball {
        radius_m: 0.9,
        middle_m: 0.4,
    };
    let trunk = FoliageShape::Trunk {
        radius_m: 0.3,
        height_m: 8.0,
    };
    let mut rng = Rng::stream(45, StreamId::from_name("shapes"));
    let mut looked = 0;
    for (n, shape) in [trunk, ball, rock()].into_iter().enumerate() {
        let shapes = FoliageColliders::new()
            .with_shape(7, shape.clone(), PhysicsMaterialId::DEFAULT)
            .unwrap();
        for scale in [0.4, 1.0, 2.0] {
            for lean in [0.0f32, 20.0] {
                for yaw in [0.0f32, 0.7, 2.4, -1.1] {
                    let turn = Quat::from_axis_angle(Vec3::Y, yaw)
                        * Quat::from_axis_angle(Vec3::X, lean.to_radians());
                    let tree = FoliageInstance::new(7, [12.5, 40.0, -30.25], turn, scale);
                    let (scale, turn) = (tree.scale(), tree.rotation());
                    let of = [(3, &tree)];
                    // For someone who steps over nothing.
                    let agent = FoliageNavAgent {
                        step_m: 0.0,
                        ..agent()
                    };
                    let prints = shapes.footprints(&grid, c, of, &agent);
                    let [print] = prints[..] else {
                        panic!("{n}, {scale}, {lean}: {}", prints.len());
                    };
                    assert_eq!(print.index, 3);
                    let middle = c.bounds(&grid).center().0;
                    let foot = WorldPos(DVec3::new(middle.x + 12.5, 40.0, middle.z - 30.25));
                    let (base, top) = (print.base.0.y - 40.0, print.height_m);
                    let (mut lowest, mut widest) = (0.0f32, 0.0f32);
                    for _ in 0..4_000 {
                        // A point on the solid part, in the shape's own frame.
                        let mut any = || rng.f32() * 2.0 - 1.0;
                        let out = Vec3::new(any(), any(), any());
                        let out = out * (1.0 / out.length().max(1e-3));
                        let p = match &shape {
                            FoliageShape::Trunk { radius_m, height_m } => {
                                // Most of them low.
                                let t = rng.f32();
                                let up = t * t * t * (height_m - radius_m);
                                Vec3::new(0.0, up, 0.0) + out * *radius_m
                            }
                            FoliageShape::Ball { radius_m, middle_m } => {
                                Vec3::new(0.0, *middle_m, 0.0) + out * *radius_m
                            }
                            FoliageShape::Hull(hull) => {
                                let mut one = || {
                                    let of = &hull.vertices;
                                    let v = of[(rng.f32() * of.len() as f32) as usize % of.len()];
                                    Vec3::new(v[0], v[1], v[2])
                                };
                                let (a, b) = (one(), one());
                                a.lerp(b, rng.f32())
                            }
                        };
                        let p = turn.rotate(p * scale);
                        lowest = lowest.min(p.y);
                        assert!(f64::from(p.y) >= base - 1e-3, "{n}, {scale}, {lean}");
                        assert!(f64::from(p.y) <= base + f64::from(top) + 1e-3);
                        if (0.0..=agent.height_m).contains(&p.y) {
                            assert!(
                                is_over(&print, foot, p),
                                "{n}, {scale}, {lean}, {yaw}: {p:?} is not in {print:?}"
                            );
                            widest = widest.max((p.x * p.x + p.z * p.z).sqrt());
                            looked += 1;
                        }
                    }
                    // And it is not much wider than the solid part.
                    let far = match print.outline {
                        FootprintOutline::Round { radius_m } => radius_m,
                        FootprintOutline::Box {
                            half_x_m, half_z_m, ..
                        } => half_x_m.max(half_z_m),
                    };
                    assert!(
                        far < widest * 1.1 + 0.05,
                        "{n}, {scale}, {lean}: {far} {widest}"
                    );
                    assert!(f64::from(lowest) < base + 0.1 * f64::from(scale));
                }
            }
        }
    }
    assert!(looked > 50_000, "{looked}");
}

#[test]
fn what_one_steps_over_is_left_out() {
    let grid = GridDesc::default();
    let c = cell(1, 1);
    let ball = FoliageShape::Ball {
        radius_m: 0.2,
        middle_m: 0.15,
    };
    let shapes = FoliageColliders::new()
        .with_shape(ROCK, ball, PhysicsMaterialId::DEFAULT)
        .unwrap();
    let at = |kind| FoliageInstance::new(kind, [0.0, 7.0, 0.0], Quat::IDENTITY, 1.0);
    let of = |kind, step_m| {
        let agent = FoliageNavAgent {
            step_m,
            height_m: 1.8,
        };
        let tree = at(kind);
        shapes.footprints(&grid, c, [(0, &tree)], &agent).len()
    };
    // Its top is 0.35 m up.
    assert_eq!((of(ROCK, 0.4), of(ROCK, 0.3)), (0, 1));
    // A type without a shape.
    assert_eq!(of(BUSH, 0.0), 0);
    // Over one's head: a ball in the air.
    let high = FoliageShape::Ball {
        radius_m: 0.5,
        middle_m: 2.4,
    };
    let shapes = FoliageColliders::new()
        .with_shape(ROCK, high, PhysicsMaterialId::DEFAULT)
        .unwrap();
    let under = |height_m| {
        let agent = FoliageNavAgent {
            step_m: 0.4,
            height_m,
        };
        let tree = at(ROCK);
        shapes.footprints(&grid, c, [(0, &tree)], &agent).len()
    };
    assert_eq!((under(1.8), under(2.0)), (0, 1));
}

fn mesh_of(tiles: Vec<NavTile>) -> NavMesh {
    let mut mesh = NavMesh::new();
    for tile in tiles {
        mesh.add_tile(Arc::new(tile)).unwrap();
    }
    mesh
}

#[test]
fn a_path_goes_round_the_trees() {
    let wood = Wood::new();
    let c = cell(1, 1);
    let origin = wood.origin(c);
    let (profile, config) = (AgentProfile::default(), NavBuildConfig::default());
    let ground = wood.ground(c);
    let forest: Vec<FoliageInstance> = (wood.list(c).instances.iter().copied())
        .filter(is_solid)
        .collect();
    let thick = wood.thick(c, (50, 30), (2.5, 3.4), 118);
    let filter = QueryFilter::default();
    let near = Vec3::new(0.3, 4.0, 0.3);
    for (name, trees, tiles) in [("forest", forest, 4), ("thick", thick, 1)] {
        let side = 32.0 * tiles as f32;
        let bake = |obstacles: Vec<Obstacle>| {
            let mut input = ground.clone();
            input.obstacles = obstacles;
            mesh_of(bake_block(&input, origin, (0, 0), (tiles, tiles), &profile, &config).unwrap())
        };
        let obstacles = wood.obstacles(c, &trees);
        let (mesh, bare) = (bake(obstacles.clone()), bake(Vec::new()));
        let mut rng = Rng::stream(45, StreamId::from_name("round"));
        let mut spot = || {
            let mut a = || 1.0 + rng.f32() * (side - 2.0);
            let at = origin.offset(Vec3::new(a(), 0.0, a()));
            WorldPos(DVec3::new(at.0.x, wood.terrain.sample(at).height_m, at.0.z))
        };
        let (mut walked, mut round) = (0, 0);
        for n in 0..200 {
            let (a, b) = (spot(), spot());
            let Ok(plain) = bare.find_path(L, a, b, near, &filter) else {
                continue;
            };
            let in_hole = |p| mesh.nearest_poly(L, p, near, &filter).is_none();
            if in_hole(a) || in_hole(b) {
                continue;
            }
            let path = mesh
                .find_path(L, a, b, near, &filter)
                .unwrap_or_else(|e| panic!("{name}, {n}: {a:?} to {b:?} is lost: {e:?}"));
            walked += 1;
            round += u32::from(path.length_m() > plain.length_m() + 0.01);
            let points: Vec<Vec3> = std::iter::once(path.pos())
                .chain(path.corners(&mesh, 4_096).iter().map(|w| w.pos))
                .map(|p| p.relative_to(origin))
                .collect();
            for w in points.windows(2) {
                let steps = ((w[1] - w[0]).length() / 0.05).ceil().max(1.0) as usize;
                for k in 0..=steps {
                    let mut p = w[0].lerp(w[1], k as f32 / steps as f32);
                    p.y = wood.terrain.sample(origin.offset(p)).height_m as f32;
                    assert!(!is_inside(&obstacles, p), "{name}, {n}: through {p:?}");
                }
            }
        }
        assert!(walked > 100 && round > 20, "{name}: {walked}, {round}");
    }
}

#[test]
fn two_cells_agree_on_a_boulder() {
    let wood = Wood::new();
    let (a, b) = (cell(0, 1), cell(1, 1));
    let (profile, config) = (AgentProfile::default(), NavBuildConfig::default());
    let filter = QueryFilter::default();
    // 4.8 m across, 0.3 m into the second cell from the edge, in the list of the first.
    let edge = wood.origin(b);
    let up = |x: f32, z: f32| {
        let at = edge.offset(Vec3::new(x, 0.0, z));
        WorldPos(DVec3::new(at.0.x, wood.terrain.sample(at).height_m, at.0.z))
    };
    let middle = a.bounds(&wood.grid).center();
    let foot = up(-0.3, 14.0).relative_to(middle);
    let y = up(-0.3, 14.0).0.y as f32;
    let turn = Quat::from_axis_angle(Vec3::Y, 0.4);
    let boulder = FoliageInstance::new(ROCK, [foot.x, y, foot.z], turn, 3.0);
    // Each cell with the lists of both; the second one's is empty.
    let bake = |c: CellId, key: i32, across: u32, lists: &[FoliageInstance]| {
        let mut input = wood.ground(c);
        input.obstacles = wood.obstacles_from(wood.origin(c), a, lists);
        bake_block(
            &input,
            wood.origin(c),
            (key, 0),
            (across, 1),
            &profile,
            &config,
        )
        .unwrap()
    };
    let mut tiles = bake(a, 0, 4, &[boulder]);
    tiles.extend(bake(b, 4, 1, &[boulder]));
    let mesh = mesh_of(tiles);
    assert_eq!(mesh.component_count(L), 1);

    let shape = wood.obstacles_from(edge, a, &[boulder]);
    let small = Vec3::new(0.05, 1.0, 0.05);
    let mut held = [0, 0];
    for ix in -60..=60 {
        for iz in -60..=60 {
            let (x, z) = (-0.3 + ix as f32 * 0.05, 14.0 + iz as f32 * 0.05);
            let at = up(x, z);
            if is_inside(&shape, at.relative_to(edge)) {
                held[usize::from(x > 0.0)] += 1;
                let on = mesh.nearest_poly(L, at, small, &filter);
                assert!(on.is_none(), "({x}, {z}) is walkable");
            }
        }
    }
    assert!(held[0] > 1_000 && held[1] > 1_000, "{held:?}");
    // Past it, across the edge, on either side: near enough to need both tiles at the hole.
    let near = Vec3::new(0.3, 2.0, 0.3);
    let path = mesh
        .find_path(L, up(-8.0, 14.0), up(8.0, 14.0), near, &filter)
        .unwrap();
    let long = path.length_m();
    assert!((16.4..20.0).contains(&long), "{long}");
}

/// A server's world of one cell with `trees`, active, its removals recorded.
struct Streamed {
    world: World,
    activation: Activation,
    // The cell stays in for as long as these live.
    _streamer: CellStreamer,
    _io: ScriptedIo,
}

impl Streamed {
    fn new(trees: &FoliageCellData) -> Streamed {
        let bytes = trees.encode();
        let kind = payload_kind_hash(FOLIAGE_KIND);
        let asset = AssetId(45);
        let mut builder = ManifestBuilder::new(GridDesc::default());
        let len = bytes.len() as u32;
        builder.add_payload(
            trees.cell,
            PayloadRecord {
                kind,
                layer: None,
                asset,
                level: 0,
                stored_bytes: len,
                raw_bytes: len,
            },
        );
        let mut io = ScriptedIo::new(3);
        io.insert(asset, 0, bytes);
        let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
        let mut activation = Activation::new(PartitionRole::Server);
        register_payload_kinds(&mut activation, GridDesc::default()).unwrap();
        activation.enable_persistence().unwrap();
        let mut world = World::new(WorldDesc::default());
        let mut streamer = CellStreamer::new(manifest, StreamConfig::default());
        streamer.set_wanted(trees.cell, true, None);
        for tick in 1..=12 {
            io.set_tick(tick);
            streamer.update(tick, &mut io, &mut activation.with_world(&mut world));
        }
        assert_eq!(streamer.state(trees.cell), CellState::Active);
        Streamed {
            world,
            activation,
            _streamer: streamer,
            _io: io,
        }
    }

    fn trees(&self) -> &FoliageInstances {
        self.world.resource().unwrap()
    }
}

#[test]
fn a_felled_tree_opens_the_way() {
    let grid = GridDesc::default();
    let c = cell(1, 1);
    let min = c.bounds(&grid).min.0;
    let origin = WorldPos(DVec3::new(min.x, 0.0, min.z));
    // Flat ground of 32 by 16 m in the cell's corner, a fence of trunks across it, and bushes, which
    // block nothing but have places in the list.
    let half = grid.leaf_size_m as f32 / 2.0;
    let tree = |kind, x: f32, z: f32| {
        FoliageInstance::new(kind, [x - half, 0.0, z - half], Quat::IDENTITY, 1.0)
    };
    let mut trees = FoliageCellData {
        cell: c,
        instances: (0..14)
            .map(|n| tree(CONIFER, 16.0, 0.4 + n as f32 * 1.15))
            .collect(),
    };
    trees
        .instances
        .extend((0..5).map(|n| tree(BUSH, 8.0, 2.0 + n as f32 * 3.0)));
    // As the cook writes a list: by type.
    trees.instances.sort_by_key(|t| t.type_index);
    let mut streamed = Streamed::new(&trees);

    let shapes = shapes();
    let prints = shapes.footprints(&grid, c, streamed.trees().live(c), &agent());
    assert_eq!(prints.len(), 14);
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 32.0, 16.0, 0.0);
    input.obstacles = prints.iter().map(|p| obstacle(p, origin)).collect();
    let config = NavBuildConfig {
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    };
    let (mut cache, level) =
        TileCache::build(&input, origin, &AgentProfile::default(), &config).unwrap();
    let mut mesh = level.into_mesh().unwrap();
    let at = |x, z| origin.offset(Vec3::new(x, 0.0, z));
    let way = |mesh: &NavMesh| {
        let near = Vec3::new(0.3, 0.5, 0.3);
        mesh.find_path(
            L,
            at(4.0, 8.0),
            at(28.0, 8.0),
            near,
            &QueryFilter::default(),
        )
    };
    assert!(way(&mesh).is_err());

    // The game fells the sixth, and tells the navmesh by the same index.
    let id = FoliageInstanceId {
        cell: c,
        index: prints[5].index,
    };
    let event = streamed.trees().removal(id).unwrap();
    let done = remove_foliage(&mut streamed.world, &mut streamed.activation, event).unwrap();
    assert_eq!(done, FoliageRemoval::Removed(1));
    let place = prints.iter().position(|p| p.index == id.index).unwrap();
    cache
        .remove_obstacle(cache.baked_obstacle(place).unwrap())
        .unwrap();
    assert!(way(&mesh).is_err());
    cache.update(&mut mesh, 8).unwrap();
    let path = way(&mesh).unwrap();
    let through = path
        .corners(&mesh, 64)
        .iter()
        .map(|w| w.pos.relative_to(origin))
        .find(|p| (p.x - 16.0).abs() < 1.0)
        .unwrap();
    assert!((through.z - (0.4 + 5.0 * 1.15)).abs() < 1.0, "{through:?}");
    // A bake of what still stands says the same.
    let left = shapes.footprints(&grid, c, streamed.trees().live(c), &agent());
    assert_eq!(left.len(), 13);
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

        let mesh = mesh_of(tiles);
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
