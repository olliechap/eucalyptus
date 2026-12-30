//! Obstacles in a bake (TERR-45): trees, rocks and carts are holes of their own shape, no automatic
//! link crosses them, a cache and a bake agree on them, and one that is taken out gives its ground
//! back in the tiles it was on and no others.

use euc_math::{det, Aabb, DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

const L: NavLayer = NavLayer(0);
const NEAR: Vec3 = Vec3 {
    x: 0.5,
    y: 0.6,
    z: 0.5,
};

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn config() -> NavBuildConfig {
    NavBuildConfig {
        voxel_size_m: 0.2,
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    }
}

fn floor(x: f32, z: f32, obstacles: Vec<Obstacle>) -> NavInput {
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, x, z, 0.0);
    input.obstacles = obstacles;
    input
}

fn trunk(x: f32, z: f32, radius: f32) -> Obstacle {
    Obstacle::Cylinder {
        center: v(x, 0.0, z),
        radius,
        height: 3.0,
    }
}

fn bake(input: &NavInput) -> BakedLevel {
    let profile = AgentProfile::default();
    bake_level(input, WorldPos::ORIGIN, &profile, &config()).unwrap()
}

fn build(input: &NavInput) -> (TileCache, NavMesh) {
    let profile = AgentProfile::default();
    let (cache, level) = TileCache::build(input, WorldPos::ORIGIN, &profile, &config()).unwrap();
    (cache, level.into_mesh().unwrap())
}

/// Whether one can stand within 2 cm of there.
fn open(mesh: &NavMesh, x: f64, z: f64) -> bool {
    mesh.nearest_poly(L, wp(x, z), v(0.02, 0.5, 0.02), &QueryFilter::default())
        .is_some()
}

fn way(mesh: &NavMesh, a: WorldPos, b: WorldPos) -> Option<f64> {
    mesh.find_path(L, a, b, NEAR, &QueryFilter::default())
        .ok()
        .map(|p| p.length_m())
}

#[test]
fn a_baked_cylinder_is_a_hole() {
    let radius = 0.6;
    let mesh = bake(&floor(32.0, 32.0, vec![trunk(10.0, 9.0, radius)]))
        .into_mesh()
        .unwrap();
    let agent = AgentProfile::default().radius_m;
    for k in 0..64 {
        let about = k as f32 / 64.0 * std::f32::consts::TAU;
        let at = |far: f32| {
            let (x, z) = (det::cos(about) * far, det::sin(about) * far);
            open(&mesh, f64::from(10.0 + x), f64::from(9.0 + z))
        };
        for part in 0..=10 {
            assert!(!at(radius * part as f32 / 10.0), "{k}, {part}");
        }
        assert!(at(radius + agent + 0.35), "{k}");
    }
    let across = way(&mesh, wp(5.0, 9.0), wp(15.0, 9.0)).unwrap();
    assert!((10.05..11.0).contains(&across), "{across}");
}

#[test]
fn a_turned_box_blocks_what_it_covers() {
    for turn in [30.0f32, -30.0] {
        let yaw_rad = turn.to_radians();
        let cart = Obstacle::Turned {
            center: v(16.0, 0.0, 14.0),
            half_x: 3.0,
            half_z: 0.5,
            yaw_rad,
            height: 1.5,
        };
        let mesh = bake(&floor(32.0, 32.0, vec![cart])).into_mesh().unwrap();
        let (sin, cos) = (det::sin(yaw_rad), det::cos(yaw_rad));
        // By its own axes: x along (cos, -sin), z along (sin, cos).
        let at = |x: f32, z: f32| {
            let (dx, dz) = (x * cos + z * sin, z * cos - x * sin);
            open(&mesh, f64::from(16.0 + dx), f64::from(14.0 + dz))
        };
        for k in -29..=29 {
            assert!(!at(k as f32 / 10.0, 0.0), "{turn}, {k}");
        }
        for side in [-1.5, 1.5] {
            assert!(at(0.0, side), "{turn}, {side}");
            // Beside its ends too: the box is not wider for being turned.
            assert!(at(2.5, side) && at(-2.5, side), "{turn}, {side}");
        }
        assert!(at(3.9, 0.0) && at(-3.9, 0.0), "{turn}");
    }
}

#[test]
fn the_same_bytes_without_obstacles() {
    for map in [test_maps::rooms(), test_maps::multi_storey()] {
        let bounds = Aabb::from_min_max(v(-1e4, -1e4, -1e4), v(1e4, 1e4, 1e4));
        let none: Vec<Obstacle> = Vec::new();
        let gathered = NavInput::gather(&[&map.input, &none], bounds);
        assert!(gathered.obstacles.is_empty());
        let bytes = |input| {
            let level = bake(input);
            encode_tiles(&level.tiles.iter().collect::<Vec<_>>())
        };
        assert!(bytes(&gathered) == bytes(&map.input));
    }
}

#[test]
fn a_bad_obstacle_is_refused() {
    let turned = |half_x, half_z, yaw_rad| Obstacle::Turned {
        center: v(9.0, 0.0, 9.0),
        half_x,
        half_z,
        yaw_rad,
        height: 1.0,
    };
    let bad = [
        trunk(f32::NAN, 8.0, 0.5),
        trunk(8.0, 8.0, -0.1),
        trunk(8.0, 8.0, f32::INFINITY),
        Obstacle::Box {
            min: v(8.0, 0.0, 8.0),
            max: v(7.0, 2.0, 9.0),
        },
        turned(1.0, -1.0, 0.0),
        turned(1.0, 1.0, f32::NAN),
    ];
    let (profile, config) = (AgentProfile::default(), config());
    for o in bad {
        let good = trunk(4.0, 4.0, 0.5);
        let own = vec![good, good, o];
        // A gathered one is not dropped on the way.
        let bounds = Aabb::from_min_max(v(-1.0, -9.0, -1.0), v(17.0, 9.0, 17.0));
        let input = NavInput::gather(&[&floor(16.0, 16.0, Vec::new()), &own], bounds);
        assert_eq!(input.obstacles.len(), 3, "{o:?}");
        let refused = |e: Option<NavError>| match e {
            Some(NavError::BadGeometry(why)) => assert!(why.contains("obstacle 2"), "{why}"),
            other => panic!("{o:?}: {other:?}"),
        };
        let at = WorldPos::ORIGIN;
        refused(bake_level(&input, at, &profile, &config).err());
        refused(bake_tile(&input, at, 0, 0, &profile, &config).err());
        refused(bake_block(&input, at, (0, 0), (1, 1), &profile, &config).err());
        refused(TileCache::build(&input, at, &profile, &config).err());
    }
}

#[test]
fn no_link_crosses_a_baked_obstacle() {
    let mut config = config();
    config.auto_links = AutoLinkConfig {
        drops: true,
        jumps: true,
        mantles: true,
        climbs: true,
        ..config.auto_links
    };
    let profile = AgentProfile::default();
    // Flat ground with a row of trunks from wall to wall, near enough that nobody passes; and a
    // ditch 1.5 m wide in another part, which can be jumped.
    let links = |obstacles: Vec<Obstacle>, ditch: bool| {
        let mut input = NavInput::default();
        if ditch {
            input.geometry.add_floor(0.0, 0.0, 16.0, 15.0, 0.0);
            input.geometry.add_floor(0.0, 16.5, 16.0, 32.0, 0.0);
        } else {
            input.geometry.add_floor(0.0, 0.0, 16.0, 32.0, 0.0);
        }
        input.obstacles = obstacles;
        let level = bake_level(&input, WorldPos::ORIGIN, &profile, &config).unwrap();
        let (_, cached) = TileCache::build(&input, WorldPos::ORIGIN, &profile, &config).unwrap();
        let count = |level: &BakedLevel| level.tiles.iter().map(|t| t.links().len()).sum::<usize>();
        assert_eq!(count(&level), count(&cached));
        count(&level)
    };
    let row = |z: f32| {
        (0..20)
            .map(|k| trunk(0.4 + k as f32 * 0.8, z, 0.25))
            .collect()
    };
    assert_eq!(links(row(8.0), false), 0);
    let free = links(Vec::new(), true);
    assert!(free > 0);
    // The trunks stand apart from the ditch, and then in it.
    assert_eq!(links(row(6.0), true), free);
    assert_eq!(links(row(15.75), true), 0);
}

#[test]
fn a_trunk_under_a_deck_leaves_its_links() {
    let mut config = config();
    config.auto_links.drops = true;
    let profile = AgentProfile::default();
    // A deck 3.5 m up over half of the ground, and trunks along its edge, on the ground.
    let links = |obstacles: Vec<Obstacle>| {
        let mut input = floor(16.0, 32.0, obstacles);
        input.geometry.add_floor(0.0, 0.0, 16.0, 14.0, 3.5);
        let level = bake_level(&input, WorldPos::ORIGIN, &profile, &config).unwrap();
        let all = level.tiles.iter().flat_map(|t| t.links().to_vec());
        all.map(|l| (l.start, l.end)).collect::<Vec<_>>()
    };
    let row = |z: f32, height| -> Vec<Obstacle> {
        let center = |k: i32| v(0.4 + k as f32 * 0.8, 0.0, z);
        let radius = 0.25;
        (0..20)
            .map(|k| Obstacle::Cylinder {
                center: center(k),
                radius,
                height,
            })
            .collect()
    };
    let free = links(Vec::new());
    assert!(free.len() > 3);
    for z in [12.0, 13.5] {
        assert!(links(row(z, 3.0)) == free, "{z}");
    }
    // Trunks that come up through it do stand in the way, and so do those where one would land.
    assert_eq!(links(row(14.0, 6.0)), []);
    assert_eq!(links(row(14.6, 3.0)), []);
}

#[test]
fn a_place_counts_after_the_gathering() {
    let (outside, inside) = (trunk(40.0, 8.0, 0.5), trunk(8.0, 8.0, 0.5));
    let mine = vec![outside, inside];
    let ground = floor(16.0, 16.0, Vec::new());
    let bounds = Aabb::from_min_max(v(-1.0, -9.0, -1.0), v(17.0, 9.0, 17.0));
    let input = NavInput::gather(&[&ground, &mine], bounds);
    assert_eq!(input.obstacles, [inside]);
    let (mut cache, mut mesh) = build(&input);
    let bare = build(&ground).1.to_bytes();
    assert!(mesh.to_bytes() != bare);
    // Not at 1, its place in the list before.
    assert_eq!(cache.baked_obstacle(1), None);
    let id = cache.baked_obstacle(0).unwrap();
    cache.remove_obstacle(id).unwrap();
    cache.update(&mut mesh, 4).unwrap();
    assert!(mesh.to_bytes() == bare);
}

#[test]
fn a_baked_obstacle_goes_and_comes_back() {
    let trees = vec![
        trunk(10.0, 9.0, 0.6),
        trunk(22.0, 20.0, 0.6),
        trunk(15.8, 26.0, 0.6),
    ];
    let (mut cache, mut mesh) = build(&floor(32.0, 32.0, trees.clone()));
    let ids: Vec<_> = (0..3).map(|i| cache.baked_obstacle(i).unwrap()).collect();
    assert_eq!(cache.baked_obstacle(3), None);
    assert_eq!(cache.dirty_count(), 0);
    let closed =
        |mesh: &NavMesh| [(10.0, 9.0), (22.0, 20.0), (15.8, 26.0)].map(|(x, z)| !open(mesh, x, z));
    assert_eq!(closed(&mesh), [true; 3]);

    // The one on the edge of two tiles, then one in the middle.
    cache.remove_obstacle(ids[2]).unwrap();
    assert_eq!(cache.update(&mut mesh, 16).unwrap().len(), 2);
    assert_eq!(closed(&mesh), [true, true, false]);
    cache.remove_obstacle(ids[0]).unwrap();
    assert_eq!(cache.update(&mut mesh, 16).unwrap().len(), 1);
    assert_eq!(closed(&mesh), [false, true, false]);
    assert_eq!(cache.baked_obstacle(0), None);
    assert_eq!(cache.baked_obstacle(1), Some(ids[1]));
    assert!(cache.remove_obstacle(ids[0]).is_err());

    let again = cache.add_obstacle(trees[0]);
    cache.add_obstacle(trees[2]);
    cache.update(&mut mesh, 16).unwrap();
    assert_eq!(closed(&mesh), [true; 3]);
    // One that the game added is not one of the bake's.
    assert_eq!(cache.baked_obstacle(0), None);
    assert!(!ids.contains(&again));
    assert_eq!(cache.baked_obstacle(again.0 as usize - 1), None);
}

#[test]
fn a_covered_tile_comes_back() {
    let lid = Obstacle::Box {
        min: v(14.0, 0.0, -2.0),
        max: v(34.0, 3.0, 18.0),
    };
    let input = floor(48.0, 16.0, vec![lid]);
    assert_eq!(bake(&input).tiles.len(), 2);
    let (mut cache, mut mesh) = build(&input);
    assert_eq!((cache.tile_count(), mesh.tiles().count()), (3, 2));
    let (a, b) = (wp(4.0, 8.0), wp(44.0, 8.0));
    assert!(open(&mesh, 12.0, 8.0) && open(&mesh, 36.0, 8.0));
    assert_eq!(way(&mesh, a, b), None);
    cache
        .remove_obstacle(cache.baked_obstacle(0).unwrap())
        .unwrap();
    cache.update(&mut mesh, 16).unwrap();
    assert_eq!(mesh.tiles().count(), 3);
    assert!(open(&mesh, 24.0, 8.0));
    let across = way(&mesh, a, b).unwrap();
    assert!((across - 40.0).abs() < 0.1, "{across}");
}

#[test]
fn a_cache_and_a_bake_agree() {
    let mut input = test_maps::medium_level(1).input;
    let mut rng = Rng::stream(45, StreamId::from_name("obstacles"));
    for n in 0..60 {
        let center = v(rng.f32() * 90.0, 0.0, rng.f32() * 90.0);
        input.obstacles.push(match n % 2 {
            0 => trunk(center.x, center.z, 0.2 + rng.f32()),
            _ => Obstacle::Turned {
                center,
                half_x: rng.f32() * 3.0,
                half_z: rng.f32(),
                yaw_rad: rng.f32() * 6.0,
                height: 2.0,
            },
        });
    }
    let level = bake(&input);
    let profile = AgentProfile::default();
    let (_, cached) = TileCache::build(&input, WorldPos::ORIGIN, &profile, &config()).unwrap();
    let bytes = |level: &BakedLevel| encode_tiles(&level.tiles.iter().collect::<Vec<_>>());
    assert!(bytes(&level) == bytes(&cached));
    let mut plain = input.clone();
    plain.obstacles.clear();
    assert!(bytes(&level) != bytes(&bake(&plain)));
}

#[test]
fn only_its_tiles_are_rebuilt() {
    // 4,000 posts over 8 by 8 tiles, 2 m apart.
    let posts: Vec<Obstacle> = (0..4_000)
        .map(|n| {
            trunk(
                1.0 + (n % 64) as f32 * 2.0,
                1.0 + (n / 64) as f32 * 2.0,
                0.1,
            )
        })
        .collect();
    let (mut cache, mut mesh) = build(&floor(128.0, 128.0, posts));
    assert_eq!(cache.tile_count(), 64);
    let keys = |tiles: Vec<NavTileKey>| {
        let mut all: Vec<(i32, i32)> = tiles.iter().map(|k| (k.x, k.z)).collect();
        all.sort_unstable();
        all
    };
    // In the middle of tile (1, 2): the post at (21, 41).
    let id = cache.baked_obstacle(20 * 64 + 10).unwrap();
    cache.remove_obstacle(id).unwrap();
    assert_eq!(keys(cache.update(&mut mesh, 64).unwrap()), [(1, 2)]);
    // Across an edge, from tile (3, 3) to (4, 3): both.
    let id = cache.baked_obstacle(28 * 64 + 28).unwrap();
    let was = *cache.obstacles().find(|(i, _)| *i == id).unwrap().1;
    assert_eq!(was, trunk(57.0, 57.0, 0.1));
    cache.move_obstacle(id, trunk(72.0, 56.0, 0.1)).unwrap();
    assert_eq!(keys(cache.update(&mut mesh, 64).unwrap()), [(3, 3), (4, 3)]);
    assert!(open(&mesh, 57.0, 57.0) && !open(&mesh, 72.0, 56.0));
    // And it is gone from where it was: only its new tile knows it.
    cache.remove_obstacle(id).unwrap();
    assert_eq!(keys(cache.update(&mut mesh, 64).unwrap()), [(4, 3)]);
    assert!(open(&mesh, 72.0, 56.0));
}
