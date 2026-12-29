//! A warm virtual step allocates nothing (module spec, Performance budgets: allocations on
//! per-tick paths). Once the wheel's buckets, the scratch vectors and the cell lists have grown,
//! stepping agents through dwells and direct trips allocates nothing.
//! A tick in which a route is searched for in parts and not found yet allocates nothing either
//! (POP-30). Its own test binary
//! without libtest's harness, so nothing else allocates while the counting allocator counts.

use euc_math::{DVec3, Rng, WorldPos};
use euc_memory::CountingAllocator;
use euc_population::{
    ActivityRef, AgentId, AgentKind, ArchetypeId, Errand, LaneRouter, LaneRoutes, NoRouter,
    VirtualAgent, VirtualAgentStore, VirtualPlanner, VirtualSim, VirtualSimConfig,
};
use euc_world::GridDesc;

#[path = "support/roads.rs"]
mod roads;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// Errands among a few cells around the origin, a few seconds each.
struct Hop;

impl VirtualPlanner for Hop {
    fn next_errand(&self, _: &VirtualAgent, rng: &mut Rng) -> Errand {
        Errand {
            activity: ActivityRef(rng.range_u32(0..4)),
            destination: at(rng.f64() * 600.0 - 300.0, rng.f64() * 600.0 - 300.0),
            dwell_s: 2.0 + rng.f32() * 5.0,
        }
    }
}

fn main() {
    let mut store = VirtualAgentStore::new(GridDesc::default());
    for id in 0..500u64 {
        let kind = if id % 2 == 0 {
            AgentKind::Vehicle
        } else {
            AgentKind::Pedestrian
        };
        store
            .insert(VirtualAgent::new(
                AgentId(id),
                kind,
                ArchetypeId(1),
                3,
                at(id as f64 - 250.0, 0.0),
                ActivityRef(0),
                id,
            ))
            .unwrap();
    }
    let mut sim = VirtualSim::new(VirtualSimConfig {
        near_hz: 6.0,
        ..VirtualSimConfig::default()
    })
    .unwrap();
    // Two sources, one near the agents and one far, so both bands are stepped.
    let sources = [at(0.0, 0.0), at(50_000.0, 0.0)];
    let mut run = |from: u64, to: u64| {
        let mut errands = 0;
        for tick in from..to {
            sim.step(tick, &sources, &mut store, &Hop, &mut NoRouter, None);
            errands += sim.stats().errands;
        }
        errands
    };
    run(0, 30_000);
    let before = GLOBAL.report();
    let errands = run(30_000, 33_000);
    let after = GLOBAL.report();
    let allocations = after.allocations - before.allocations;
    assert!(errands > 200, "only {errands} errands");
    assert_eq!(
        allocations, 0,
        "3,000 warm virtual steps allocated {allocations} times"
    );
    println!("virtual_alloc: ok, 3,000 steps, {errands} errands, 0 allocations");
    searching();
}

/// Right across a town and back, all the time.
struct Shuttle;

impl VirtualPlanner for Shuttle {
    fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
        let other = |m: f64| if m < 550.0 { 1_080.0 } else { 20.0 };
        Errand {
            activity: ActivityRef(1),
            destination: at(other(agent.pos.0.x), other(agent.pos.0.z)),
            dwell_s: 2.0,
        }
    }
}

fn searching() {
    let g = roads::grid(12, 100.0).graph();
    let mut store = VirtualAgentStore::new(GridDesc::default());
    for (id, from) in [at(20.0, 20.0), at(1_080.0, 20.0)].into_iter().enumerate() {
        store
            .insert(VirtualAgent::new(
                AgentId(id as u64),
                AgentKind::Vehicle,
                ArchetypeId(1),
                3,
                from,
                ActivityRef(0),
                0,
            ))
            .unwrap();
    }
    let mut sim = VirtualSim::new(VirtualSimConfig {
        near_hz: 6.0,
        route_nodes_per_tick: 40,
        ..VirtualSimConfig::default()
    })
    .unwrap();
    let mut routes = LaneRoutes::default();
    let (mut waited, mut routed) = (0, 0);
    for tick in 0..150_000 {
        let before = GLOBAL.report().allocations;
        let mut router = LaneRouter::kept(&g, &mut routes);
        sim.step(
            tick,
            &[at(550.0, 550.0)],
            &mut store,
            &Shuttle,
            &mut router,
            None,
        );
        let spent = GLOBAL.report().allocations - before;
        let stats = sim.stats();
        if tick >= 100_000 {
            routed += stats.routed;
            if stats.waiting > 0 && stats.routed == 0 {
                waited += 1;
                assert_eq!(spent, 0, "a tick that searches on allocated");
            }
        }
    }
    assert!(waited > 50 && routed > 5, "{waited} {routed}");
    println!("virtual_alloc: ok, {waited} ticks of searches for {routed} routes, 0 allocations");
}
