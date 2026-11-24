//! Dynamic obstacles and area marking (NAV-05): obstacles carve the tile cache and give the
//! ground back, moved obstacles move their holes, area marks change costs at run time, dirty
//! tiles rebuild in budgeted batches on jobs and swap in together, and corridors in flight are
//! mended in place so agents keep walking.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;
use euc_reflect::settings::{SettingValue, Values};

const L: NavLayer = NavLayer(0);

const NEAR: Vec3 = Vec3 {
    x: 0.5,
    y: 0.6,
    z: 0.5,
};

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

/// A floor 64 m by 16 m, four tiles in a row, with a wall across x = 32 that has a 4 m
/// opening at z 6 to 10.
fn hall() -> NavInput {
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 64.0, 16.0, 0.0);
    input
        .geometry
        .add_box(v(31.85, 0.0, 0.0), v(32.15, 3.0, 6.0));
    input
        .geometry
        .add_box(v(31.85, 0.0, 10.0), v(32.15, 3.0, 16.0));
    input
}

fn cache() -> (TileCache, NavMesh) {
    let (cache, level) = TileCache::build(
        &hall(),
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap();
    (cache, level.into_mesh().unwrap())
}

fn crate_at(x: f32, z: f32) -> Obstacle {
    Obstacle::Cylinder {
        center: v(x, 0.0, z),
        radius: 0.8,
        height: 1.2,
    }
}

fn on_mesh(mesh: &NavMesh, x: f64, z: f64) -> bool {
    mesh.nearest_poly(L, wp(x, 0.0, z), v(0.1, 0.5, 0.1), &QueryFilter::default())
        .is_some()
}

#[test]
fn obstacle_carves_and_restores() {
    let (mut cache, mut mesh) = cache();
    let f = QueryFilter::default();
    let (a, b) = (wp(20.0, 0.0, 8.0), wp(44.0, 0.0, 8.0));
    let open = mesh.find_path(L, a, b, NEAR, &f).unwrap();
    // A crate parked in the opening: the way through narrows to the sides.
    let id = cache.add_obstacle(crate_at(32.0, 8.0));
    assert!(
        cache.update(&mut mesh, 16).unwrap().len() >= 2,
        "both tiles at the wall"
    );
    assert!(!on_mesh(&mesh, 31.0, 8.0));
    let round = mesh.find_path(L, a, b, NEAR, &f).unwrap();
    assert!(round.length_m() > open.length_m() + 0.05);
    // A truck: the opening shuts.
    let truck = cache.add_obstacle(Obstacle::Box {
        min: v(30.0, 0.0, 5.0),
        max: v(34.0, 2.5, 11.0),
    });
    cache.update(&mut mesh, 16).unwrap();
    assert_eq!(
        mesh.find_path(L, a, b, NEAR, &f),
        Err(PathFailure::Unreachable)
    );
    // The truck drives off and the crate is pushed into the open: the hole moves with it.
    cache.remove_obstacle(truck).unwrap();
    cache.move_obstacle(id, crate_at(12.0, 3.0)).unwrap();
    cache.update(&mut mesh, 16).unwrap();
    assert!(on_mesh(&mesh, 31.0, 8.0));
    assert!(!on_mesh(&mesh, 12.0, 3.0));
    // Gone altogether: the ground and the path come back.
    cache.remove_obstacle(id).unwrap();
    cache.update(&mut mesh, 16).unwrap();
    assert!(on_mesh(&mesh, 12.0, 3.0));
    let again = mesh.find_path(L, a, b, NEAR, &f).unwrap();
    assert!((again.length_m() - open.length_m()).abs() < 0.3);
    assert_eq!(cache.dirty_count(), 0);
    assert!(cache.move_obstacle(id, crate_at(1.0, 1.0)).is_err());
}

#[test]
fn area_marks_change_costs_and_restore() {
    let (mut cache, mut mesh) = cache();
    let fire = AreaId(5);
    let f = QueryFilter::default().with_area_cost(fire, 50.0);
    let (a, b) = (wp(4.0, 0.0, 8.0), wp(28.0, 0.0, 8.0));
    let straight = mesh.find_path(L, a, b, NEAR, &f).unwrap();
    // A fire across the middle of the straight line: the dear area is walked round.
    let mark = cache.add_area(AreaVolume {
        min: v(14.0, -1.0, 4.0),
        max: v(18.0, 1.0, 12.0),
        area: fire,
    });
    cache.update(&mut mesh, 16).unwrap();
    let poly = mesh
        .nearest_poly(L, wp(16.0, 0.0, 8.0), NEAR, &f)
        .unwrap()
        .0;
    assert_eq!(mesh.area_at(poly), fire);
    let round = mesh.find_path(L, a, b, NEAR, &f).unwrap();
    assert!(round.length_m() > straight.length_m() + 1.0);
    // Agents that may not enter it at all find no way through a full-width cut.
    let wall = cache.add_area(AreaVolume {
        min: v(22.0, -1.0, 0.0),
        max: v(23.0, 1.0, 16.0),
        area: AreaId::NULL,
    });
    cache.update(&mut mesh, 16).unwrap();
    assert!(mesh.find_path(L, a, b, NEAR, &f).is_err());
    cache.remove_area(wall).unwrap();
    cache.remove_area(mark).unwrap();
    assert!(cache.remove_area(mark).is_err());
    cache.update(&mut mesh, 16).unwrap();
    let back = mesh.find_path(L, a, b, NEAR, &f).unwrap();
    assert!((back.length_m() - straight.length_m()).abs() < 0.3);
}

#[test]
fn rebuilds_follow_the_budget_and_swap_whole_batches() {
    // Obstacles in every tile; the settings allow two tiles a tick.
    let mut values = Values::new();
    values.set("nav.rebuild_budget_ms", SettingValue::Float(2.5));
    let mut budget = RebuildBudget::from_settings(&NavSettings::from_values(&values));
    assert_eq!(budget.max_tiles, 2);
    budget.focus = vec![v(60.0, 0.0, 8.0)];
    let run = |jobs: Option<&JobSystem>| {
        let (mut cache, mut mesh) = cache();
        for x in [8.0, 24.0, 40.0, 56.0] {
            cache.add_obstacle(crate_at(x, 3.0));
        }
        assert_eq!(cache.dirty_count(), 4);
        let mut batches = Vec::new();
        while cache.dirty_count() > 0 {
            let version = mesh.version();
            let keys = cache.rebuild(&mut mesh, &budget, jobs).unwrap();
            assert!(keys.len() <= 2);
            assert!(mesh.version() > version);
            batches.push(keys.iter().map(|k| k.x).collect::<Vec<i32>>());
        }
        (batches, mesh.to_bytes())
    };
    let (batches, serial) = run(None);
    // Nearest the focus first: tiles 3 and 2, then 1 and 0.
    assert_eq!(batches, [vec![3, 2], vec![1, 0]]);
    // On four workers the tiles come out the same, byte for byte.
    let jobs = JobSystem::new(4);
    let (batches_on_jobs, parallel) = run(Some(&jobs));
    assert_eq!(batches_on_jobs, batches);
    assert_eq!(parallel, serial);
}

#[test]
fn corridor_repairs_after_swap() {
    let (mut cache, mut mesh) = cache();
    let f = QueryFilter::default();
    let (a, b) = (wp(4.0, 0.0, 8.0), wp(60.0, 0.0, 8.0));
    // Straight from the corridor's API: a crate on the route makes the tiles under it stale.
    let mut c = mesh.find_path(L, a, b, NEAR, &f).unwrap();
    cache.add_obstacle(crate_at(40.0, 8.0));
    cache.update(&mut mesh, 16).unwrap();
    assert!(!c.is_valid(&mesh));
    assert!(c.repair(&mesh, &f, NEAR));
    assert!(c.is_valid(&mesh));
    assert_eq!(
        c.target(),
        mesh.find_path(L, a, b, NEAR, &f).unwrap().target()
    );
    assert!(
        c.waypoints()
            .iter()
            .all(|w| w.pos.distance(wp(40.0, 0.0, 8.0)) > 1.0),
        "it goes round the crate"
    );

    // A crowd agent keeps walking through swaps ahead of it and behind it.
    let (mut cache, mut mesh) = self::cache();
    let mut crowd = Crowd::new(CrowdConfig::default());
    let mut requests = PathRequests::deterministic();
    let agent = crowd
        .add_agent(&mesh, a, CrowdAgentParams::default())
        .unwrap();
    crowd.set_target(agent, MoveTarget::Point(b)).unwrap();
    let mut ready = 0;
    let mut arrived = None;
    let mut stalled = 0;
    let mut longest_stall = 0;
    let mut crate_id = None;
    for t in 0..1200 {
        match t {
            // Ahead of the agent, across its line.
            60 => crate_id = Some(cache.add_obstacle(crate_at(40.0, 8.0))),
            // Pushed along, and a tile behind it changes too.
            180 => {
                cache
                    .move_obstacle(crate_id.unwrap(), crate_at(46.0, 8.5))
                    .unwrap();
                cache.add_obstacle(crate_at(6.0, 12.0));
            }
            _ => {}
        }
        cache.update(&mut mesh, 16).unwrap();
        requests.update(&mesh, &PathBudget::default());
        crowd.update(&mesh, &mut requests, 1.0 / 60.0);
        for e in crowd.drain_events() {
            match e {
                CrowdEvent::PathReady { .. } => ready += 1,
                CrowdEvent::Arrived { .. } => arrived = Some(t),
                CrowdEvent::PathFailed { failure, .. } => panic!("path failed: {failure:?}"),
                _ => {}
            }
        }
        if arrived.is_some() {
            break;
        }
        let ag = crowd.agent(agent).unwrap();
        if t > 30 && ag.velocity().length() < 0.5 {
            stalled += 1;
            longest_stall = longest_stall.max(stalled);
        } else {
            stalled = 0;
        }
    }
    let ag = crowd.agent(agent).unwrap();
    assert!(arrived.is_some(), "{:?}", ag.position());
    assert!(ag.position().distance(b) < 0.5);
    assert!(ag.repairs() >= 2, "{} repairs", ag.repairs());
    assert_eq!(ready, 1, "mended in place, never planned again");
    assert!(longest_stall <= 2, "it stopped for {longest_stall} ticks");
}

#[test]
#[ignore = "bench: cargo test -p euc_nav_build --release --test dynamic -- --ignored bench_tilecache_carve"]
fn bench_tilecache_carve() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // One obstacle moved each sample: two 16 m tiles at 0.2 m voxels carved and swapped.
    let (mut cache, mut mesh) = cache();
    let id = cache.add_obstacle(crate_at(16.0, 8.0));
    cache.update(&mut mesh, 16).unwrap();
    let mut x = 16.0;
    euc_verify_harness::bench::measure("euc_nav_build::bench_tilecache_carve", || {
        x = if x > 16.0 { 15.9 } else { 16.1 };
        cache.move_obstacle(id, crate_at(x, 8.0)).unwrap();
        cache.update(&mut mesh, 16).unwrap().len()
    });
}

#[test]
fn an_area_with_no_walls_keeps_its_polygons() {
    // A marked patch in open floor borders only another area: its contour has no wall, and it
    // must still keep its corners rather than collapse to a line.
    let mut input = hall();
    input.volumes.push(AreaVolume {
        min: v(14.0, -1.0, 4.0),
        max: v(18.0, 1.0, 12.0),
        area: AreaId(5),
    });
    let mesh = bake_level(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(),
    )
    .unwrap()
    .into_mesh()
    .unwrap();
    let f = QueryFilter::default();
    for (x, area) in [
        (13.5, AreaId(0)),
        (14.5, AreaId(5)),
        (17.5, AreaId(5)),
        (18.5, AreaId(0)),
    ] {
        let p = mesh
            .nearest_poly(L, wp(x, 0.0, 8.0), v(0.1, 0.5, 0.1), &f)
            .unwrap()
            .0;
        assert_eq!(mesh.area_at(p), area, "at x {x}");
    }
}
