//! Bakes of real geometry: rooms, ramps, stairs, doors, several levels and several tiles,
//! with property checks that paths stay on the mesh and raycasts agree with paths.

use std::sync::Arc;
use std::time::Instant;

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::test_maps::{self, TestMap};
use euc_nav_build::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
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

fn input(geometry: NavGeometry) -> NavInput {
    NavInput {
        geometry,
        ..NavInput::default()
    }
}

fn mesh_of(input: &NavInput, config: &NavBuildConfig) -> NavMesh {
    bake_level(input, WorldPos::ORIGIN, &AgentProfile::default(), config)
        .unwrap()
        .into_mesh()
        .unwrap()
}

const NEAR: Vec3 = Vec3 {
    x: 0.5,
    y: 0.6,
    z: 0.5,
};
const L: NavLayer = NavLayer(0);

/// A 20 m ground floor; a deck at 3 m over its west part; a walkable ramp up to the deck at
/// the south edge and a too-steep one at the north edge.
fn two_levels() -> NavGeometry {
    let mut geo = NavGeometry::default();
    geo.add_floor(0.0, 0.0, 20.0, 20.0, 0.0);
    geo.add_box(v(0.0, 2.8, 0.0), v(8.0, 3.0, 20.0));
    geo.add_quad(
        v(8.0, 3.0, 0.0),
        v(8.0, 3.0, 4.0),
        v(16.0, 0.0, 4.0),
        v(16.0, 0.0, 0.0),
    );
    geo.add_quad(
        v(8.0, 3.0, 16.0),
        v(8.0, 3.0, 20.0),
        v(9.5, 0.0, 20.0),
        v(9.5, 0.0, 16.0),
    );
    geo
}

/// Components among ground-floor polygons (tops of walls and pillars are islands).
fn floor_components(mesh: &NavMesh) -> usize {
    let f = QueryFilter::default();
    let mut reps: Vec<PolyRef> = Vec::new();
    for tile in mesh.tiles() {
        for poly in tile.polys() {
            let pts = tile.poly_points(poly);
            if pts.iter().any(|p| p.y > 0.5) {
                continue;
            }
            let c = pts.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / pts.len() as f32);
            let Some((r, _)) = mesh.nearest_poly(L, tile.origin().offset(c), NEAR, &f) else {
                continue;
            };
            if !reps.iter().any(|q| mesh.may_reach(*q, r)) {
                reps.push(r);
            }
        }
    }
    reps.len()
}

fn check_polys(mesh: &NavMesh) {
    for tile in mesh.tiles() {
        for poly in tile.polys() {
            let pts = tile.poly_points(poly);
            assert!((3..=6).contains(&pts.len()));
            for i in 0..pts.len() {
                let (a, b, c) = (pts[i], pts[(i + 1) % pts.len()], pts[(i + 2) % pts.len()]);
                let side = (b.z - a.z) * (c.x - a.x) - (b.x - a.x) * (c.z - a.z);
                assert!(
                    side >= -1e-4,
                    "polygon is not convex in the runtime winding: {pts:?}"
                );
            }
        }
    }
}

#[test]
fn two_levels_keep_both_decks_and_drop_the_steep_ramp() {
    for partition in [RegionPartition::Watershed, RegionPartition::Monotone] {
        let cfg = NavBuildConfig {
            partition,
            ..config()
        };
        let mesh = mesh_of(&input(two_levels()), &cfg);
        check_polys(&mesh);
        let f = QueryFilter::default();
        let (deck, on_deck) = mesh.nearest_poly(L, wp(4.0, 3.0, 10.0), NEAR, &f).unwrap();
        let (under, below) = mesh.nearest_poly(L, wp(4.0, 0.0, 10.0), NEAR, &f).unwrap();
        assert!((on_deck.0.y - 3.0).abs() < 0.2, "{on_deck:?}");
        assert!(below.0.y.abs() < 0.2, "{below:?}");
        assert!(mesh.may_reach(deck, under));
        assert!(mesh
            .nearest_poly(L, wp(8.75, 1.5, 18.0), v(0.3, 0.3, 0.3), &f)
            .is_none());
        let (_, mid) = mesh.nearest_poly(L, wp(12.0, 1.5, 2.0), NEAR, &f).unwrap();
        assert!((mid.0.y - 1.5).abs() < 0.2, "{mid:?}");
        let path = mesh
            .find_path(L, wp(18.0, 0.0, 18.0), wp(4.0, 3.0, 18.0), NEAR, &f)
            .unwrap();
        let pts = path.waypoints();
        assert!((pts[pts.len() - 1].pos.0.y - 3.0).abs() < 0.2);
        assert!(
            pts.iter().any(|p| p.pos.0.z < 4.5 && p.pos.0.x > 8.0),
            "{pts:?}"
        );
        assert!(path.length_m() > 25.0);
    }
}

#[test]
fn paths_go_round_obstacles_and_keep_the_radius() {
    let mut geo = NavGeometry::default();
    geo.add_floor(0.0, 0.0, 20.0, 20.0, 0.0);
    geo.add_box(v(8.0, 0.0, 4.0), v(12.0, 1.5, 16.0));
    let origin = wp(1000.0, 50.0, -2000.0);
    let mesh = bake_level(&input(geo), origin, &AgentProfile::default(), &config())
        .unwrap()
        .into_mesh()
        .unwrap();
    let from = origin.offset(v(10.0, 0.0, 1.0));
    let to = origin.offset(v(10.0, 0.0, 19.0));
    let f = QueryFilter::default();
    let path = mesh.find_path(L, from, to, NEAR, &f).unwrap();
    let pts: Vec<Vec3> = path
        .waypoints()
        .iter()
        .map(|p| p.pos.relative_to(origin))
        .collect();
    for leg in pts.windows(2) {
        for k in 0..=20 {
            let p = leg[0].lerp(leg[1], k as f32 / 20.0);
            let inside = p.x > 8.0 - 0.3 && p.x < 12.0 + 0.3 && p.z > 4.0 - 0.3 && p.z < 16.0 + 0.3;
            assert!(!inside, "{p:?} in {pts:?}");
        }
    }
    let len = path.length_m();
    assert!(len > 18.0 && len < 24.0, "{len}");
    let (top, _) = mesh
        .nearest_poly(L, origin.offset(v(10.0, 1.5, 10.0)), NEAR, &f)
        .unwrap();
    let (start, _) = mesh.nearest_poly(L, from, NEAR, &f).unwrap();
    assert!(!mesh.may_reach(top, start));
}

#[test]
fn radius_and_height_shape_the_mesh() {
    let mut geo = NavGeometry::default();
    geo.add_floor(0.0, 0.0, 10.0, 10.0, 0.0);
    geo.add_floor(3.0, 3.0, 7.0, 7.0, 1.2);
    let mesh = mesh_of(&input(geo), &config());
    let f = QueryFilter::default();
    assert!(mesh
        .nearest_poly(L, wp(5.0, 0.0, 5.0), v(0.3, 0.3, 0.3), &f)
        .is_none());
    assert!(mesh
        .nearest_poly(L, wp(0.1, 0.0, 5.0), v(0.2, 0.3, 0.2), &f)
        .is_none());
    assert!(mesh
        .nearest_poly(L, wp(0.8, 0.0, 5.0), v(0.2, 0.3, 0.2), &f)
        .is_some());
}

#[test]
fn rooms_join_through_doorways() {
    let map = test_maps::rooms();
    let mesh = mesh_of(&map.input, &config());
    check_polys(&mesh);
    let f = QueryFilter::default();
    let path = mesh
        .find_path(L, wp(2.0, 0.0, 8.0), wp(28.0, 0.0, 8.0), NEAR, &f)
        .unwrap();
    let pts = path.waypoints();
    // Through the first doorway (z 4.2 to 5.8 at x 10) and the second (z 1 to 2.6 at x 20).
    let crosses = |x: f64, lo: f64, hi: f64| {
        pts.windows(2).any(|w| {
            let (a, b) = (w[0].pos.0, w[1].pos.0);
            if (a.x - x) * (b.x - x) > 0.0 || (a.x - b.x).abs() < 1e-9 {
                return false;
            }
            let t = (x - a.x) / (b.x - a.x);
            let z = a.z + (b.z - a.z) * t;
            z > lo && z < hi
        })
    };
    assert!(crosses(10.0, 4.2, 5.8), "{pts:?}");
    assert!(crosses(20.0, 1.0, 2.6), "{pts:?}");
    assert_eq!(floor_components(&mesh), 1);
}

/// Height of the multi-storey map's walkable surface at (x, z), the highest below `y + 0.5`.
fn storey_height(x: f32, z: f32, y: f32) -> Option<f32> {
    let mut best: Option<f32> = None;
    let mut cand = |h: f32| {
        if h <= y + 0.5 && best.is_none_or(|b| h > b) {
            best = Some(h);
        }
    };
    cand(0.0);
    if (12.0..=20.0).contains(&x) {
        cand(3.0);
    }
    if (7.2..12.0).contains(&x) && (8.0..=10.5).contains(&z) {
        cand(0.25 * (((x - 7.2) / 0.4).floor() + 1.0));
    }
    if (0.0..=12.0).contains(&x) && (0.5..=3.0).contains(&z) {
        cand(x * 0.25);
    }
    best
}

#[test]
fn storeys_join_by_stairs_and_ramp_and_heights_follow_the_surface() {
    let map = test_maps::multi_storey();
    let cfg = NavBuildConfig {
        voxel_size_m: 0.1,
        detail_sample_dist_m: 0.3,
        ..config()
    };
    let mesh = mesh_of(&map.input, &cfg);
    check_polys(&mesh);
    let f = QueryFilter::default();
    let up = mesh
        .find_path(L, wp(-4.0, 0.0, 6.0), wp(18.0, 3.0, 6.0), NEAR, &f)
        .unwrap();
    assert!((up.target().0.y - 3.0).abs() < 0.2);
    // Without the ramp area the stairs still join the floors.
    let stairs_only = NavInput {
        volumes: vec![AreaVolume {
            min: v(0.0, -1.0, 0.5),
            max: v(11.5, 4.0, 3.0),
            area: AreaId::NULL,
        }],
        ..map.input.clone()
    };
    let m2 = mesh_of(&stairs_only, &cfg);
    let path = m2
        .find_path(L, wp(-4.0, 0.0, 6.0), wp(18.0, 3.0, 6.0), NEAR, &f)
        .unwrap();
    assert!(path
        .waypoints()
        .iter()
        .any(|w| w.pos.0.z > 7.5 && w.pos.0.x > 6.0 && w.pos.0.x < 13.0));
    // Detail heights: on the ramp within 0.1 m, on stairs within the 0.2 m the spec asks.
    let mut rng = Rng::stream(5, StreamId::from_name("heights"));
    let mut worst_ramp = 0.0f32;
    let mut worst_stairs = 0.0f32;
    for _ in 0..400 {
        let (poly, p) = mesh
            .random_point(L, wp(8.0, 1.0, 6.0), 8.0, &f, &mut rng)
            .unwrap();
        let (x, z) = (p.0.x as f32, p.0.z as f32);
        let y = mesh.poly_height(poly, p).unwrap() as f32;
        let Some(truth) = storey_height(x, z, y) else {
            continue;
        };
        let err = (y - truth).abs();
        if (1.0..11.0).contains(&x) && (1.0..2.5).contains(&z) {
            worst_ramp = worst_ramp.max(err);
        }
        if (7.6..11.6).contains(&x) && (8.6..10.0).contains(&z) {
            worst_stairs = worst_stairs.max(err);
        }
    }
    assert!(worst_ramp <= 0.1, "ramp error {worst_ramp}");
    assert!(worst_stairs <= 0.2, "stairs error {worst_stairs}");
}

#[test]
fn tiles_stitch_into_one_mesh_and_come_and_go() {
    let map = test_maps::rooms();
    let small = NavBuildConfig {
        tile_size_m: 6.0,
        ..config()
    };
    let level = bake_level(
        &map.input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &small,
    )
    .unwrap();
    assert!(level.stats.tiles >= 10, "{:?}", level.stats);
    let mut mesh = level.into_mesh().unwrap();
    check_polys(&mesh);
    assert_eq!(floor_components(&mesh), 1);
    let f = QueryFilter::default();
    let single = mesh_of(
        &map.input,
        &NavBuildConfig {
            tile_size_m: 32.0,
            ..config()
        },
    );
    let (from, to) = (wp(2.0, 0.0, 8.0), wp(28.0, 0.0, 8.0));
    let tiled = mesh.find_path(L, from, to, NEAR, &f).unwrap();
    let whole = single.find_path(L, from, to, NEAR, &f).unwrap();
    assert!(
        (tiled.length_m() - whole.length_m()).abs() < 0.5,
        "{} vs {}",
        tiled.length_m(),
        whole.length_m()
    );
    // Pull a tile on the way out: the path breaks; put it back and it mends.
    let key = NavTileKey {
        x: 1,
        z: 0,
        layer: L,
    };
    let tile = mesh.remove_tile(key).unwrap();
    assert!(!tiled.is_valid(&mesh));
    assert!(mesh.find_path(L, from, to, NEAR, &f).is_err());
    mesh.add_tile(tile).unwrap();
    assert!(mesh.find_path(L, from, to, NEAR, &f).is_ok());
    // Saved and loaded, the tiles are the same.
    let loaded = NavMesh::from_bytes(&mesh.to_bytes()).unwrap();
    for t in mesh.tiles() {
        assert_eq!(
            loaded.tile(t.key()).map(NavTile::content_hash),
            Some(t.content_hash())
        );
    }
}

#[test]
fn bakes_are_deterministic() {
    let map = test_maps::maze(3, 6);
    let a = bake_level(
        &map.input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
    let b = bake_level(
        &map.input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
    let ha: Vec<u64> = a.tiles.iter().map(NavTile::content_hash).collect();
    let hb: Vec<u64> = b.tiles.iter().map(NavTile::content_hash).collect();
    assert_eq!(ha, hb);
}

#[test]
fn bake_is_identical_twice() {
    // Every tile's saved `.mnav` bytes match across two bakes of the same input.
    let map = test_maps::rooms();
    let bake = || {
        bake_level(
            &map.input,
            WorldPos::ORIGIN,
            &AgentProfile::default(),
            &config(),
        )
        .unwrap()
        .into_mesh()
        .unwrap()
        .to_bytes()
    };
    let first = bake();
    assert!(!first.is_empty());
    assert_eq!(first, bake());
}

#[test]
fn doors_gate_links_and_obstacles_carve_doorways() {
    // Two rooms; the wall between them has a doorway at z 4..6 and no other way through.
    let mut map = TestMap::default();
    let mut g = NavGeometry::default();
    g.add_floor(0.0, 0.0, 20.0, 10.0, 0.0);
    for (a, b) in [
        (v(9.85, 0.0, 0.0), v(10.15, 3.0, 4.0)),
        (v(9.85, 0.0, 6.0), v(10.15, 3.0, 10.0)),
    ] {
        g.add_box(a, b);
        map.solids.push((a, b));
    }
    map.input.geometry = g;
    let profile = AgentProfile::default();
    let (mut cache, level) =
        TileCache::build(&map.input, WorldPos::ORIGIN, &profile, &config()).unwrap();
    let mut mesh = level.into_mesh().unwrap();
    let f = QueryFilter::default();
    let (from, to) = (wp(2.0, 0.0, 2.0), wp(18.0, 0.0, 2.0));
    let open = mesh.find_path(L, from, to, NEAR, &f).unwrap();
    // The door shuts: a box carves the doorway.
    let door = cache.add_obstacle(Obstacle::Box {
        min: v(9.8, 0.0, 3.9),
        max: v(10.2, 2.5, 6.1),
    });
    assert!(cache.dirty_count() > 0);
    let rebuilt = cache.update(&mut mesh, 16).unwrap();
    assert!(!rebuilt.is_empty());
    assert!(!open.is_valid(&mesh), "the old corridor goes stale");
    assert_eq!(
        mesh.find_path(L, from, to, NEAR, &f),
        Err(PathFailure::Unreachable)
    );
    // An off-mesh door link with a gate joins them while its gate is open.
    let mut link = NavLink::new(
        NavLinkKind::Door,
        wp(9.2, 0.0, 5.0),
        wp(10.8, 0.0, 5.0),
        true,
    );
    link.gate = Some(GateId(1));
    let id = mesh.add_link(L, link).unwrap();
    assert!(mesh.link_ends(id).is_some());
    assert!(mesh.find_path(L, from, to, NEAR, &f).is_ok());
    mesh.set_gate_open(GateId(1), false);
    assert!(mesh.find_path(L, from, to, NEAR, &f).is_err());
    mesh.remove_link(id).unwrap();
    // The door opens again.
    cache.remove_obstacle(door).unwrap();
    cache.update(&mut mesh, 16).unwrap();
    let again = mesh.find_path(L, from, to, NEAR, &f).unwrap();
    assert!((again.length_m() - open.length_m()).abs() < 0.5);
    // A crate in the open room carves a hole that paths go round.
    let crate_id = cache.add_obstacle(Obstacle::Cylinder {
        center: v(5.0, 0.0, 2.0),
        radius: 1.0,
        height: 1.5,
    });
    cache.update(&mut mesh, 16).unwrap();
    assert!(mesh
        .nearest_poly(L, wp(5.0, 0.0, 2.0), v(0.2, 0.5, 0.2), &f)
        .is_none());
    let round = mesh
        .find_path(L, wp(2.0, 0.0, 2.0), wp(8.0, 0.0, 2.0), NEAR, &f)
        .unwrap();
    assert!(round.length_m() > 6.2);
    cache.remove_obstacle(crate_id).unwrap();
    assert!(cache.remove_obstacle(crate_id).is_err());
}

#[test]
fn auto_links_find_drops_and_jumps() {
    let mut g = NavGeometry::default();
    // A 2 m high platform with a drop to the floor on its east side.
    g.add_floor(0.0, 0.0, 30.0, 10.0, 0.0);
    g.add_box(v(0.0, 0.0, 0.0), v(8.0, 2.0, 10.0));
    // Two platforms 1 m apart over nothing.
    g.add_box(v(0.0, 0.0, 14.0), v(8.0, 0.2, 20.0));
    g.add_box(v(9.0, 0.0, 14.0), v(17.0, 0.2, 20.0));
    let cfg = NavBuildConfig {
        auto_links: AutoLinkConfig {
            drops: true,
            jumps: true,
            ..AutoLinkConfig::default()
        },
        ..config()
    };
    let level = bake_level(&input(g), WorldPos::ORIGIN, &AgentProfile::default(), &cfg).unwrap();
    assert!(level.stats.auto_links > 0);
    let mesh = level.into_mesh().unwrap();
    let kinds: Vec<NavLinkKind> = mesh.links().filter(|l| l.2).map(|l| l.1.kind).collect();
    assert!(kinds.contains(&NavLinkKind::Drop), "{kinds:?}");
    assert!(kinds.contains(&NavLinkKind::Jump), "{kinds:?}");
    let f = QueryFilter::default();
    let down = mesh
        .find_path(L, wp(3.0, 2.0, 5.0), wp(20.0, 0.0, 5.0), NEAR, &f)
        .unwrap();
    assert!(down.waypoints().iter().any(|w| matches!(
        w.kind,
        WaypointKind::LinkStart {
            kind: NavLinkKind::Drop,
            ..
        }
    )));
    let across = mesh
        .find_path(L, wp(3.0, 0.2, 17.0), wp(14.0, 0.2, 17.0), NEAR, &f)
        .unwrap();
    assert!(across.waypoints().iter().any(|w| matches!(
        w.kind,
        WaypointKind::LinkStart {
            kind: NavLinkKind::Jump,
            ..
        }
    )));
    // Drops are one way.
    assert!(mesh
        .find_path(L, wp(20.0, 0.0, 5.0), wp(3.0, 2.0, 5.0), NEAR, &f)
        .is_err());
}

/// Every point along a path lies on the mesh, consecutive corridor polygons are joined, and
/// the cost is at least the straight line.
#[test]
fn property_paths_stay_on_mesh_and_rays_agree() {
    let map = test_maps::maze(11, 7);
    let mesh = mesh_of(&map.input, &config());
    let f = QueryFilter::default();
    let mut rng = Rng::stream(9, StreamId::from_name("pairs"));
    let centre = wp(10.5, 0.0, 10.5);
    let mut checked = 0;
    for _ in 0..300 {
        let (pa, a) = mesh.random_point(L, centre, 12.0, &f, &mut rng).unwrap();
        let (_, b) = mesh.random_point(L, centre, 12.0, &f, &mut rng).unwrap();
        let Ok((path, cost, partial)) =
            mesh.find_path_to(L, a, &PathGoal::Point(b), NEAR, &f, None)
        else {
            continue;
        };
        assert!(!partial);
        checked += 1;
        assert!(
            f64::from(cost) + 1e-3 >= a.distance(b) * 0.999,
            "{cost} < {}",
            a.distance(b)
        );
        for pair in path.polys().windows(2) {
            assert!(mesh.neighbours(pair[0]).contains(&pair[1]));
        }
        for w in path.waypoints().windows(2) {
            for k in 0..=8 {
                let p = WorldPos(DVec3::new(
                    w[0].pos.0.x + (w[1].pos.0.x - w[0].pos.0.x) * f64::from(k) / 8.0,
                    w[0].pos.0.y + (w[1].pos.0.y - w[0].pos.0.y) * f64::from(k) / 8.0,
                    w[0].pos.0.z + (w[1].pos.0.z - w[0].pos.0.z) * f64::from(k) / 8.0,
                ));
                let hit = mesh.nearest_poly(L, p, v(0.05, 0.5, 0.05), &f);
                assert!(hit.is_some(), "path leaves the mesh at {p:?}");
            }
        }
        let ray = mesh.raycast(pa, a, b, &f).unwrap();
        if !ray.hit {
            assert!(
                (path.length_m() - a.distance(b)).abs() < 0.05,
                "clear ray but bent path"
            );
        }
    }
    assert!(checked > 200);
}

#[test]
fn crowd_crosses_baked_rooms_without_leaving_the_mesh() {
    let map = test_maps::rooms();
    let mesh = mesh_of(&map.input, &config());
    let mut crowd = Crowd::new(CrowdConfig::default());
    let mut requests = PathRequests::new();
    let mut ids = Vec::new();
    for i in 0..6 {
        let z = 2.0 + f64::from(i);
        let a = crowd
            .add_agent(&mesh, wp(2.0, 0.0, z), CrowdAgentParams::default())
            .unwrap();
        crowd
            .set_target(a, MoveTarget::Point(wp(28.0, 0.0, 9.0 - f64::from(i))))
            .unwrap();
        ids.push(a);
    }
    let f = QueryFilter::default();
    let mut min_gap = f64::MAX;
    for _ in 0..60 * 30 {
        requests.update(&mesh, &PathBudget::default());
        crowd.update(&mesh, &mut requests, 1.0 / 60.0);
        for (i, a) in ids.iter().enumerate() {
            let p = crowd.agent(*a).unwrap().position();
            assert!(
                mesh.nearest_poly(L, p, v(0.05, 0.5, 0.05), &f).is_some(),
                "{p:?}"
            );
            for b in &ids[i + 1..] {
                let q = crowd.agent(*b).unwrap().position();
                min_gap = min_gap.min(p.distance(q));
            }
        }
    }
    let arrived = ids
        .iter()
        .filter(|a| crowd.agent(**a).unwrap().state() == AgentState::Arrived)
        .count();
    assert_eq!(arrived, ids.len());
    assert!(min_gap > 0.8 * 0.95 - 0.1, "agents overlapped: {min_gap}");
}

/// Bake and query timings on the medium level. Run with
/// `cargo test -p euc_nav_build --release -- --ignored --nocapture medium`.
#[test]
#[ignore]
#[allow(clippy::disallowed_methods)] // Reports wall-clock timings to a person; asserts nothing on them.
fn medium_level_performance() {
    let map = test_maps::medium_level(1);
    let cfg = NavBuildConfig::default();
    let t = Instant::now();
    let level = bake_level(&map.input, WorldPos::ORIGIN, &AgentProfile::default(), &cfg).unwrap();
    let bake = t.elapsed();
    let stats = level.stats;
    let mesh = level.into_mesh().unwrap();
    let f = QueryFilter::default();
    let mut rng = Rng::stream(2, StreamId::from_name("bench"));
    let mut pairs = Vec::new();
    while pairs.len() < 1000 {
        let (_, a) = mesh
            .random_point(L, wp(48.0, 0.0, 48.0), 60.0, &f, &mut rng)
            .unwrap();
        let (_, b) = mesh
            .random_point(L, wp(48.0, 0.0, 48.0), 60.0, &f, &mut rng)
            .unwrap();
        pairs.push((a, b));
    }
    let t = Instant::now();
    let mut ok = 0;
    let mut length = 0.0;
    for (a, b) in &pairs {
        if let Ok(p) = mesh.find_path(L, *a, *b, NEAR, &f) {
            ok += 1;
            length += p.length_m();
        }
    }
    let query = t.elapsed();
    let t = Instant::now();
    for (a, b) in &pairs {
        let _ = mesh.nearest_poly(L, *a, NEAR, &f);
        let _ = mesh.nearest_poly(L, *b, NEAR, &f);
    }
    let nearest = t.elapsed();
    println!(
        "medium level: {} tiles, {} polys, {} verts, {} detail tris, {} regions ({} split), {} dropped contours",
        stats.tiles, stats.polys, stats.verts, stats.detail_tris, stats.regions, stats.split_regions, stats.dropped_contours
    );
    println!(
        "bake: {:.1} ms ({:.1} ms per tile)",
        bake.as_secs_f64() * 1e3,
        bake.as_secs_f64() * 1e3 / stats.tiles as f64
    );
    println!(
        "paths: {ok}/1000 found, mean {:.1} m, {:.1} us per query",
        length / f64::from(ok.max(1)),
        query.as_secs_f64() * 1e6 / 1000.0
    );
    println!(
        "nearest_poly: {:.2} us per query",
        nearest.as_secs_f64() * 1e6 / 2000.0
    );
    let mut cache_input = map.input.clone();
    cache_input.links.clear();
    let (mut cache, level) = TileCache::build(
        &cache_input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &cfg,
    )
    .unwrap();
    let mut mesh = level.into_mesh().unwrap();
    cache.add_obstacle(Obstacle::Cylinder {
        center: v(70.0, 0.0, 70.0),
        radius: 1.0,
        height: 2.0,
    });
    let n = cache.dirty_count();
    let t = Instant::now();
    cache.update(&mut mesh, 64).unwrap();
    println!(
        "obstacle carve: {:.2} ms per tile ({n} tiles)",
        t.elapsed().as_secs_f64() * 1e3 / n as f64
    );
    let _ = Arc::new(());
}

#[test]
fn bake_block_is_bake_level_with_a_key_base() {
    // A 32 m floor with a wall and a raised slab: four 16 m tiles.
    let mut geometry = NavGeometry::default();
    geometry.add_floor(0.0, 0.0, 32.0, 32.0, 0.0);
    geometry.add_box(v(10.0, 0.0, 4.0), v(11.0, 3.0, 20.0));
    geometry.add_box(v(20.0, 0.0, 20.0), v(26.0, 0.3, 26.0));
    let input = input(geometry);
    let profile = AgentProfile::default();
    let level = bake_level(&input, WorldPos::ORIGIN, &profile, &config()).unwrap();
    assert_eq!(level.tiles.len(), 4);
    let bytes = |tiles: &[NavTile]| encode_tiles(&tiles.iter().collect::<Vec<_>>());

    // The same block from the same corner is the same tiles.
    let block = bake_block(
        &input,
        WorldPos::ORIGIN,
        (0, 0),
        (2, 2),
        &profile,
        &config(),
    )
    .unwrap();
    assert_eq!(bytes(&block), bytes(&level.tiles));

    // A key base moves the keys and nothing else.
    let moved = bake_block(
        &input,
        WorldPos::ORIGIN,
        (100, -7),
        (2, 2),
        &profile,
        &config(),
    )
    .unwrap();
    for (a, b) in moved.iter().zip(&level.tiles) {
        assert_eq!((a.key().x, a.key().z), (b.key().x + 100, b.key().z - 7));
        assert_eq!(a.origin(), b.origin());
        assert_eq!(a.polys(), b.polys());
        assert_eq!(a.verts(), b.verts());
    }

    // A block smaller than the input bakes only its own tiles, with the rest as border.
    let one = bake_block(
        &input,
        WorldPos::ORIGIN,
        (0, 0),
        (1, 1),
        &profile,
        &config(),
    )
    .unwrap();
    let alone = bake_tile(&input, WorldPos::ORIGIN, 0, 0, &profile, &config())
        .unwrap()
        .unwrap();
    assert_eq!(bytes(&one), bytes(&[alone]));

    // Nothing to bake is not an error for a block: an empty cell has no tiles.
    let empty = NavInput::default();
    assert!(bake_block(
        &empty,
        WorldPos::ORIGIN,
        (0, 0),
        (2, 2),
        &profile,
        &config()
    )
    .unwrap()
    .is_empty());
    // Nor is geometry that lies wholly beside the block.
    let mut far = NavGeometry::default();
    far.add_floor(100.0, 0.0, 132.0, 32.0, 0.0);
    let far = self::input(far);
    let beside = bake_block(&far, WorldPos::ORIGIN, (0, 0), (2, 2), &profile, &config()).unwrap();
    assert!(beside.is_empty());
    assert!(bake_block(
        &input,
        WorldPos::ORIGIN,
        (0, 0),
        (5000, 1),
        &profile,
        &config()
    )
    .is_err());
}
