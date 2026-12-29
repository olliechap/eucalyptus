//! Unit tests on hand-made grid tiles. Tests on baked geometry live in `euc_nav_build`.

use std::sync::Arc;

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_reflect::settings::{SettingValue, Values};

use crate::*;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A tile of `n` x `n` square cells of `size / n` metres; `blocked` cells are holes, and
/// `area` gives cells an area id.
fn grid_tile(
    x: i32,
    z: i32,
    size: f32,
    n: usize,
    blocked: &[(usize, usize)],
    area: &dyn Fn(usize, usize) -> u8,
) -> NavTile {
    let cs = size / n as f32;
    let mut parts = TileParts {
        key: Some(NavTileKey {
            x,
            z,
            layer: NavLayer(0),
        }),
        origin: wp(
            f64::from(x) * f64::from(size),
            0.0,
            f64::from(z) * f64::from(size),
        ),
        agent: AgentProfile::default(),
        size_m: size,
        ..TileParts::default()
    };
    for j in 0..=n {
        for i in 0..=n {
            parts.verts.push([i as f32 * cs, 0.0, j as f32 * cs]);
        }
    }
    let vid = |i: usize, j: usize| (j * (n + 1) + i) as u16;
    let mut index = vec![None; n * n];
    for j in 0..n {
        for i in 0..n {
            if !blocked.contains(&(i, j)) {
                index[j * n + i] = Some(parts.polys.len() as u16);
                parts.polys.push(NavPoly {
                    verts: [
                        vid(i, j),
                        vid(i, j + 1),
                        vid(i + 1, j + 1),
                        vid(i + 1, j),
                        0,
                        0,
                    ],
                    neis: [0; 6],
                    vert_count: 4,
                    area: AreaId(area(i, j)),
                });
            }
        }
    }
    for j in 0..n {
        for i in 0..n {
            let Some(p) = index[j * n + i] else { continue };
            let nb = |ii: isize, jj: isize, side: u16| -> u16 {
                if ii < 0 || jj < 0 || ii >= n as isize || jj >= n as isize {
                    return 0x8000 | side;
                }
                index[jj as usize * n + ii as usize].map_or(0, |q| q + 1)
            };
            let (ii, jj) = (i as isize, j as isize);
            parts.polys[usize::from(p)].neis = [
                nb(ii - 1, jj, 0),
                nb(ii, jj + 1, 1),
                nb(ii + 1, jj, 2),
                nb(ii, jj - 1, 3),
                0,
                0,
            ];
        }
    }
    NavTile::from_parts(parts).unwrap()
}

fn plain(x: i32, z: i32) -> Arc<NavTile> {
    Arc::new(grid_tile(x, z, 8.0, 8, &[], &|_, _| 0))
}

const EXT: Vec3 = Vec3 {
    x: 0.5,
    y: 1.0,
    z: 0.5,
};

#[test]
fn tiles_stitch_and_unstitch() {
    let mut mesh = NavMesh::new();
    mesh.add_tile(plain(0, 0)).unwrap();
    mesh.add_tile(plain(1, 0)).unwrap();
    let f = QueryFilter::default();
    let layer = NavLayer(0);
    let path = mesh
        .find_path(layer, wp(1.0, 0.0, 4.0), wp(15.0, 0.0, 4.0), EXT, &f)
        .unwrap();
    assert_eq!(path.waypoints().len(), 2, "{:?}", path.waypoints());
    assert!((path.length_m() - 14.0).abs() < 1e-3);
    assert_eq!(mesh.component_count(layer), 1);
    let (far, _) = mesh
        .nearest_poly(layer, wp(15.0, 0.0, 4.0), EXT, &f)
        .unwrap();
    mesh.remove_tile(NavTileKey { x: 1, z: 0, layer }).unwrap();
    assert!(!mesh.is_valid(far));
    assert!(!path.is_valid(&mesh));
    assert_eq!(
        mesh.find_path(layer, wp(1.0, 0.0, 4.0), wp(15.0, 0.0, 4.0), EXT, &f),
        Err(PathFailure::NoGoalPoly)
    );
    mesh.add_tile(plain(1, 0)).unwrap();
    let (again, _) = mesh
        .nearest_poly(layer, wp(15.0, 0.0, 4.0), EXT, &f)
        .unwrap();
    assert_ne!(again, far, "a re-added tile gets a new generation");
    assert!(mesh
        .find_path(layer, wp(1.0, 0.0, 4.0), wp(15.0, 0.0, 4.0), EXT, &f)
        .is_ok());
    assert_eq!(
        mesh.add_tile(plain(1, 0)),
        Err(NavError::DuplicateTile(NavTileKey { x: 1, z: 0, layer }))
    );
}

#[test]
fn links_join_islands_and_gates_shut_them() {
    let mut mesh = NavMesh::new();
    mesh.add_tile(plain(0, 0)).unwrap();
    mesh.add_tile(plain(2, 0)).unwrap();
    let layer = NavLayer(0);
    let f = QueryFilter::default();
    let from = wp(2.0, 0.0, 4.0);
    let to = wp(20.0, 0.0, 4.0);
    assert_eq!(
        mesh.find_path(layer, from, to, EXT, &f),
        Err(PathFailure::Unreachable)
    );
    let mut door = NavLink::new(
        NavLinkKind::Door,
        wp(7.5, 0.0, 4.0),
        wp(16.5, 0.0, 4.0),
        true,
    );
    door.gate = Some(GateId(7));
    door.cost = 2.0;
    let id = mesh.add_link(layer, door).unwrap();
    assert!(mesh.link_ends(id).is_some());
    let path = mesh.find_path(layer, from, to, EXT, &f).unwrap();
    let kinds: Vec<WaypointKind> = path.waypoints().iter().map(|w| w.kind).collect();
    assert!(kinds.contains(&WaypointKind::LinkStart {
        link: id,
        kind: NavLinkKind::Door
    }));
    assert!(kinds.contains(&WaypointKind::LinkEnd {
        link: id,
        kind: NavLinkKind::Door
    }));
    // Back the other way too, as the link is two-way.
    assert!(mesh.find_path(layer, to, from, EXT, &f).is_ok());
    // A shut gate blocks the search but the rooms still count as connected.
    mesh.set_gate_open(GateId(7), false);
    let (a, _) = mesh.nearest_poly(layer, from, EXT, &f).unwrap();
    let (b, _) = mesh.nearest_poly(layer, to, EXT, &f).unwrap();
    assert!(mesh.may_reach(a, b));
    assert!(mesh.find_path(layer, from, to, EXT, &f).is_err());
    mesh.set_gate_open(GateId(7), true);
    // A filter without doors refuses it.
    let no_doors = f.without_link(NavLinkKind::Door);
    assert!(mesh.find_path(layer, from, to, EXT, &no_doors).is_err());
    mesh.remove_link(id).unwrap();
    assert!(mesh.find_path(layer, from, to, EXT, &f).is_err());
}

#[test]
fn area_costs_and_exclusion_shape_paths() {
    // A band of costly area (id 3) across the middle with a gap of plain ground at the top.
    let tile = grid_tile(0, 0, 10.0, 10, &[], &|i, j| u8::from(i == 5 && j < 8) * 3);
    let mut mesh = NavMesh::new();
    mesh.add_tile(Arc::new(tile)).unwrap();
    let layer = NavLayer(0);
    let (from, to) = (wp(1.0, 0.0, 1.0), wp(9.0, 0.0, 1.0));
    let plain = mesh
        .find_path(layer, from, to, EXT, &QueryFilter::default())
        .unwrap();
    assert!((plain.length_m() - 8.0).abs() < 1e-3);
    let costly = QueryFilter::default().with_area_cost(AreaId(3), 50.0);
    let around = mesh.find_path(layer, from, to, EXT, &costly).unwrap();
    assert!(around.length_m() > 14.0, "{}", around.length_m());
    let excluded = QueryFilter::default().excluding(AreaId(3));
    let path = mesh.find_path(layer, from, to, EXT, &excluded).unwrap();
    for p in path.polys() {
        assert_ne!(mesh.area_at(*p), AreaId(3));
    }
    // Preferred areas keep the heuristic admissible.
    assert!(
        (QueryFilter::default()
            .with_area_cost(AreaId(3), 0.5)
            .heuristic_scale()
            - 0.5)
            .abs()
            < 1e-6
    );
}

#[test]
fn raycast_stops_at_walls_and_agrees_with_paths() {
    // A wall of holes at x = 4 from z = 0 to z = 6.
    let blocked: Vec<(usize, usize)> = (0..6).map(|j| (4, j)).collect();
    let tile = grid_tile(0, 0, 8.0, 8, &blocked, &|_, _| 0);
    let mut mesh = NavMesh::new();
    mesh.add_tile(Arc::new(tile)).unwrap();
    let layer = NavLayer(0);
    let f = QueryFilter::default();
    let from = wp(1.0, 0.0, 2.0);
    let (start, _) = mesh.nearest_poly(layer, from, EXT, &f).unwrap();
    let hit = mesh.raycast(start, from, wp(7.0, 0.0, 2.0), &f).unwrap();
    assert!(hit.hit);
    assert!((hit.pos.0.x - 4.0).abs() < 1e-3, "{hit:?}");
    assert!((hit.t - 0.5).abs() < 1e-3);
    assert!(hit.normal.x < -0.9);
    let clear = mesh.raycast(start, from, wp(3.5, 0.0, 7.5), &f).unwrap();
    assert!(!clear.hit);
    assert!(clear.path.len() > 3);
    // Every pair: if the ray is clear, the path is the straight line.
    let mut rng = Rng::stream(1, StreamId::from_name("ray"));
    for _ in 0..200 {
        let (a, pa) = mesh
            .random_point(layer, wp(4.0, 0.0, 4.0), 6.0, &f, &mut rng)
            .unwrap();
        let (_, pb) = mesh
            .random_point(layer, wp(4.0, 0.0, 4.0), 6.0, &f, &mut rng)
            .unwrap();
        let ray = mesh.raycast(a, pa, pb, &f).unwrap();
        let path = mesh.find_path(layer, pa, pb, EXT, &f).unwrap();
        if !ray.hit {
            assert!(
                (path.length_m() - pa.distance(pb)).abs() < 1e-2,
                "{pa:?} {pb:?} {:?}",
                path.waypoints()
            );
        } else {
            assert!(path.waypoints().len() >= 3);
        }
    }
}

#[test]
fn surface_moves_slide_and_stay_on_mesh() {
    let blocked: Vec<(usize, usize)> = (0..6).map(|j| (4, j)).collect();
    let mut mesh = NavMesh::new();
    mesh.add_tile(Arc::new(grid_tile(0, 0, 8.0, 8, &blocked, &|_, _| 0)))
        .unwrap();
    let f = QueryFilter::default();
    let from = wp(3.5, 0.0, 2.0);
    let (start, _) = mesh.nearest_poly(NavLayer(0), from, EXT, &f).unwrap();
    let (poly, pos, visited) = mesh
        .move_along_surface(start, from, wp(5.0, 0.0, 3.0), &f)
        .unwrap();
    assert!((pos.0.x - 4.0).abs() < 1e-3, "{pos:?}");
    assert!((pos.0.z - 3.0).abs() < 1e-3);
    assert_eq!(visited.first(), Some(&start));
    assert_eq!(visited.last(), Some(&poly));
}

#[test]
fn sliced_requests_respect_budget_and_priority() {
    let mut mesh = NavMesh::new();
    for x in 0..4 {
        for z in 0..4 {
            mesh.add_tile(plain(x, z)).unwrap();
        }
    }
    let layer = NavLayer(0);
    let mut requests = PathRequests::new();
    let mut tickets = Vec::new();
    for i in 0..20 {
        let mut q = PathQuery::new(
            i,
            layer,
            wp(1.0, 0.0, 1.0),
            PathGoal::Point(wp(31.0, 0.0, 30.0 - i as f64)),
        );
        q.priority = if i == 19 {
            PathPriority::Combat
        } else {
            PathPriority::Background
        };
        tickets.push(requests.request(q));
    }
    let budget = PathBudget {
        slice_max_nodes: 16,
        max_nodes_per_tick: 64,
        time_budget: None,
        promote_after_ticks: 30,
    };
    let first = requests.update(&mesh, &budget);
    assert!(first.nodes <= 64);
    assert!(first.budget_hit);
    let mut ticks = 1;
    while requests.pending_count() > 0 {
        let s = requests.update(&mesh, &budget);
        assert!(s.nodes <= 64);
        ticks += 1;
        assert!(ticks < 10_000);
    }
    let combat = match requests.poll(tickets[19]) {
        PathPoll::Done(r) => r.computed_tick,
        other => panic!("{other:?}"),
    };
    let first_background = match requests.poll(tickets[0]) {
        PathPoll::Done(r) => r.computed_tick,
        other => panic!("{other:?}"),
    };
    assert!(combat <= first_background);
    // Sliced results equal one-shot searches.
    for (i, t) in tickets.iter().enumerate() {
        let r = requests.take(*t).unwrap();
        assert_eq!(r.status, PathStatus::Complete);
        let direct = mesh
            .find_path(
                layer,
                wp(1.0, 0.0, 1.0),
                wp(31.0, 0.0, 30.0 - i as f64),
                DEFAULT_EXTENTS,
                &QueryFilter::default(),
            )
            .unwrap();
        assert_eq!(r.corridor.unwrap().waypoints(), direct.waypoints());
    }
    // Failures come back as results.
    let bad = requests.request(PathQuery::new(
        0,
        layer,
        wp(500.0, 0.0, 0.0),
        PathGoal::Point(wp(1.0, 0.0, 1.0)),
    ));
    requests.update(&mesh, &budget);
    assert_eq!(
        requests.take(bad).unwrap().status,
        PathStatus::Failed(PathFailure::NoStartPoly)
    );
}

#[test]
fn partial_and_radius_goals() {
    let mut mesh = NavMesh::new();
    mesh.add_tile(plain(0, 0)).unwrap();
    mesh.add_tile(plain(3, 0)).unwrap();
    let layer = NavLayer(0);
    let f = QueryFilter::default();
    let (c, cost, partial) = mesh
        .find_path_to(
            layer,
            wp(1.0, 0.0, 1.0),
            &PathGoal::WithinRadius {
                center: wp(7.0, 0.0, 7.0),
                radius_m: 2.0,
            },
            EXT,
            &f,
            None,
        )
        .unwrap();
    assert!(!partial);
    assert!(c.target().distance(wp(7.0, 0.0, 7.0)) <= 2.0 + 1e-3);
    assert!(cost > 0.0);
    let (c, _, _) = mesh
        .find_path_to(
            layer,
            wp(1.0, 0.0, 1.0),
            &PathGoal::AnyOf(vec![wp(30.0, 0.0, 4.0), wp(6.0, 0.0, 1.0)]),
            EXT,
            &f,
            None,
        )
        .unwrap();
    assert!(c.target().distance(wp(6.0, 0.0, 1.0)) < 1e-3);
    let (c, _, partial) = mesh
        .find_path_to(
            layer,
            wp(1.0, 0.0, 1.0),
            &PathGoal::Point(wp(7.5, 0.0, 7.5)),
            EXT,
            &f,
            Some(3.0),
        )
        .unwrap();
    assert!(partial);
    assert!(c.target().distance(wp(1.0, 0.0, 1.0)) < 7.0);
}

#[test]
fn mnav_round_trips_and_refuses_bad_data() {
    let mut mesh = NavMesh::new();
    mesh.add_tile(plain(0, 0)).unwrap();
    let mut link = NavLink::new(
        NavLinkKind::Ladder,
        wp(1.0, 0.0, 1.0),
        wp(6.0, 0.0, 6.0),
        false,
    );
    link.anim_tag = Some("climb".into());
    let mut parts = grid_tile(1, 0, 8.0, 8, &[], &|_, _| 0).to_parts();
    parts.links.push(link);
    mesh.add_tile(Arc::new(NavTile::from_parts(parts).unwrap()))
        .unwrap();
    let bytes = mesh.to_bytes();
    let loaded = NavMesh::from_bytes(&bytes).unwrap();
    for t in mesh.tiles() {
        assert_eq!(Some(t), loaded.tile(t.key()));
        assert_eq!(
            t.content_hash(),
            loaded.tile(t.key()).unwrap().content_hash()
        );
    }
    assert_eq!(loaded.links().count(), 1);
    for cut in [0, 3, 10, 40, bytes.len() / 2, bytes.len() - 1] {
        assert!(NavMesh::from_bytes(&bytes[..cut]).is_err());
    }
    let mut old = bytes.clone();
    old[4] = 1;
    old[5] = 0;
    assert_eq!(
        NavMesh::from_bytes(&old).unwrap_err(),
        NavError::OldVersion(1)
    );
    let mut newer = bytes.clone();
    newer[4] = 9;
    assert_eq!(
        NavMesh::from_bytes(&newer).unwrap_err(),
        NavError::BadVersion(9)
    );
    let mut flipped = bytes.clone();
    for i in (0..flipped.len()).step_by(7) {
        flipped[i] ^= 0x5a;
        let _ = NavMesh::from_bytes(&flipped);
    }
}

#[test]
fn bv_tree_matches_a_scan() {
    let blocked = [(2, 2), (3, 3), (5, 1)];
    let tile = grid_tile(0, 0, 16.0, 16, &blocked, &|_, _| 0);
    let mut out = Vec::new();
    tile.query_bv(
        Vec3::new(3.0, -1.0, 3.0),
        Vec3::new(6.5, 1.0, 5.0),
        &mut out,
    );
    out.sort_unstable();
    let mut scan = Vec::new();
    for (i, p) in tile.polys().iter().enumerate() {
        let pts = tile.poly_points(p);
        let (lo_x, hi_x) = pts
            .iter()
            .fold((f32::MAX, f32::MIN), |a, v| (a.0.min(v.x), a.1.max(v.x)));
        let (lo_z, hi_z) = pts
            .iter()
            .fold((f32::MAX, f32::MIN), |a, v| (a.0.min(v.z), a.1.max(v.z)));
        if lo_x <= 6.5 && hi_x >= 3.0 && lo_z <= 5.0 && hi_z >= 3.0 {
            scan.push(i as u16);
        }
    }
    assert_eq!(out, scan);
}

#[test]
fn crowd_agents_pass_without_overlap_and_arrive() {
    let mut mesh = NavMesh::new();
    // A 3 m wide corridor, 16 m long, over two tiles.
    let blocked: Vec<(usize, usize)> = (0..8)
        .flat_map(|i| [(i, 0), (i, 1), (i, 5), (i, 6), (i, 7)])
        .collect();
    for x in 0..2 {
        mesh.add_tile(Arc::new(grid_tile(x, 0, 8.0, 8, &blocked, &|_, _| 0)))
            .unwrap();
    }
    let mut crowd = Crowd::new(CrowdConfig::default());
    let mut requests = PathRequests::new();
    let params = CrowdAgentParams::default();
    let a = crowd.add_agent(&mesh, wp(1.0, 0.0, 3.5), params).unwrap();
    let b = crowd.add_agent(&mesh, wp(15.0, 0.0, 3.5), params).unwrap();
    crowd
        .set_target(a, MoveTarget::Point(wp(15.0, 0.0, 3.5)))
        .unwrap();
    crowd
        .set_target(b, MoveTarget::Point(wp(1.0, 0.0, 3.5)))
        .unwrap();
    let budget = PathBudget::default();
    let mut min_gap = f64::MAX;
    let mut arrived = 0;
    for _ in 0..600 {
        requests.update(&mesh, &budget);
        crowd.update(&mesh, &mut requests, 1.0 / 60.0);
        let pa = crowd.agent(a).unwrap().position();
        let pb = crowd.agent(b).unwrap().position();
        min_gap = min_gap.min(pa.distance(pb));
        for e in crowd.drain_events() {
            if matches!(e, CrowdEvent::Arrived { .. }) {
                arrived += 1;
            }
        }
        for id in [a, b] {
            let ag = crowd.agent(id).unwrap();
            let (_, snapped) = mesh
                .nearest_poly(NavLayer(0), ag.position(), EXT, &QueryFilter::default())
                .unwrap();
            assert!(
                snapped.distance(ag.position()) < 0.01,
                "off mesh at {:?}",
                ag.position()
            );
        }
    }
    assert_eq!(arrived, 2);
    assert!(min_gap >= 0.8 * 0.95, "agents overlapped: {min_gap}");
    assert!(
        crowd
            .agent(a)
            .unwrap()
            .position()
            .distance(wp(15.0, 0.0, 3.5))
            < 0.5
    );
}

/// Runs four agents crossing a corridor for `ticks` steps on a deterministic queue and hashes
/// their positions and velocities every tick.
fn crowd_run_hash(ticks: u32) -> u64 {
    let mut mesh = NavMesh::new();
    let blocked: Vec<(usize, usize)> = (0..8)
        .flat_map(|i| [(i, 0), (i, 1), (i, 6), (i, 7)])
        .collect();
    for x in 0..2 {
        mesh.add_tile(Arc::new(grid_tile(x, 0, 8.0, 8, &blocked, &|_, _| 0)))
            .unwrap();
    }
    let mut crowd = Crowd::new(CrowdConfig::default());
    let mut requests = PathRequests::deterministic();
    let params = CrowdAgentParams::default();
    let mut ids = Vec::new();
    for (from, to) in [(1.0, 15.0), (15.0, 1.0), (2.0, 14.0), (14.0, 2.5)] {
        let id = crowd.add_agent(&mesh, wp(from, 0.0, 4.0), params).unwrap();
        crowd
            .set_target(id, MoveTarget::Point(wp(to, 0.0, 4.0)))
            .unwrap();
        ids.push(id);
    }
    let budget = PathBudget {
        max_nodes_per_tick: 64,
        ..PathBudget::default()
    };
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bits: u64| {
        for byte in bits.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for _ in 0..ticks {
        let stats = requests.update(&mesh, &budget);
        assert_eq!(stats.elapsed, std::time::Duration::ZERO);
        crowd.update(&mesh, &mut requests, 1.0 / 60.0);
        for id in &ids {
            let agent = crowd.agent(*id).unwrap();
            let p = agent.position().0;
            for c in [p.x, p.y, p.z] {
                mix(c.to_bits());
            }
            let v = agent.velocity();
            for c in [v.x, v.y, v.z] {
                mix(u64::from(c.to_bits()));
            }
        }
    }
    hash
}

#[test]
fn crowd_step_hash_stable() {
    let a = crowd_run_hash(300);
    assert_eq!(a, crowd_run_hash(300));
    assert_ne!(a, crowd_run_hash(299), "the hash covers every tick");
}

#[test]
fn time_budget_refused_in_deterministic_mode() {
    let mut mesh = NavMesh::new();
    mesh.add_tile(plain(0, 0)).unwrap();
    // A zero time budget stops a normal queue before any work; a deterministic queue refuses
    // it and runs on node counts alone.
    let budget = PathBudget {
        time_budget: Some(std::time::Duration::ZERO),
        ..PathBudget::default()
    };
    let query = PathQuery::new(
        1,
        NavLayer(0),
        wp(1.0, 0.0, 1.0),
        PathGoal::Point(wp(7.0, 0.0, 7.0)),
    );
    let mut timed = PathRequests::new();
    assert!(!timed.is_deterministic());
    let ticket = timed.request(query.clone());
    let stats = timed.update(&mesh, &budget);
    assert!(stats.budget_hit && !stats.time_budget_refused);
    assert_eq!(timed.poll(ticket), PathPoll::Pending);

    let mut fixed = PathRequests::deterministic();
    assert!(fixed.is_deterministic());
    let ticket = fixed.request(query);
    let stats = fixed.update(&mesh, &budget);
    assert!(stats.time_budget_refused);
    assert_eq!(stats.elapsed, std::time::Duration::ZERO);
    assert!(matches!(fixed.poll(ticket), PathPoll::Done(r) if r.status == PathStatus::Complete));
}

#[test]
fn crowd_traverses_links() {
    let mut mesh = NavMesh::new();
    mesh.add_tile(plain(0, 0)).unwrap();
    mesh.add_tile(plain(2, 0)).unwrap();
    let id = mesh
        .add_link(
            NavLayer(0),
            NavLink::new(
                NavLinkKind::Jump,
                wp(7.5, 0.0, 4.0),
                wp(16.5, 0.0, 4.0),
                false,
            ),
        )
        .unwrap();
    let mut crowd = Crowd::new(CrowdConfig::default());
    let mut requests = PathRequests::new();
    let agent = crowd
        .add_agent(&mesh, wp(2.0, 0.0, 4.0), CrowdAgentParams::default())
        .unwrap();
    crowd
        .set_target(agent, MoveTarget::Point(wp(20.0, 0.0, 4.0)))
        .unwrap();
    let mut started = false;
    let mut finished = false;
    for _ in 0..600 {
        requests.update(&mesh, &PathBudget::default());
        crowd.update(&mesh, &mut requests, 1.0 / 60.0);
        for e in crowd.drain_events() {
            match e {
                CrowdEvent::LinkStarted { link, .. } => started |= link == id,
                CrowdEvent::LinkFinished { link, .. } => finished |= link == id,
                _ => {}
            }
        }
    }
    assert!(started && finished);
    assert!(
        crowd
            .agent(agent)
            .unwrap()
            .position()
            .distance(wp(20.0, 0.0, 4.0))
            < 0.5
    );
}

#[test]
fn settings_read_from_values() {
    let mut values = Values::new();
    values.set("nav.slice_max_nodes", SettingValue::Int(64));
    values.set(
        "nav.runtime_partition",
        SettingValue::Text("watershed".into()),
    );
    values.set("nav.orca_max_neighbours", SettingValue::Int(4));
    values.set("nav.query_budget_ms", SettingValue::Float(9.0));
    values.set("nav.debug_draw.links", SettingValue::Bool(true));
    values.set("nav.tile_size_m", SettingValue::Int(16));
    values.set("nav.voxel_size_m", SettingValue::Float(0.2));
    values.set("nav.crowd_lod_distances.lod0", SettingValue::Int(60));
    values.set("nav.crowd_lod_distances.lod1", SettingValue::Int(50));
    values.set("nav.hierarchy_level2_min_m", SettingValue::Int(1024));
    values.set("nav.hierarchy_window_tiles", SettingValue::Int(64));
    values.set("nav.flowfield_min_agents", SettingValue::Int(8));
    values.set("nav.flowfield_nodes_per_tick", SettingValue::Int(512));
    values.set("nav.flowfield_max_cost_m", SettingValue::Float(5.0));
    values.set("nav.flight_nodes_per_tick", SettingValue::Int(256));
    values.set("nav.flight_voxel_size_m", SettingValue::Float(9.0));
    let s = NavSettings::from_values(&values);
    assert_eq!(FlightConfig::from_settings(&s).nodes_per_tick, 256);
    assert_eq!(s.flight_voxel_size_m, 0.5, "out of range keeps the default");
    let flow = CrowdConfig::from_settings(&s);
    assert_eq!((flow.flow_min_agents, flow.flow_nodes_per_tick), (8, 512));
    assert_eq!(
        flow.flow_max_cost_m, 300.0,
        "out of range keeps the default"
    );
    assert_eq!(s.hierarchy.level2_min_m, 1024.0);
    assert_eq!(
        s.hierarchy.window_tiles, 4,
        "out of range keeps the default"
    );
    assert_eq!(
        s.crowd_lod_distances_m,
        [60.0, 60.0, 300.0],
        "a band never ends inside the one before it"
    );
    assert_eq!(
        CrowdConfig::from_settings(&s).lod_distances_m,
        [60.0, 60.0, 300.0]
    );
    assert_eq!(s.slice_max_nodes, 64);
    assert_eq!(s.runtime_partition, RegionPartition::Watershed);
    assert_eq!(s.orca_max_neighbours, 4);
    assert_eq!(s.query_budget_ms, 0.8, "out of range keeps the default");
    assert!(s.debug.links && !s.debug.navmesh);
    assert_eq!(s.tile_size_m, 16.0);
    assert_eq!(CrowdConfig::from_settings(&s).max_neighbours, 4);
    let b = PathBudget::from_settings(&s, true);
    assert_eq!(b.slice_max_nodes, 64);
    assert!(b.time_budget.is_none());
    assert!(PathBudget::from_settings(&s, false).time_budget.is_some());
    let mut mesh = NavMesh::new();
    mesh.add_tile(plain(0, 0)).unwrap();
    let flags = NavDebugFlags {
        navmesh: true,
        tiles: true,
        links: true,
        ..NavDebugFlags::default()
    };
    assert!(debug_lines(&mesh, &flags, WorldPos::ORIGIN, &DebugExtras::default()).len() > 64);
}

#[test]
fn profiles_load_from_ron() {
    let asset = AgentProfileAsset::from_ron(
        "(name: \"Dog\", layer: 2, radius_m: 0.3, height_m: 0.7, max_step_m: 0.3, max_slope_deg: 50, areas_allowed: Some([0, 2]))",
    )
    .unwrap();
    let p = asset.profile().unwrap();
    assert_eq!(p.layer, NavLayer(2));
    assert!(asset.filter().passes(AreaId(2)) && !asset.filter().passes(AreaId(1)));
    assert!(AgentProfileAsset::from_ron(
        "(name: \"x\", radius_m: 0.3, height_m: 0.7, max_step_m: 0.3, max_slope_deg: 95)"
    )
    .is_err());
    assert!(AgentProfileAsset::from_ron("(name: \"x\", oops: 1)").is_err());
    assert_eq!(AgentProfile::defaults().len(), 4);
}

#[test]
fn crowd_lod_follows_distance_to_the_nearest_viewer() {
    let mut mesh = NavMesh::new();
    for x in 0..4 {
        mesh.add_tile(Arc::new(grid_tile(x, 0, 8.0, 8, &[], &|_, _| 0)))
            .unwrap();
    }
    let config = CrowdConfig {
        lod_distances_m: [5.0, 12.0, 20.0],
        ..CrowdConfig::default()
    };
    let mut crowd = Crowd::new(config);
    let params = CrowdAgentParams::default();
    let at = [1.0, 8.0, 16.0, 30.0];
    let ids: Vec<_> = at
        .iter()
        .map(|&x| crowd.add_agent(&mesh, wp(x, 0.0, 4.0), params).unwrap())
        .collect();
    crowd.assign_lods(&[]);
    assert!(ids
        .iter()
        .all(|&id| crowd.agent(id).unwrap().params().lod == CrowdLod::Full));
    crowd.assign_lods(&[wp(0.0, 0.0, 4.0), wp(100.0, 0.0, 4.0)]);
    let lods: Vec<_> = ids
        .iter()
        .map(|&id| crowd.agent(id).unwrap().params().lod)
        .collect();
    assert_eq!(
        lods,
        [
            CrowdLod::Full,
            CrowdLod::Reduced,
            CrowdLod::SeparationOnly,
            CrowdLod::None
        ]
    );
}

const NO_LIMIT: PathCostLimits = PathCostLimits {
    max_nodes: usize::MAX,
    max_cost: f32::INFINITY,
};

#[test]
fn path_cost_matches_find_path_within_limits() {
    // The wall of holes at x = 4 from the raycast test, with a costly band beyond it.
    let blocked: Vec<(usize, usize)> = (0..6).map(|j| (4, j)).collect();
    let tile = grid_tile(0, 0, 8.0, 8, &blocked, &|i, _| u8::from(i == 6) * 3);
    let mut mesh = NavMesh::new();
    mesh.add_tile(Arc::new(tile)).unwrap();
    let layer = NavLayer(0);
    let f = QueryFilter::default().with_area_cost(AreaId(3), 4.0);
    let mut query = PathCostQuery::new();
    let mut again = PathCostQuery::new();
    let mut rng = Rng::stream(3, StreamId::from_name("cost"));
    let mut turned = 0;
    for _ in 0..300 {
        let (a, pa) = mesh
            .random_point(layer, wp(4.0, 0.0, 4.0), 6.0, &f, &mut rng)
            .unwrap();
        let (_, pb) = mesh
            .random_point(layer, wp(4.0, 0.0, 4.0), 6.0, &f, &mut rng)
            .unwrap();
        let (_, full, partial) = mesh
            .find_path_to(layer, pa, &PathGoal::Point(pb), EXT, &f, None)
            .unwrap();
        assert!(!partial);
        let got = query.run(&mesh, layer, pa, pb, EXT, &f, NO_LIMIT);
        let cost = got.cost.unwrap();
        // The node count is exact and the same from a fresh query.
        assert_eq!(got, again.run(&mesh, layer, pa, pb, EXT, &f, NO_LIMIT));
        assert_eq!(
            got,
            PathCostQuery::new().run(&mesh, layer, pa, pb, EXT, &f, NO_LIMIT)
        );
        // Where the goal is not in plain sight, the costs agree; where it is, find_path_to
        // may take the straight line for less.
        if mesh.raycast(a, pa, pb, &f).unwrap().hit {
            turned += 1;
            assert!((cost - full).abs() < 1e-3, "{cost} vs {full}");
        } else {
            assert!(full <= cost + 1e-3, "{full} > {cost}");
        }
        assert!(cost >= pa.distance(pb) as f32 - 1e-3);
    }
    assert!(turned > 30, "{turned}");
}

#[test]
fn path_cost_stops_at_each_limit() {
    let blocked: Vec<(usize, usize)> = (0..6).map(|j| (4, j)).collect();
    let tile = grid_tile(0, 0, 8.0, 8, &blocked, &|_, _| 0);
    let mut mesh = NavMesh::new();
    mesh.add_tile(Arc::new(tile)).unwrap();
    let layer = NavLayer(0);
    let f = QueryFilter::default();
    let (from, to) = (wp(1.0, 0.0, 1.0), wp(7.0, 0.0, 1.0));
    let mut query = PathCostQuery::new();
    let full = query.run(&mesh, layer, from, to, EXT, &f, NO_LIMIT);
    let cost = full.cost.unwrap();
    assert!(cost > 12.0, "{cost}");
    assert!(full.expanded > 4);
    // The node limit: it stops after exactly that many expansions.
    for max_nodes in [1, 2, full.expanded - 1] {
        let got = query.run(
            &mesh,
            layer,
            from,
            to,
            EXT,
            &f,
            PathCostLimits {
                max_nodes,
                max_cost: f32::INFINITY,
            },
        );
        assert_eq!(got.cost, Err(PathCostStop::NodeLimit));
        assert_eq!(got.expanded, max_nodes);
    }
    let exact = PathCostLimits {
        max_nodes: full.expanded,
        max_cost: f32::INFINITY,
    };
    assert_eq!(query.run(&mesh, layer, from, to, EXT, &f, exact), full);
    // The cost limit: a path just over it is refused, sooner than the full search.
    let under = query.run(
        &mesh,
        layer,
        from,
        to,
        EXT,
        &f,
        PathCostLimits {
            max_nodes: usize::MAX,
            max_cost: cost - 0.01,
        },
    );
    assert_eq!(under.cost, Err(PathCostStop::CostLimit));
    assert!(under.expanded <= full.expanded);
    let tight = query.run(
        &mesh,
        layer,
        from,
        to,
        EXT,
        &f,
        PathCostLimits {
            max_nodes: usize::MAX,
            max_cost: 7.0,
        },
    );
    assert_eq!(tight.cost, Err(PathCostStop::CostLimit));
    assert!(tight.expanded < full.expanded, "{tight:?} {full:?}");
    let at = query.run(
        &mesh,
        layer,
        from,
        to,
        EXT,
        &f,
        PathCostLimits {
            max_nodes: usize::MAX,
            max_cost: cost,
        },
    );
    assert_eq!(at, full);
    // Nothing near the ends, and islands with no link, cost nothing to rule out.
    let off = query.run(&mesh, layer, wp(50.0, 0.0, 50.0), to, EXT, &f, NO_LIMIT);
    assert_eq!(
        off.cost,
        Err(PathCostStop::Failed(PathFailure::NoStartPoly))
    );
    assert_eq!(off.expanded, 0);
    let mut islands = NavMesh::new();
    islands.add_tile(plain(0, 0)).unwrap();
    islands.add_tile(plain(2, 0)).unwrap();
    let (a, b) = (wp(2.0, 0.0, 4.0), wp(20.0, 0.0, 4.0));
    let apart = query.run(&islands, layer, a, b, EXT, &f, NO_LIMIT);
    assert_eq!(
        apart.cost,
        Err(PathCostStop::Failed(PathFailure::Unreachable))
    );
    assert_eq!(apart.expanded, 0);
    // A shut gate leaves the rooms connected, so the search runs; the node limit bounds it.
    let mut door = NavLink::new(
        NavLinkKind::Door,
        wp(7.5, 0.0, 4.0),
        wp(16.5, 0.0, 4.0),
        true,
    );
    door.gate = Some(GateId(1));
    islands.add_link(layer, door).unwrap();
    islands.set_gate_open(GateId(1), false);
    let shut = query.run(&islands, layer, a, b, EXT, &f, NO_LIMIT);
    assert_eq!(
        shut.cost,
        Err(PathCostStop::Failed(PathFailure::Unreachable))
    );
    assert_eq!(shut.expanded, 64);
    let bounded = query.run(
        &islands,
        layer,
        a,
        b,
        EXT,
        &f,
        PathCostLimits {
            max_nodes: 16,
            max_cost: f32::INFINITY,
        },
    );
    assert_eq!(bounded.cost, Err(PathCostStop::NodeLimit));
    assert_eq!(bounded.expanded, 16);
}

#[test]
fn swap_tiles_is_one_step() {
    let key = |x: i32, z: i32| NavTileKey {
        x,
        z,
        layer: NavLayer(0),
    };
    let ext = Vec3::new(1.0, 2.0, 1.0);
    let filter = QueryFilter::default();
    // One at a time.
    let mut single = NavMesh::new();
    for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        single.add_tile(plain(x, z)).unwrap();
    }
    assert_eq!(single.version(), 4);
    // All at once: the same mesh, and the version moved once.
    let mut batch = NavMesh::new();
    let removed = batch
        .swap_tiles(
            &[],
            vec![plain(0, 0), plain(1, 0), plain(0, 1), plain(1, 1)],
        )
        .unwrap();
    assert!(removed.is_empty());
    assert_eq!(batch.version(), 1);
    assert_eq!(batch.to_bytes(), single.to_bytes());
    assert_eq!(batch.component_count(NavLayer(0)), 1);
    let far = batch
        .find_path(
            NavLayer(0),
            wp(1.0, 0.0, 1.0),
            wp(15.0, 0.0, 15.0),
            ext,
            &filter,
        )
        .unwrap();
    let same = single
        .find_path(
            NavLayer(0),
            wp(1.0, 0.0, 1.0),
            wp(15.0, 0.0, 15.0),
            ext,
            &filter,
        )
        .unwrap();
    assert_eq!(far.waypoints(), same.waypoints());
    assert_eq!(far.length_m(), same.length_m());

    // A bad batch changes nothing: an unknown key, a key named twice, a tile whose key
    // stays loaded, two tiles with one key.
    let before = (batch.version(), batch.to_bytes());
    assert_eq!(
        batch.swap_tiles(&[key(5, 5)], vec![plain(2, 0)]).err(),
        Some(NavError::UnknownTile(key(5, 5)))
    );
    assert_eq!(
        batch.swap_tiles(&[key(0, 0), key(0, 0)], Vec::new()).err(),
        Some(NavError::UnknownTile(key(0, 0)))
    );
    assert_eq!(
        batch.swap_tiles(&[key(0, 0)], vec![plain(1, 1)]).err(),
        Some(NavError::DuplicateTile(key(1, 1)))
    );
    assert_eq!(
        batch.swap_tiles(&[], vec![plain(2, 0), plain(2, 0)]).err(),
        Some(NavError::DuplicateTile(key(2, 0)))
    );
    assert_eq!((batch.version(), batch.to_bytes()), before);

    // Out with the west column and in with a new east one, in one step: handles into the
    // tiles that left go stale, and the rest is one piece again.
    let (west, _) = batch
        .nearest_poly(NavLayer(0), wp(1.0, 0.0, 1.0), ext, &filter)
        .unwrap();
    let (mid, _) = batch
        .nearest_poly(NavLayer(0), wp(9.0, 0.0, 1.0), ext, &filter)
        .unwrap();
    let removed = batch
        .swap_tiles(&[key(0, 1), key(0, 0)], vec![plain(2, 0), plain(2, 1)])
        .unwrap();
    assert_eq!(
        removed.iter().map(|t| t.key()).collect::<Vec<_>>(),
        vec![key(0, 1), key(0, 0)]
    );
    assert_eq!(batch.version(), before.0 + 1);
    assert!(!batch.is_valid(west));
    assert!(batch.is_valid(mid));
    assert_eq!(batch.tiles().count(), 4);
    assert_eq!(batch.component_count(NavLayer(0)), 1);
    assert!(batch
        .find_path(
            NavLayer(0),
            wp(9.0, 0.0, 1.0),
            wp(23.0, 0.0, 15.0),
            ext,
            &filter
        )
        .is_ok());
    // A key can be removed and added back in the same step.
    batch.swap_tiles(&[key(1, 0)], vec![plain(1, 0)]).unwrap();
    assert!(!batch.is_valid(mid));
    assert_eq!(batch.component_count(NavLayer(0)), 1);
}

#[test]
fn tile_bytes_round_trip() {
    let tiles = [plain(0, 0), plain(3, -2)];
    let refs: Vec<&NavTile> = tiles.iter().map(|t| &**t).collect();
    let bytes = encode_tiles(&refs);
    let back = decode_tiles(&bytes).unwrap();
    assert_eq!(back.len(), 2);
    for (a, b) in back.iter().zip(&tiles) {
        assert_eq!(a.key(), b.key());
        assert_eq!(a.content_hash(), b.content_hash());
    }
    // The bytes are a mesh's bytes.
    let mut mesh = NavMesh::new();
    for tile in &tiles {
        mesh.add_tile(tile.clone()).unwrap();
    }
    assert_eq!(mesh.to_bytes(), bytes);
    assert_eq!(encode_tiles(&[]).len(), 10);
    assert!(decode_tiles(&encode_tiles(&[])).unwrap().is_empty());
    // A count far larger than the bytes is refused, not reserved.
    let mut huge = encode_tiles(&[]);
    huge[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(decode_tiles(&huge).err(), Some(NavError::Truncated));
    for cut in 0..bytes.len() {
        assert!(decode_tiles(&bytes[..cut]).is_err(), "cut at {cut}");
    }
}

#[test]
fn removed_tiles_free_their_links_and_ids_are_not_reused() {
    let layer = NavLayer(0);
    let f = QueryFilter::default();
    // Tile (0, 0) bakes a jump across itself; (2, 0) is an island the runtime door reaches.
    let jumpy = {
        let mut parts = grid_tile(0, 0, 8.0, 8, &[], &|_, _| 0).to_parts();
        parts.links.push(NavLink::new(
            NavLinkKind::Jump,
            wp(1.5, 0.0, 1.5),
            wp(6.5, 0.0, 6.5),
            false,
        ));
        Arc::new(NavTile::from_parts(parts).unwrap())
    };
    let mut mesh = NavMesh::new();
    mesh.add_tile(jumpy.clone()).unwrap();
    mesh.add_tile(plain(2, 0)).unwrap();
    let door = mesh
        .add_link(
            layer,
            NavLink::new(
                NavLinkKind::Door,
                wp(7.5, 0.0, 4.0),
                wp(16.5, 0.0, 4.0),
                true,
            ),
        )
        .unwrap();
    assert_eq!(mesh.link_count(), 2);
    let key = jumpy.key();
    let mut seen = vec![door];
    let mut last = mesh
        .links()
        .find(|(id, _, _)| *id != door)
        .map(|(id, _, _)| id)
        .unwrap();
    seen.push(last);
    // A streamed tile comes and goes 200 times: the mesh keeps one entry per loaded link.
    for _ in 0..200 {
        mesh.swap_tiles(&[key], Vec::new()).unwrap();
        assert_eq!(mesh.link_count(), 1);
        assert!(mesh.link(last).is_none() && mesh.link_ends(last).is_none());
        assert_eq!(mesh.remove_link(last), Err(NavError::UnknownLink(last)));
        mesh.swap_tiles(&[], vec![jumpy.clone()]).unwrap();
        assert_eq!(mesh.link_count(), 2);
        let now = mesh
            .links()
            .find(|(id, _, _)| *id != door)
            .map(|(id, _, _)| id)
            .unwrap();
        assert!(now > last, "a new id each time");
        assert!(!seen.contains(&now));
        seen.push(now);
        last = now;
    }
    // Baked links cannot be removed on their own; the door still joins the islands.
    assert_eq!(mesh.remove_link(last), Err(NavError::UnknownLink(last)));
    assert!(mesh.link_ends(last).is_some());
    assert!(mesh
        .find_path(layer, wp(2.0, 0.0, 4.0), wp(20.0, 0.0, 4.0), EXT, &f)
        .is_ok());
    // A removed runtime link frees its entry; the next link gets a new id.
    mesh.remove_link(door).unwrap();
    assert_eq!(mesh.link_count(), 1);
    assert!(mesh.link(door).is_none());
    let again = mesh
        .add_link(
            layer,
            NavLink::new(
                NavLinkKind::Door,
                wp(7.5, 0.0, 4.0),
                wp(16.5, 0.0, 4.0),
                true,
            ),
        )
        .unwrap();
    assert!(!seen.contains(&again));
    assert_eq!(mesh.link_count(), 2);
}

/// A 2 x 2 tile whose four polygons each have the two detail triangles of `ranges[k]`
/// (`(base, count)`): every triangle names the polygon's own four corners.
fn detail_tile(ranges: [(u32, u16); 4]) -> Result<NavTile, NavError> {
    let mut parts = grid_tile(0, 0, 8.0, 2, &[], &|_, _| 0).to_parts();
    parts.detail_tris = (0..8)
        .map(|t| {
            if t % 2 == 0 {
                [0, 1, 2, 0]
            } else {
                [0, 2, 3, 0]
            }
        })
        .collect();
    parts.detail_meshes = ranges
        .iter()
        .map(|(base, count)| DetailMesh {
            vert_base: 0,
            vert_count: 0,
            tri_base: *base,
            tri_count: *count,
        })
        .collect();
    NavTile::from_parts(parts)
}

#[test]
fn overlapping_detail_ranges_are_refused() {
    // Adjacent ranges, and empty ones anywhere, are taken.
    assert!(detail_tile([(0, 2), (2, 2), (4, 2), (6, 2)]).is_ok());
    assert!(detail_tile([(6, 2), (0, 2), (4, 2), (2, 2)]).is_ok());
    assert!(detail_tile([(0, 2), (0, 0), (2, 0), (2, 2)]).is_ok());
    // Ranges that share a triangle are refused before any triangle is read, so a tile of P
    // polygons cannot make the check read the same triangles P times.
    for ranges in [
        [(0, 2), (1, 2), (4, 2), (6, 2)],
        [(0, 8), (2, 2), (4, 2), (6, 2)],
        [(0, 2), (2, 2), (4, 2), (0, 2)],
    ] {
        match detail_tile(ranges) {
            Err(NavError::Corrupt(why)) => assert!(why.contains("share"), "{why}"),
            other => panic!("{ranges:?}: {other:?}"),
        }
    }
}

#[test]
fn a_queued_request_can_be_given_a_new_goal() {
    let mut mesh = NavMesh::new();
    mesh.add_tile(plain(0, 0)).unwrap();
    let mut requests = PathRequests::deterministic();
    let ask = |x| {
        PathQuery::new(
            1,
            NavLayer(0),
            wp(1.0, 0.0, 1.0),
            PathGoal::Point(wp(x, 0.0, 7.0)),
        )
    };
    let first = requests.request(ask(3.0));
    let second = requests.request(ask(5.0));
    let goal = wp(7.0, 0.0, 1.0);
    assert!(requests.retarget(first, wp(2.0, 0.0, 1.0), PathGoal::Point(goal)));
    let one = PathBudget {
        slice_max_nodes: 1,
        max_nodes_per_tick: 1,
        ..PathBudget::default()
    };
    requests.update(&mesh, &one);
    // Its search has begun, and it kept its place before the second.
    assert!(!requests.retarget(first, wp(2.0, 0.0, 1.0), PathGoal::Point(goal)));
    assert!(requests.retarget(second, wp(2.0, 0.0, 1.0), PathGoal::Point(goal)));
    requests.update(&mesh, &PathBudget::default());
    let done = requests.take(first).unwrap();
    assert!(done.corridor.unwrap().target().distance(goal) < 0.01);
    assert!(!requests.retarget(first, goal, PathGoal::Point(goal)));
}

#[test]
fn climb_links_round_trip_and_old_files_still_read() {
    let mut parts = TileParts {
        key: Some(NavTileKey {
            x: 0,
            z: 0,
            layer: NavLayer(0),
        }),
        agent: AgentProfile::default(),
        size_m: 8.0,
        verts: vec![[0.0; 3], [0.0, 0.0, 8.0], [8.0, 0.0, 8.0], [8.0, 0.0, 0.0]],
        polys: vec![NavPoly {
            verts: [0, 1, 2, 3, 0, 0],
            neis: [0; 6],
            vert_count: 4,
            area: AreaId::WALKABLE,
        }],
        ..TileParts::default()
    };
    let end = |x: f64, y: f64| wp(x, y, 1.0);
    let climb = NavLink::climb(end(1.0, 0.0), end(2.0, 3.0), 0.5, true);
    // 3 m up, half a metre over the lip and back, 1 m across.
    assert!((climb.cost - (5.0 - 10f32.sqrt())).abs() < 1e-4);
    let jump = NavLink::new(NavLinkKind::Custom(22), end(1.0, 0.0), end(2.0, 0.0), true);
    parts.links = vec![jump.clone(), climb.clone()];
    let bytes = encode_tiles(&[&NavTile::from_parts(parts.clone()).unwrap()]);
    let back = decode_tiles(&bytes).unwrap();
    assert_eq!(back[0].links(), [jump.clone(), climb]);

    // A version 2 file is the same without the lips.
    parts.links = vec![jump.clone()];
    let new = encode_tiles(&[&NavTile::from_parts(parts.clone()).unwrap()]);
    let mut old = new[..new.len() - 4].to_vec();
    old[4..6].copy_from_slice(&2u16.to_le_bytes());
    assert_eq!(decode_tiles(&old).unwrap()[0].links(), [jump]);
    // Its custom kind 23 has the climb link's code now.
    let kind = old.len() - (1 + 48 + 8 + 1 + 1 + 1 + 1);
    assert_eq!(old[kind], 30);
    old[kind] = 31;
    assert!(matches!(decode_tiles(&old), Err(NavError::Corrupt(_))));

    let refused = |l: NavLink| {
        let mut parts = parts.clone();
        parts.links = vec![l];
        NavTile::from_parts(parts).is_err()
    };
    let link = |kind| NavLink::new(kind, end(1.0, 0.0), end(2.0, 0.0), true);
    assert!(refused(link(NavLinkKind::Custom(23))));
    let lipped = |kind, lip_m| NavLink {
        lip_m,
        ..link(kind)
    };
    assert!(refused(lipped(NavLinkKind::Climb, -1.0)));
    assert!(refused(lipped(NavLinkKind::Climb, f32::NAN)));
    assert!(refused(lipped(NavLinkKind::Vault, 1.0)));

    let mut costs = LinkCosts::default();
    let dear = LinkCost {
        extra_m: 9.0,
        pace: 0.1,
        settle_s: 0.0,
    };
    let custom = costs.get(NavLinkKind::Custom(3));
    costs.set(NavLinkKind::Climb, dear);
    assert_eq!(costs.get(NavLinkKind::Climb), dear);
    assert_eq!(costs.get(NavLinkKind::Custom(3)), custom);
}

/// This crate is optimised in debug builds too (BUILD-54), and overflow still panics in them.
#[test]
fn a_debug_build_keeps_its_checks() {
    let exe = std::env::current_exe().unwrap();
    if !exe.components().any(|part| part.as_os_str() == "debug") {
        return;
    }
    assert!(std::hint::black_box(cfg!(debug_assertions)));
    let adds = || std::hint::black_box(u8::MAX) + std::hint::black_box(1);
    assert!(std::panic::catch_unwind(adds).is_err());
}
