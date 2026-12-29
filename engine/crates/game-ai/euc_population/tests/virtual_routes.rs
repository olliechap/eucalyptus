//! Routes of virtual trips on lanes, searched in parts (POP-30): a step searches so many nodes and
//! no more, a long trip goes direct until its route is there, and nobody waits for ever.

use euc_kernel::{JobMode, JobSystem};
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_nav::{LaneChunk, LaneCost, LaneGraph, LaneKind, LaneKindMask, LanePlanner};
use euc_population::{
    ActivityRef, AgentId, AgentKind, ArchetypeId, CoarsePoint, CoarseRouter, Errand, LaneRouter,
    LaneRoutes, RouteId, RoutePart, VirtualAgent, VirtualAgentStore, VirtualMotion, VirtualPlanner,
    VirtualSim, VirtualSimConfig, VirtualStats, MAX_WAITING,
};

#[path = "support/roads.rs"]
mod roads;

const SIDE_M: f64 = 1_100.0;

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A town of 12 by 12 junctions, and its chunks.
fn town() -> (LaneGraph, Vec<LaneChunk>) {
    let chunks = roads::grid(12, 100.0).chunks();
    (roads::graph_of(chunks.clone()), chunks)
}

fn middle() -> [WorldPos; 1] {
    [at(SIDE_M / 2.0, SIDE_M / 2.0)]
}

fn car(id: u64, pos: WorldPos, until_tick: u64) -> VirtualAgent {
    VirtualAgent::new(
        AgentId(id),
        AgentKind::Vehicle,
        ArchetypeId(1),
        id,
        pos,
        ActivityRef(0),
        until_tick,
    )
}

/// Each agent goes once to the place of its number, and stays there.
struct To(Vec<WorldPos>);

impl VirtualPlanner for To {
    fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
        Errand {
            activity: ActivityRef(1),
            destination: self.0[agent.id.0 as usize],
            dwell_s: 1.0e6,
        }
    }
}

/// To random places in the town, all the time.
struct Roam;

impl VirtualPlanner for Roam {
    fn next_errand(&self, _: &VirtualAgent, rng: &mut Rng) -> Errand {
        Errand {
            activity: ActivityRef(rng.range_u32(0..4)),
            destination: at(rng.f64() * SIDE_M, rng.f64() * SIDE_M),
            dwell_s: 5.0 + rng.f32() * 20.0,
        }
    }
}

/// Counts what is asked of a router in a step.
struct Counted<R> {
    router: R,
    nodes: u32,
    found: u32,
}

impl<R: CoarseRouter> CoarseRouter for Counted<R> {
    fn route(
        &mut self,
        kind: AgentKind,
        from: WorldPos,
        to: WorldPos,
        out: &mut Vec<CoarsePoint>,
    ) -> bool {
        self.router.route(kind, from, to, out)
    }

    fn route_part(
        &mut self,
        kind: AgentKind,
        from: WorldPos,
        to: WorldPos,
        nodes: &mut u32,
        out: &mut Vec<CoarsePoint>,
    ) -> RoutePart {
        let before = *nodes;
        let part = self.router.route_part(kind, from, to, nodes, out);
        self.nodes += before - *nodes;
        self.found += u32::from(part == RoutePart::There);
        part
    }
}

/// A router that only has whole routes, as a game's own.
struct Whole<'a>(LaneRouter<'a>);

impl CoarseRouter for Whole<'_> {
    fn route(
        &mut self,
        kind: AgentKind,
        from: WorldPos,
        to: WorldPos,
        out: &mut Vec<CoarsePoint>,
    ) -> bool {
        self.0.route(kind, from, to, out)
    }
}

/// Agents that all set out in tick 1, with every one looked at in every tick.
struct Crowd {
    sim: VirtualSim,
    store: VirtualAgentStore,
    routes: LaneRoutes,
    goals: To,
    tick: u64,
}

impl Crowd {
    fn new(trips: &[(WorldPos, WorldPos)], nodes: u32) -> Self {
        let config = VirtualSimConfig {
            near_hz: 60.0,
            routes_per_tick: 100,
            route_nodes_per_tick: nodes,
            ..VirtualSimConfig::default()
        };
        let mut store = VirtualAgentStore::new(Default::default());
        for (id, (from, _)) in trips.iter().enumerate() {
            store.insert(car(id as u64, *from, 1)).unwrap();
        }
        let mut crowd = Self {
            sim: VirtualSim::new(config).unwrap(),
            store,
            routes: LaneRoutes::default(),
            goals: To(trips.iter().map(|(_, to)| *to).collect()),
            tick: 0,
        };
        // The agents come in.
        crowd.step_with(&mut euc_population::NoRouter);
        crowd
    }

    fn step_with(&mut self, router: &mut impl CoarseRouter) -> VirtualStats {
        let (store, goals) = (&mut self.store, &self.goals);
        self.sim
            .step(self.tick, &middle(), store, goals, router, None);
        self.tick += 1;
        self.sim.stats()
    }

    fn step(&mut self, g: &LaneGraph) -> VirtualStats {
        let mut routes = std::mem::take(&mut self.routes);
        let stats = self.step_with(&mut LaneRouter::kept(g, &mut routes));
        self.routes = routes;
        stats
    }

    fn route(&self, id: u64) -> Option<RouteId> {
        match self.store.get(AgentId(id)).unwrap().motion {
            VirtualMotion::Travel { route, .. } => route,
            VirtualMotion::Dwell { .. } => None,
        }
    }
}

const ACROSS: (f64, f64) = (20.0, 1_080.0);

/// Right across the town, and a little apart from others so that no two share a route.
fn across(k: usize) -> (WorldPos, WorldPos) {
    let off = 100.0 * k as f64;
    (at(ACROSS.0, off), at(ACROSS.1, 1_100.0 - off))
}

/// The nodes that a car's route needs.
fn nodes_of(g: &LaneGraph, (from, to): (WorldPos, WorldPos)) -> u32 {
    let cost = LaneCost {
        kinds: LaneKindMask::of(LaneKind::Car).with(LaneKind::Bus),
        ..LaneCost::default()
    };
    let near = |pos| {
        g.nearest_lane(pos, euc_math::Vec3::ZERO, cost.kinds)
            .unwrap()
    };
    let mut left = u32::MAX;
    let mut planner = LanePlanner::new();
    planner.begin(g, near(from), near(to), &cost).unwrap();
    planner.go_on(g, &mut left).unwrap().unwrap();
    u32::MAX - left
}

#[test]
fn a_long_route_comes_later() {
    let (g, _) = town();
    let long = across(2);
    let short = (at(120.0, 0.0), at(280.0, 0.0));
    let needs = nodes_of(&g, long);
    assert!(needs > 200 && nodes_of(&g, short) <= 40, "{needs}");
    let mut crowd = Crowd::new(&[short, long], 40);
    // The short one takes its nodes first, in the tick in which both set out.
    let stats = crowd.step(&g);
    assert_eq!((stats.routed, stats.direct, stats.waiting), (1, 1, 1));
    assert!(crowd.route(0).is_some() && crowd.route(1).is_none());
    let mut waited = 0;
    while crowd.route(1).is_none() {
        let was = crowd.store.get(AgentId(1)).unwrap();
        let VirtualMotion::Travel {
            depart_tick,
            arrive_tick,
            ..
        } = was.motion
        else {
            panic!("{was:?}");
        };
        assert_eq!(depart_tick, 1);
        assert!(arrive_tick > crowd.tick);
        crowd.step(&g);
        waited += 1;
    }
    let first = 40 - nodes_of(&g, short);
    assert_eq!(waited, (needs - first).div_ceil(40));
    assert_eq!(crowd.sim.stats().routed, 1);
    assert_eq!(crowd.sim.stats().waiting, 0);

    // As if it had had its route from the beginning.
    let mut whole = Crowd::new(&[short, long], 40);
    while whole.tick < crowd.tick {
        whole.step_with(&mut LaneRouter::new(&g));
    }
    let records = [&crowd, &whole].map(|of| of.store.get(AgentId(1)).unwrap());
    assert_eq!(records[0], records[1]);
    let points = [&crowd, &whole].map(|of| {
        let routes = of.store.routes();
        routes.points(of.route(1).unwrap()).unwrap().to_vec()
    });
    assert!(points[0].len() > 20);
    assert_eq!(points[0], points[1]);
}

#[test]
fn never_more_than_its_nodes() {
    let (g, _) = town();
    let mut rng = Rng::stream(1, StreamId::from_name("crowd"));
    let mut store = VirtualAgentStore::new(Default::default());
    let mut goals = Vec::new();
    for id in 0..5_000u64 {
        let from = at(rng.f64() * SIDE_M, rng.f64() * SIDE_M);
        let mut far = |a: f64| if a < SIDE_M / 2.0 { a + 700.0 } else { a - 700.0 } + rng.f64();
        goals.push(at(far(from.0.x), far(from.0.z)));
        store.insert(car(id, from, 60)).unwrap();
    }
    let goals = To(goals);
    let config = VirtualSimConfig::default();
    let mut sim = VirtualSim::new(config).unwrap();
    let mut routes = LaneRoutes::default();
    let (mut most, mut waiting, mut routed, mut busy) = (0, 0, 0, 0);
    for tick in 0..600 {
        let mut router = Counted {
            router: LaneRouter::kept(&g, &mut routes),
            nodes: 0,
            found: 0,
        };
        sim.step(tick, &middle(), &mut store, &goals, &mut router, None);
        let stats = sim.stats();
        assert!(router.nodes <= config.route_nodes_per_tick, "{tick}");
        most = most.max(router.nodes);
        waiting = waiting.max(stats.waiting);
        busy += u32::from(stats.waiting > 0);
        routed += stats.routed;
        assert_eq!(store.routes().is_empty(), routed == 0);
    }
    println!("{most} nodes in a tick, {waiting} wait, {routed} routed, {busy} ticks");
    assert_eq!(most, config.route_nodes_per_tick);
    assert_eq!(waiting, MAX_WAITING as u32);
    assert!(routed > 40 && busy > 60);
    assert_eq!(sim.stats().waiting, 0);
}

#[test]
fn two_wait_for_one_route() {
    let (g, _) = town();
    let (from, to) = across(3);
    let beside = (from.offset(euc_math::Vec3::new(1.0, 0.0, 1.0)), to);
    let mut crowd = Crowd::new(&[across(1), (from, to), beside], 100);
    let (mut found, mut routed, mut first) = (0, 0, None);
    for _ in 0..60 {
        let mut routes = std::mem::take(&mut crowd.routes);
        let mut router = Counted {
            router: LaneRouter::kept(&g, &mut routes),
            nodes: 0,
            found: 0,
        };
        let stats = crowd.step_with(&mut router);
        found += router.found;
        crowd.routes = routes;
        routed += stats.routed;
        first = first.or(Some(stats.waiting));
        // The two get it in the same tick.
        assert_eq!(crowd.route(1), crowd.route(2));
    }
    assert_eq!(first, Some(3));
    assert_eq!((found, routed), (2, 3));
    let shared = crowd.route(1).unwrap();
    assert_eq!(crowd.store.routes().refs(shared), 2);
}

#[test]
fn a_chunk_ends_the_search() {
    let (mut g, chunks) = town();
    let mut crowd = Crowd::new(&[across(1), across(3)], 100);
    assert_eq!(crowd.step(&g).waiting, 2);
    assert_eq!(crowd.step(&g).waiting, 2);
    // One far from both ways goes.
    assert!(g.remove_chunk(chunks.last().unwrap().key));
    assert_eq!(crowd.step(&g).waiting, 1);
    for _ in 0..60 {
        crowd.step(&g);
    }
    assert!(crowd.route(0).is_none() && crowd.route(1).is_some());
}

#[test]
fn streaming_all_the_time() {
    let (mut g, chunks) = town();
    let chunk = chunks.last().unwrap();
    // Every fourth goes one block, the others right across.
    let trips: Vec<_> = (0..40usize)
        .map(|k| {
            let off = 25.0 * k as f64;
            if k % 4 == 3 {
                (at(120.0, off), at(280.0, off))
            } else {
                (at(ACROSS.0, off), at(ACROSS.1, SIDE_M - off))
            }
        })
        .collect();
    let mut crowd = Crowd::new(&trips, 100);
    let mut routed = 0;
    for tick in 0..=MAX_WAITING as u32 {
        if tick % 2 == 0 {
            assert!(g.remove_chunk(chunk.key));
        } else {
            g.insert_chunk(chunk.clone()).unwrap();
        }
        let stats = crowd.step(&g);
        routed += stats.routed;
        // At least one goes in each tick.
        assert!(stats.waiting <= MAX_WAITING as u32 - tick, "{stats:?}");
    }
    assert!(routed >= 5, "{routed}");
}

/// The town's own traffic for 10,000 ticks: the state hash in every 1,000th.
fn city(g: &LaneGraph, jobs: Option<&JobSystem>, nodes: u32, whole: bool) -> Vec<u64> {
    let mut rng = Rng::stream(5, StreamId::from_name("city"));
    let mut store = VirtualAgentStore::new(Default::default());
    for id in 0..1_000 {
        let pos = at(rng.f64() * SIDE_M, rng.f64() * SIDE_M);
        let until = u64::from(rng.range_u32(0..1_200));
        store.insert(car(id, pos, until)).unwrap();
    }
    let config = VirtualSimConfig {
        near_hz: 6.0,
        far_hz: 0.6,
        route_nodes_per_tick: nodes,
        ..VirtualSimConfig::default()
    };
    let mut sim = VirtualSim::new(config).unwrap();
    let mut routes = LaneRoutes::default();
    let (mut hashes, mut waited, mut routed) = (Vec::new(), 0, 0);
    for tick in 0..10_000u64 {
        // Part of the town is far off.
        let source = [at(-1_300.0 + tick as f64 * 0.1, 300.0)];
        if whole {
            let mut router = Whole(LaneRouter::new(g));
            sim.step(tick, &source, &mut store, &Roam, &mut router, jobs);
        } else {
            let mut router = LaneRouter::kept(g, &mut routes);
            sim.step(tick, &source, &mut store, &Roam, &mut router, jobs);
        }
        waited += u32::from(sim.stats().waiting > 0);
        routed += sim.stats().routed;
        if tick % 1_000 == 999 {
            hashes.push(store.state_hash());
        }
    }
    println!("{waited} ticks with some that wait, {routed} routed");
    assert_eq!(waited == 0, whole);
    assert!(routed > 1_000, "{routed}");
    hashes
}

#[test]
fn a_games_router_is_as_before() {
    let (g, _) = town();
    let first = city(&g, None, 1, true);
    assert_eq!(city(&g, None, 600, true), first);
    let jobs = JobSystem::new(3);
    assert_eq!(city(&g, Some(&jobs), 600, true), first);
}

#[test]
fn the_same_with_workers_in_parts() {
    let (g, _) = town();
    let first = city(&g, None, 150, false);
    let shuffled = JobSystem::with_mode(0, JobMode::Shuffle { seed: 11 });
    for jobs in [JobSystem::new(2), JobSystem::new(5), shuffled] {
        assert_eq!(city(&g, Some(&jobs), 150, false), first);
    }
}
