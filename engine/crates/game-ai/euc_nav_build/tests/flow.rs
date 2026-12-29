//! Flow fields for shared goals, and the crowd on jobs (NAV-24): routes read from a field cost
//! what a search from each start would, a horde follows one field as its goal moves without a
//! path request, groups form and dissolve at their thresholds, small groups are served though
//! their goal never stops, and the crowd steps the same at any worker count.

use std::sync::Arc;

use euc_kernel::{JobMode, JobSystem};
use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

const L: NavLayer = NavLayer(0);
const DT: f32 = 1.0 / 60.0;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn mesh_of(input: &NavInput) -> NavMesh {
    let config = NavBuildConfig {
        voxel_size_m: 0.2,
        tile_size_m: 16.0,
        ..NavBuildConfig::default()
    };
    bake_level(input, WorldPos::ORIGIN, &AgentProfile::default(), &config)
        .unwrap()
        .into_mesh()
        .unwrap()
}

/// A yard, 48 by 32 m, with crates strewn over it and a wall across the middle with two gaps.
fn yard() -> NavInput {
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, 48.0, 32.0, 0.0);
    for (z0, z1) in [(0.0, 6.0), (9.0, 23.0), (26.0, 32.0)] {
        input.geometry.add_box(v(23.85, 0.0, z0), v(24.15, 3.0, z1));
    }
    let mut rng = Rng::stream(7, StreamId::from_name("crates"));
    for _ in 0..24 {
        let (x, z) = (2.0 + rng.f32() * 44.0, 2.0 + rng.f32() * 28.0);
        if (x - 24.0).abs() > 3.0 {
            input
                .geometry
                .add_box(v(x, 0.0, z), v(x + 1.2, 1.5, z + 1.2));
        }
    }
    input
}

/// The yard with a dear band of ground, a deck reached by a one-way drop off it and a ladder up
/// to it, and a third way through the wall whose gate is shut.
fn linked_yard() -> NavMesh {
    let mut input = yard();
    input.volumes.push(AreaVolume {
        min: v(10.0, -1.0, 0.0),
        max: v(14.0, 1.0, 20.0),
        area: AreaId(3),
    });
    input.geometry.add_floor(50.0, 0.0, 60.0, 32.0, 4.0);
    let mut mesh = mesh_of(&input);
    let link = |kind, a, b, both| NavLink::new(kind, a, b, both);
    mesh.add_link(
        L,
        link(
            NavLinkKind::Drop,
            wp(51.0, 4.0, 4.0),
            wp(46.5, 0.0, 4.0),
            false,
        ),
    )
    .unwrap();
    mesh.add_link(
        L,
        link(
            NavLinkKind::Ladder,
            wp(46.5, 0.0, 28.0),
            wp(51.0, 4.0, 28.0),
            true,
        ),
    )
    .unwrap();
    let mut door = link(
        NavLinkKind::Door,
        wp(22.5, 0.0, 16.0),
        wp(25.5, 0.0, 16.0),
        true,
    );
    door.gate = Some(GateId(1));
    mesh.add_link(L, door).unwrap();
    mesh.set_gate_open(GateId(1), false);
    assert!(mesh.links().all(|(_, _, joined)| joined));
    mesh
}

fn spots(mesh: &NavMesh, seed: u64, n: usize, filter: &QueryFilter) -> Vec<(PolyRef, WorldPos)> {
    let mut rng = Rng::stream(seed, StreamId::from_name("spots"));
    (0..n)
        .map(|_| {
            mesh.random_point(L, wp(24.0, 0.0, 16.0), 60.0, filter, &mut rng)
                .unwrap()
        })
        .collect()
}

#[test]
fn field_routes_cost_what_a_search_from_each_start_does() {
    let dear = QueryFilter::default().with_area_cost(AreaId(3), 5.0);
    let plain = QueryFilter::default();
    let maps = [
        ("yard", mesh_of(&yard()), plain),
        ("linked yard", linked_yard(), dear),
        ("maze", mesh_of(&test_maps::maze(3, 12).input), plain),
        ("storeys", mesh_of(&test_maps::multi_storey().input), plain),
    ];
    let everything = PathCostLimits {
        max_nodes: usize::MAX,
        max_cost: f32::INFINITY,
    };
    for (name, mesh, filter) in &maps {
        let mut search = PathCostQuery::new();
        let (mut worst, mut over, mut n) = (0.0f32, 0, 0);
        let (mut worst_len, mut over_len) = (0.0f64, 0);
        let mut links = 0;
        for (g, (_, goal)) in spots(mesh, 11, 8, filter).into_iter().enumerate() {
            let query = FlowFieldQuery {
                filter: *filter,
                ..FlowFieldQuery::new(L, goal)
            };
            let field = FlowField::build(mesh, &query).unwrap();
            assert!(field.is_complete());
            for (poly, from) in spots(mesh, 100 + g as u64, 32, filter) {
                let ext = v(0.5, 0.6, 0.5);
                let best = search.run(mesh, L, from, goal, ext, filter, everything);
                let Ok(best) = best.cost else {
                    assert!(field.corridor_from(mesh, poly, from).is_none());
                    continue;
                };
                let cost = field.cost_from(mesh, poly, from).unwrap();
                let route = field.corridor_from(mesh, poly, from).unwrap();
                assert!(route.is_valid(mesh) && route.target() == field.goal());
                for step in route.steps() {
                    if let CorridorStep::Link { link, reverse } = step {
                        links += 1;
                        assert!(mesh.link_passable(*link, filter), "{name}: a shut gate");
                        assert!(
                            !reverse || mesh.link(*link).unwrap().bidirectional,
                            "{name}: up a one-way drop"
                        );
                    }
                }
                n += 1;
                let ratio = (cost + 0.1) / (best + 0.1);
                worst = worst.max(ratio);
                over += usize::from(ratio > 1.10);
                if *name != "linked yard" {
                    let own = mesh.find_path(L, from, goal, ext, filter).unwrap();
                    let ratio = (route.length_m() + 0.1) / (own.length_m() + 0.1);
                    worst_len = worst_len.max(ratio);
                    over_len += usize::from(ratio > 1.10);
                }
            }
        }
        println!("{name}: {n} routes, worst cost {worst:.3}, length {worst_len:.3} ({over_len} over 1.10), {links} links");
        assert!(n >= 200, "{name}: {n} routes");
        assert!(worst <= 1.25 && over * 100 <= n, "{name}: {worst}, {over}");
        assert!(
            worst_len <= 1.25 && over_len * 100 <= n,
            "{name}: string-pulled {worst_len}, {over_len}"
        );
        assert_eq!(links > 0, *name == "linked yard", "{name}");
    }
}

/// Points on open ground that a goal walks between, corner to corner.
fn walk(at: f64) -> WorldPos {
    let stops = [
        (44.0, 4.5),
        (24.0, 7.5),
        (4.0, 16.0),
        (24.0, 24.5),
        (44.0, 28.0),
    ];
    let leg = at.rem_euclid(stops.len() as f64);
    let (a, b) = (stops[leg as usize], stops[(leg as usize + 1) % stops.len()]);
    let t = leg.fract();
    wp(a.0 + (b.0 - a.0) * t, 0.0, a.1 + (b.1 - a.1) * t)
}

struct Horde {
    crowd: Crowd,
    requests: PathRequests,
    ids: Vec<CrowdAgentId>,
    budget: PathBudget,
}

impl Horde {
    fn new(mesh: &NavMesh, n: usize, config: CrowdConfig) -> Self {
        let mut crowd = Crowd::new(config);
        let plain = QueryFilter::default();
        let ids = spots(mesh, 5, n, &plain)
            .into_iter()
            .map(|(_, at)| {
                crowd
                    .add_agent(mesh, at, CrowdAgentParams::default())
                    .unwrap()
            })
            .collect();
        Self {
            crowd,
            requests: PathRequests::deterministic(),
            ids,
            budget: PathBudget::default(),
        }
    }

    fn chase(&mut self, goal: WorldPos) {
        for id in &self.ids {
            self.crowd.set_target(*id, MoveTarget::Point(goal)).unwrap();
        }
    }

    fn step(&mut self, mesh: &NavMesh, jobs: Option<&JobSystem>) {
        self.requests.update(mesh, &self.budget);
        self.crowd.update_with(mesh, &mut self.requests, DT, jobs);
    }

    fn mean_distance(&self, goal: WorldPos) -> f64 {
        let sum: f64 = self
            .crowd
            .agents()
            .map(|(_, a)| a.position().distance(goal))
            .sum();
        sum / self.ids.len() as f64
    }
}

#[test]
fn a_horde_chases_a_moving_goal_on_one_field() {
    let mesh = mesh_of(&yard());
    let run = |config: CrowdConfig| {
        let mut horde = Horde::new(&mesh, 256, config);
        let mut goal = walk(0.0);
        for tick in 0..600 {
            goal = walk(f64::from(tick) / 400.0);
            horde.chase(goal);
            horde.step(&mesh, None);
            assert!(horde.crowd.flow_stats().nodes <= config.flow_nodes_per_tick);
        }
        (horde.mean_distance(goal), horde)
    };
    let config = CrowdConfig {
        flow_nodes_per_tick: 64,
        ..CrowdConfig::default()
    };
    let (with, on) = run(config);
    let (without, off) = run(CrowdConfig {
        flow_min_agents: usize::MAX,
        ..config
    });
    let stats = on.crowd.flow_stats();
    println!(
        "field: {stats:?}, mean distance {with:.2} m; own paths: {} nodes, {without:.2} m",
        off.requests.total_nodes
    );
    assert_eq!((stats.fields, stats.followers), (1, 256));
    assert_eq!(on.requests.total_nodes, 0, "no agent planned a path");
    assert!(stats.refreshes > 10);
    assert!(stats.total_nodes * 10 <= off.requests.total_nodes);
    assert!(with <= without * 1.10 + 1.0, "{with} against {without}");
}

#[test]
fn a_fast_goal_and_changing_tiles_never_leave_followers_without_a_way() {
    let mut mesh = mesh_of(&yard());
    // The goal is in another polygon every tick, and a tile is swapped every third.
    let goals: Vec<WorldPos> = spots(&mesh, 21, 64, &QueryFilter::default())
        .into_iter()
        .map(|(_, at)| at)
        .collect();
    let keys: Vec<NavTileKey> = mesh.tiles().map(NavTile::key).collect();
    let mut horde = Horde::new(
        &mesh,
        96,
        CrowdConfig {
            flow_nodes_per_tick: 40,
            ..CrowdConfig::default()
        },
    );
    let mut followed = vec![false; horde.ids.len()];
    for tick in 0..400usize {
        if tick % 3 == 0 {
            let key = keys[(tick / 3) % keys.len()];
            let tile = NavTile::from_parts(mesh.tile(key).unwrap().to_parts()).unwrap();
            mesh.replace_tile(Arc::new(tile)).unwrap();
        }
        horde.chase(goals[tick % goals.len()]);
        horde.step(&mesh, None);
        for (id, a) in horde.crowd.agents() {
            let seen = &mut followed[id.0 as usize];
            assert!(
                !*seen || a.follows_flow_field(),
                "tick {tick}: {id:?} {:?}",
                a.state()
            );
            *seen |= a.follows_flow_field();
        }
    }
    let stats = horde.crowd.flow_stats();
    println!("{stats:?}");
    assert!(followed.iter().all(|f| *f));
    assert!(stats.refreshes > 40);
    assert_eq!(horde.requests.total_nodes, 0);
}

#[test]
fn fields_form_at_the_threshold_and_dissolve_below_half() {
    let mesh = mesh_of(&yard());
    let mut horde = Horde::new(&mesh, 32, CrowdConfig::default());
    let goal = walk(0.0);
    for id in &horde.ids[..31] {
        horde
            .crowd
            .set_target(*id, MoveTarget::Point(goal))
            .unwrap();
    }
    horde.step(&mesh, None);
    assert_eq!(horde.crowd.flow_stats().fields, 0);
    horde.chase(goal);
    horde.step(&mesh, None);
    horde.step(&mesh, None);
    let stats = horde.crowd.flow_stats();
    assert_eq!((stats.fields, stats.followers), (1, 32));
    let paths = |c: &mut Crowd| {
        c.drain_events()
            .iter()
            .filter(|e| matches!(e, CrowdEvent::PathReady { .. }))
            .count()
    };
    assert_eq!(paths(&mut horde.crowd), 32, "each is told once");
    let field = horde.crowd.flow_field(horde.ids[0]).unwrap();
    assert!(field.covers(horde.crowd.agent(horde.ids[0]).unwrap().poly().unwrap()));

    for id in &horde.ids[16..] {
        horde.crowd.set_target(*id, MoveTarget::Stop).unwrap();
    }
    horde.step(&mesh, None);
    let stats = horde.crowd.flow_stats();
    assert_eq!((stats.fields, stats.followers), (1, 16));
    // One more leaves: the rest walk on along the way they had while they plan their own.
    horde
        .crowd
        .set_target(horde.ids[15], MoveTarget::Stop)
        .unwrap();
    horde.step(&mesh, None);
    let stats = horde.crowd.flow_stats();
    assert_eq!((stats.fields, stats.followers), (0, 0));
    for id in &horde.ids[..15] {
        assert!(horde.crowd.agent(*id).unwrap().corridor().is_some());
    }
}

#[test]
fn a_goal_off_the_mesh_is_waited_for_where_it_left() {
    let mesh = mesh_of(&yard());
    let mut horde = Horde::new(&mesh, 40, CrowdConfig::default());
    let ground = wp(40.0, 0.0, 16.0);
    let jump = wp(40.0, 5.0, 16.0);
    horde.chase(ground);
    for _ in 0..5 {
        horde.step(&mesh, None);
    }
    horde.chase(jump);
    for _ in 0..1500 {
        horde.step(&mesh, None);
    }
    let sent = |c: &mut Crowd| {
        c.drain_events()
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    CrowdEvent::Arrived { .. } | CrowdEvent::PathFailed { .. }
                )
            })
            .count()
    };
    assert_eq!(horde.crowd.flow_stats().followers, 40);
    assert_eq!(sent(&mut horde.crowd), 0, "nobody arrived or gave up");
    assert!(horde.mean_distance(ground) < 6.0);

    // Without avoidance all of them stand on the spot, and arrive as soon as it is the goal again.
    // With it, who gets within the radius in a press of 40 is luck.
    let params = CrowdAgentParams {
        lod: CrowdLod::None,
        ..CrowdAgentParams::default()
    };
    let mut crowd = Crowd::new(CrowdConfig::default());
    let ids = horde.ids.iter().map(|id| {
        let at = horde.crowd.agent(*id).unwrap().position();
        crowd.add_agent(&mesh, at, params).unwrap()
    });
    horde.ids = ids.collect();
    horde.crowd = crowd;
    horde.chase(ground);
    for _ in 0..5 {
        horde.step(&mesh, None);
    }
    horde.crowd.drain_events();
    horde.chase(jump);
    for _ in 0..1500 {
        horde.step(&mesh, None);
    }
    assert_eq!(sent(&mut horde.crowd), 0, "nobody arrived or gave up");
    horde.chase(ground);
    for _ in 0..60 {
        horde.step(&mesh, None);
    }
    assert!(sent(&mut horde.crowd) > 30);
}

#[test]
fn a_small_group_is_served_though_its_goal_never_stops() {
    let mesh = mesh_of(&yard());
    let mut horde = Horde::new(&mesh, 31, CrowdConfig::default());
    horde.budget.max_nodes_per_tick = 32;
    let mut served = vec![false; 31];
    let mut arrived = vec![0; 31];
    let mut goal = walk(0.0);
    let mut ids = Vec::new();
    // Without avoidance nobody pushes anybody off the goal: this is about paths.
    let params = CrowdAgentParams {
        lod: CrowdLod::None,
        ..CrowdAgentParams::default()
    };
    let mut crowd = Crowd::new(CrowdConfig::default());
    for id in &horde.ids {
        let at = horde.crowd.agent(*id).unwrap().position();
        ids.push(crowd.add_agent(&mesh, at, params).unwrap());
    }
    (horde.crowd, horde.ids) = (crowd, ids);
    for tick in 0..2400 {
        if tick < 600 {
            goal = walk(f64::from(tick) / 400.0);
            horde.chase(goal);
        }
        horde.step(&mesh, None);
        for e in horde.crowd.drain_events() {
            match e {
                CrowdEvent::PathReady { agent, .. } => served[agent.0 as usize] = true,
                CrowdEvent::Arrived { agent } if tick >= 600 => arrived[agent.0 as usize] += 1,
                _ => {}
            }
        }
        if tick == 300 {
            assert!(served.iter().all(|s| *s), "starved: {served:?}");
        }
    }
    println!("{} nodes, {arrived:?}", horde.requests.total_nodes);
    assert_eq!(horde.crowd.flow_stats().total_nodes, 0);
    assert!(horde.mean_distance(goal) < 0.5);
    // Those standing on it when it stopped had arrived already.
    assert!(arrived.iter().all(|n| *n <= 1) && arrived.iter().sum::<i32>() >= 20);
}

#[test]
fn the_crowd_steps_the_same_at_any_worker_count() {
    let mesh = linked_yard();
    let run = |jobs: Option<&JobSystem>| {
        let mut horde = Horde::new(&mesh, 120, CrowdConfig::default());
        let mut seen = Vec::new();
        for tick in 0..400 {
            let goal = walk(f64::from(tick) / 200.0);
            for (i, id) in horde.ids.iter().enumerate() {
                // Some go for the deck by the ladder, each by its own path.
                let to = if i % 8 == 0 {
                    wp(55.0, 4.0, 1.0 + i as f64 * 0.25)
                } else {
                    goal
                };
                horde.crowd.set_target(*id, MoveTarget::Point(to)).unwrap();
            }
            horde.crowd.assign_lods(&[goal]);
            horde.step(&mesh, jobs);
            for (_, a) in horde.crowd.agents() {
                let (p, w) = (a.position().0, a.velocity());
                seen.push([p.x, p.y, p.z].map(f64::to_bits));
                seen.push([w.x, w.y, w.z].map(|c| u64::from(c.to_bits())));
            }
        }
        let events = horde.crowd.drain_events();
        assert!(horde.crowd.flow_stats().followers > 90);
        assert!(events
            .iter()
            .any(|e| matches!(e, CrowdEvent::LinkFinished { .. })));
        (seen, events)
    };
    let alone = run(None);
    for workers in [1, 2, 5] {
        assert!(
            run(Some(&JobSystem::new(workers))) == alone,
            "{workers} workers"
        );
    }
    let shuffled = JobSystem::with_mode(4, JobMode::Shuffle { seed: 9 });
    assert!(run(Some(&shuffled)) == alone, "shuffled");
}

/// 1,000 agents chasing one moving goal over the medium level, mixed avoidance LOD: a step on one
/// thread, on jobs, and with every agent planning its own path. Run with
/// `cargo test -p euc_nav_build --release --test flow -- --ignored --nocapture bench`.
#[test]
#[ignore = "a benchmark"]
fn bench_crowd_1000() {
    let _alone = euc_verify_harness::bench::exclusive();
    let mesh = mesh_of(&test_maps::medium_level(1).input);
    let plain = QueryFilter::default();
    let mut rng = Rng::stream(4, StreamId::from_name("bench"));
    let mut spot = || {
        mesh.random_point(L, wp(48.0, 0.0, 48.0), 60.0, &plain, &mut rng)
            .unwrap()
            .1
    };
    let starts: Vec<WorldPos> = (0..1000).map(|_| spot()).collect();
    let (a, b) = (wp(60.0, 0.0, 70.0), wp(85.0, 0.0, 85.0));
    let run = |name: &str, config: CrowdConfig, jobs: Option<&JobSystem>| {
        let mut horde = Horde::new(&mesh, 0, config);
        for at in &starts {
            let id = horde
                .crowd
                .add_agent(&mesh, *at, CrowdAgentParams::default())
                .unwrap();
            horde.ids.push(id);
        }
        let mut tick = 0;
        let mut step = || {
            let t = f64::from(tick % 600) / 600.0;
            let goal = a.offset(b.relative_to(a) * t as f32);
            tick += 1;
            horde.chase(goal);
            horde.crowd.assign_lods(&[goal]);
            horde.step(&mesh, jobs);
        };
        for _ in 0..30 {
            step();
        }
        let mut samples = euc_verify_harness::bench::measure(name, step);
        samples.sort_by(f64::total_cmp);
        println!(
            "{name}: median {:.3} ms, worst {:.3} ms; {:?}, {} path nodes",
            samples[samples.len() / 2],
            samples[samples.len() - 1],
            horde.crowd.flow_stats(),
            horde.requests.total_nodes
        );
    };
    let config = CrowdConfig::default();
    let jobs = JobSystem::new(3);
    run("euc_nav::bench_crowd_1000", config, Some(&jobs));
    run("euc_nav::bench_crowd_1000_one_thread", config, None);
    let own = CrowdConfig {
        flow_min_agents: usize::MAX,
        ..config
    };
    run("euc_nav::bench_crowd_1000_own_paths", own, None);
    let field = || {
        let query = FlowFieldQuery::new(L, a);
        FlowField::build(&mesh, &query).unwrap().settled_count()
    };
    let mut samples = euc_verify_harness::bench::measure("euc_nav::bench_flow_field", field);
    samples.sort_by(f64::total_cmp);
    println!(
        "whole field, {} polygons, {} steps: median {:.3} ms",
        mesh.poly_count(),
        field(),
        samples[samples.len() / 2]
    );
}
