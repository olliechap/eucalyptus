//! The virtual simulation (POP-03): agents near a source step at 1 Hz and follow routes, the
//! rest step at 0.1 Hz and only notice that a dwell or a trip ended, and the city comes out
//! the same at any worker count (the gate).

use euc_kernel::{JobMode, JobSystem};
use euc_math::{DVec3, Rng, WorldPos};
use euc_population::{
    ActivityRef, AgentId, AgentKind, ArchetypeId, CoarsePoint, CoarseRouter, Errand, NoRouter,
    PopTier, VirtualAgent, VirtualAgentStore, VirtualBand, VirtualMotion, VirtualPlanner,
    VirtualSim, VirtualSimConfig, VirtualStats,
};
use euc_world::GridDesc;

const SEED: u64 = 0x5eed;

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// Errands to random places in a square, staying 20 to 60 s.
struct BoxPlanner {
    half: f64,
}

impl VirtualPlanner for BoxPlanner {
    fn next_errand(&self, agent: &VirtualAgent, rng: &mut Rng) -> Errand {
        let x = (rng.f64() * 2.0 - 1.0) * self.half;
        let z = (rng.f64() * 2.0 - 1.0) * self.half;
        Errand {
            activity: ActivityRef(agent.cursor % 4),
            destination: at(x, z),
            dwell_s: 20.0 + rng.f32() * 40.0,
        }
    }
}

/// Always the same place and dwell.
struct FixedPlanner {
    to: WorldPos,
    dwell_s: f32,
}

impl VirtualPlanner for FixedPlanner {
    fn next_errand(&self, _: &VirtualAgent, _: &mut Rng) -> Errand {
        Errand {
            activity: ActivityRef(7),
            destination: self.to,
            dwell_s: self.dwell_s,
        }
    }
}

/// An L-shaped route: along x first, then z, at 12 m/s for vehicles and 1.4 m/s on foot.
#[derive(Default)]
struct GridRouter {
    calls: u32,
}

impl CoarseRouter for GridRouter {
    fn route(
        &mut self,
        kind: AgentKind,
        from: WorldPos,
        to: WorldPos,
        out: &mut Vec<CoarsePoint>,
    ) -> bool {
        self.calls += 1;
        out.clear();
        let v = if kind == AgentKind::Vehicle {
            12.0
        } else {
            1.4
        };
        let corner = at(to.0.x, from.0.z);
        let t1 = (corner.0.x - from.0.x).abs() / v;
        let t2 = t1 + (to.0.z - corner.0.z).abs() / v;
        out.push(CoarsePoint {
            pos: from,
            t_s: 0.0,
        });
        out.push(CoarsePoint {
            pos: corner,
            t_s: t1 as f32,
        });
        out.push(CoarsePoint {
            pos: to,
            t_s: t2 as f32,
        });
        true
    }
}

fn agent(id: u64, kind: AgentKind, pos: WorldPos, until_tick: u64) -> VirtualAgent {
    VirtualAgent::new(
        AgentId(id),
        kind,
        ArchetypeId(1),
        SEED,
        pos,
        ActivityRef(0),
        until_tick,
    )
}

fn sim(config: VirtualSimConfig) -> VirtualSim {
    VirtualSim::new(config).unwrap()
}

fn add(total: &mut VirtualStats, s: VirtualStats) {
    total.stepped_near += s.stepped_near;
    total.stepped_far += s.stepped_far;
    total.live += s.live;
    total.errands += s.errands;
    total.arrivals += s.arrivals;
    total.routed += s.routed;
    total.routes_built += s.routes_built;
    total.direct += s.direct;
}

#[test]
fn near_agents_step_at_1_hz_and_far_agents_at_0_1_hz() {
    let mut store = VirtualAgentStore::new(GridDesc::default());
    // Dwelling for longer than the test: only the steps are counted.
    store
        .insert(agent(1, AgentKind::Pedestrian, at(100.0, 0.0), u64::MAX))
        .unwrap();
    store
        .insert(agent(2, AgentKind::Vehicle, at(5000.0, 0.0), u64::MAX))
        .unwrap();
    let mut sim = sim(VirtualSimConfig::default());
    let planner = BoxPlanner { half: 10.0 };
    let mut total = VirtualStats::default();
    let sources = [at(0.0, 0.0)];
    for tick in 0..=3600 {
        sim.step(tick, &sources, &mut store, &planner, &mut NoRouter, None);
        add(&mut total, sim.stats());
    }
    // One minute: 60 near steps, 6 far steps (each first due within its first second).
    assert_eq!(total.stepped_near, 60);
    assert_eq!(total.stepped_far, 6);
    assert_eq!(store.band(AgentId(1)), Some(VirtualBand::Near));
    assert_eq!(store.band(AgentId(2)), Some(VirtualBand::Far));
    assert_eq!(total.errands, 0);
}

#[test]
fn bands_follow_the_sources() {
    let mut store = VirtualAgentStore::new(GridDesc::default());
    store
        .insert(agent(1, AgentKind::Pedestrian, at(1000.0, 0.0), u64::MAX))
        .unwrap();
    let mut sim = sim(VirtualSimConfig::default());
    let planner = BoxPlanner { half: 10.0 };
    let mut run = |from: u64, to: u64, source: WorldPos, store: &mut VirtualAgentStore| {
        for tick in from..to {
            sim.step(tick, &[source], store, &planner, &mut NoRouter, None);
        }
    };
    run(0, 120, at(0.0, 0.0), &mut store);
    assert_eq!(store.band(AgentId(1)), Some(VirtualBand::Near));
    // The source leaves: within one near period the agent is far.
    run(120, 200, at(-10_000.0, 0.0), &mut store);
    assert_eq!(store.band(AgentId(1)), Some(VirtualBand::Far));
    // It comes back: within one far period the agent is near again.
    run(200, 900, at(900.0, 0.0), &mut store);
    assert_eq!(store.band(AgentId(1)), Some(VirtualBand::Near));
    // No sources at all: far.
    run(900, 1600, at(-10_000.0, 0.0), &mut store);
    assert_eq!(store.band(AgentId(1)), Some(VirtualBand::Far));
}

#[test]
fn far_agents_jump_to_their_destination_when_the_eta_passes() {
    let mut store = VirtualAgentStore::new(GridDesc::default());
    store
        .insert(agent(1, AgentKind::Vehicle, at(0.0, 0.0), 0))
        .unwrap();
    let mut sim = sim(VirtualSimConfig::default());
    let planner = FixedPlanner {
        to: at(1000.0, 0.0),
        dwell_s: 100.0,
    };
    let mut total = VirtualStats::default();
    let mut mid = None;
    for tick in 0..=9000 {
        sim.step(tick, &[], &mut store, &planner, &mut NoRouter, None);
        add(&mut total, sim.stats());
        if tick == 3900 {
            mid = store.position_at(AgentId(1), 3900);
        }
    }
    // 1,000 m × 1.3 at 10 m/s: 130 s, 7,800 ticks from the dwell's end at tick 0. The far step
    // after that puts it there, dwelling 100 s from the arrival, not from the step.
    let a = store.get(AgentId(1)).unwrap();
    assert_eq!(a.pos, at(1000.0, 0.0));
    assert_eq!(a.activity, ActivityRef(7));
    assert_eq!(a.cursor, 1);
    assert_eq!(
        a.motion,
        VirtualMotion::Dwell {
            until_tick: 7800 + 6000
        }
    );
    assert_eq!(mid, Some(at(500.0, 0.0)));
    assert_eq!(total.errands, 1);
    assert_eq!(total.arrivals, 1);
    assert_eq!(total.direct, 1);
    assert_eq!(total.routed, 0);
    assert_eq!(total.stepped_near, 0);
}

#[test]
fn near_agents_move_along_their_routes() {
    let mut store = VirtualAgentStore::new(GridDesc::default());
    store
        .insert(agent(1, AgentKind::Vehicle, at(0.0, 0.0), 0))
        .unwrap();
    let mut sim = sim(VirtualSimConfig::default());
    let planner = FixedPlanner {
        to: at(600.0, 360.0),
        dwell_s: 1000.0,
    };
    let mut router = GridRouter::default();
    let mut total = VirtualStats::default();
    let mut seen = Vec::new();
    for tick in 0..=6000 {
        sim.step(
            tick,
            &[at(0.0, 0.0)],
            &mut store,
            &planner,
            &mut router,
            None,
        );
        let s = sim.stats();
        add(&mut total, s);
        if s.stepped_near > 0 {
            seen.push(store.get(AgentId(1)).unwrap());
        }
    }
    assert_eq!(router.calls, 1);
    assert_eq!(total.routes_built, 1);
    assert_eq!(total.routed, 1);
    assert_eq!(total.direct, 0);
    // Under way it is on the L: along x at z = 0, then along z at x = 600; 80 s in all.
    let mut on_the_way = 0;
    for a in &seen {
        if let VirtualMotion::Travel {
            depart_tick,
            arrive_tick,
            route,
            ..
        } = a.motion
        {
            assert!(route.is_some());
            assert_eq!(arrive_tick - depart_tick, 80 * 60);
            let p = a.pos.0;
            assert!(p.z.abs() < 1e-9 || (p.x - 600.0).abs() < 1e-9, "{p:?}");
            on_the_way += 1;
        }
    }
    assert!(on_the_way >= 79, "{on_the_way} steps under way");
    let a = store.get(AgentId(1)).unwrap();
    assert_eq!(a.pos, at(600.0, 360.0));
    assert!(matches!(a.motion, VirtualMotion::Dwell { .. }));
    // Arrived: nobody uses the route, so it is gone.
    assert!(store.routes().is_empty());
}

#[test]
fn route_budget_sends_the_rest_direct() {
    let mut store = VirtualAgentStore::new(GridDesc::default());
    // Ten agents in one tile whose dwells end together; every tick steps everyone.
    for id in 0..10 {
        store
            .insert(agent(
                id,
                AgentKind::Vehicle,
                at(f64::from(id as u8), 0.0),
                5,
            ))
            .unwrap();
    }
    let mut sim = sim(VirtualSimConfig {
        near_hz: 60.0,
        routes_per_tick: 3,
        ..VirtualSimConfig::default()
    });
    // Destinations by id: three tiles, so ids 0, 3, 6, 9 share one route.
    struct ByThree;
    impl VirtualPlanner for ByThree {
        fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
            Errand {
                activity: ActivityRef(1),
                destination: at(500.0 + 100.0 * (agent.id.0 % 3) as f64, 0.0),
                dwell_s: 1000.0,
            }
        }
    }
    let mut router = GridRouter::default();
    let sources = [at(0.0, 0.0)];
    for tick in 0..5 {
        sim.step(tick, &sources, &mut store, &ByThree, &mut router, None);
    }
    assert_eq!(sim.stats().errands, 0);
    sim.step(5, &sources, &mut store, &ByThree, &mut router, None);
    let s = sim.stats();
    assert_eq!(s.errands, 10);
    // Three routes built (ids 0, 1, 2 in id order), the rest of their keys share them.
    assert_eq!(s.routes_built, 3);
    assert_eq!(s.routed, 10);
    assert_eq!(s.direct, 0);
    assert_eq!(store.routes().len(), 3);

    // A fourth destination tile past the budget goes direct.
    let mut store = VirtualAgentStore::new(GridDesc::default());
    for id in 0..5 {
        store
            .insert(agent(id, AgentKind::Vehicle, at(0.0, 0.0), 2))
            .unwrap();
    }
    struct Apart;
    impl VirtualPlanner for Apart {
        fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
            Errand {
                activity: ActivityRef(1),
                destination: at(200.0 * agent.id.0 as f64 + 100.0, 0.0),
                dwell_s: 1000.0,
            }
        }
    }
    let mut sim = self::sim(VirtualSimConfig {
        near_hz: 60.0,
        routes_per_tick: 3,
        ..VirtualSimConfig::default()
    });
    for tick in 0..=2 {
        sim.step(tick, &sources, &mut store, &Apart, &mut router, None);
    }
    let s = sim.stats();
    assert_eq!((s.routes_built, s.routed, s.direct), (3, 3, 2));
    for id in [3, 4] {
        let a = store.get(AgentId(id)).unwrap();
        assert!(matches!(
            a.motion,
            VirtualMotion::Travel { route: None, .. }
        ));
    }
}

#[test]
fn live_tiers_are_left_alone() {
    let mut store = VirtualAgentStore::new(GridDesc::default());
    store
        .insert(agent(1, AgentKind::Pedestrian, at(0.0, 0.0), 0))
        .unwrap();
    store.set_tier(AgentId(1), PopTier::Active, 0);
    let mut sim = sim(VirtualSimConfig::default());
    let planner = BoxPlanner { half: 100.0 };
    let before = store.get(AgentId(1)).unwrap();
    let mut total = VirtualStats::default();
    for tick in 0..=1300 {
        sim.step(
            tick,
            &[at(0.0, 0.0)],
            &mut store,
            &planner,
            &mut NoRouter,
            None,
        );
        add(&mut total, sim.stats());
    }
    assert_eq!(store.get(AgentId(1)), Some(before));
    // First due within a second, then every far period: ticks d, d + 600, d + 1200.
    assert_eq!(total.live, 3);
    assert_eq!(total.errands, 0);
    // Back to virtual, it carries on from its record at its next check.
    store.set_tier(AgentId(1), PopTier::Virtual, 1300);
    for tick in 1301..=2000 {
        sim.step(
            tick,
            &[at(0.0, 0.0)],
            &mut store,
            &planner,
            &mut NoRouter,
            None,
        );
        add(&mut total, sim.stats());
    }
    assert!(total.errands >= 1);
}

#[test]
fn removed_and_reinserted_agents_are_stepped_once() {
    let mut store = VirtualAgentStore::new(GridDesc::default());
    store
        .insert(agent(1, AgentKind::Pedestrian, at(0.0, 0.0), u64::MAX))
        .unwrap();
    let mut sim = sim(VirtualSimConfig::default());
    let planner = BoxPlanner { half: 100.0 };
    let sources = [at(0.0, 0.0)];
    sim.step(0, &sources, &mut store, &planner, &mut NoRouter, None);
    let a = store.remove(AgentId(1)).unwrap();
    store.insert(a).unwrap();
    let mut total = VirtualStats::default();
    for tick in 1..=3600 {
        sim.step(tick, &sources, &mut store, &planner, &mut NoRouter, None);
        add(&mut total, sim.stats());
    }
    assert_eq!(total.stepped_near, 60);
    // A gap longer than the wheel: every agent is due once.
    sim.step(100_000, &sources, &mut store, &planner, &mut NoRouter, None);
    assert_eq!(sim.stats().stepped_near, 1);
    // A tick in the past steps nothing.
    sim.step(50, &sources, &mut store, &planner, &mut NoRouter, None);
    assert_eq!(sim.stats(), VirtualStats::default());
}

/// A city of `n` agents in a 4 km square, run for 10,000 ticks with a source driving across
/// it; the state hash every 1,000 ticks.
fn run_city(seed: u64, jobs: Option<&JobSystem>) -> Vec<u64> {
    let n = 2000u64;
    let mut store = VirtualAgentStore::new(GridDesc::default());
    let mut rng = Rng::stream(seed, euc_math::StreamId(1));
    for id in 0..n {
        let kind = if id % 3 == 0 {
            AgentKind::Vehicle
        } else {
            AgentKind::Pedestrian
        };
        let pos = at(
            (rng.f64() * 2.0 - 1.0) * 2000.0,
            (rng.f64() * 2.0 - 1.0) * 2000.0,
        );
        let mut a = VirtualAgent::new(
            AgentId(id * 7 + 3),
            kind,
            ArchetypeId(1),
            seed,
            pos,
            ActivityRef(0),
            u64::from(rng.range_u32(0..1200)),
        );
        if id % 97 == 0 {
            a.flags = a.flags.with(euc_population::VirtualFlags::NOTABLE);
        }
        store.insert(a).unwrap();
    }
    // Faster than the defaults, so 10,000 ticks see many errands and every tick enough agents
    // to split into jobs; the rates do not change what is tested.
    let mut sim = sim(VirtualSimConfig {
        near_hz: 6.0,
        far_hz: 0.6,
        routes_per_tick: 4,
        ..VirtualSimConfig::default()
    });
    let planner = BoxPlanner { half: 2000.0 };
    let mut router = GridRouter::default();
    let mut hashes = Vec::new();
    let mut total = VirtualStats::default();
    for tick in 0..10_000u64 {
        let source = at(-2500.0 + tick as f64 * 0.5, 300.0);
        sim.step(tick, &[source], &mut store, &planner, &mut router, jobs);
        add(&mut total, sim.stats());
        if tick % 1000 == 999 {
            hashes.push(store.state_hash());
        }
    }
    assert!(total.errands > 2000, "{total:?}");
    assert!(total.routed > 100 && total.direct > 100, "{total:?}");
    assert!(
        total.stepped_near > 10_000 && total.stepped_far > 10_000,
        "{total:?}"
    );
    hashes
}

#[test]
fn virtual_sim_is_deterministic_across_worker_counts() {
    let inline = run_city(SEED, None);
    for (name, jobs) in [
        ("two workers", JobSystem::new(2)),
        ("five workers", JobSystem::new(5)),
        (
            "shuffled",
            JobSystem::with_mode(0, JobMode::Shuffle { seed: 11 }),
        ),
    ] {
        assert_eq!(run_city(SEED, Some(&jobs)), inline, "{name}");
    }
    let other = run_city(SEED + 1, None);
    assert_ne!(other.last(), inline.last());
}
