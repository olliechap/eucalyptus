//! NARR-07, invariant 7: a tick on which the journal did not change allocates nothing, on the
//! server and on a client. The schedule itself allocates a fixed amount each run, so each count
//! is compared with the same number of runs of a world whose one system does nothing. Its own
//! test binary without libtest's harness, so nothing else
//! allocates on another thread while the counting allocator counts.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{SystemDesc, World, WorldDesc};
use euc_memory::CountingAllocator;
use euc_narrative::net::{
    add_journal_follow, add_journal_replication, register_replication, JournalFollow,
    JournalReplication, JournalSync, NetJournal, ReplicatedJournal, JOURNAL_CLASS,
    MAX_NET_OBJECTIVES,
};
use euc_narrative::quest::{MissionJournal, QuestEvent, QuestGraph, QuestKey, QuestSource};
use euc_replication::ReplicationRegistry;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const HEIST: &str = include_str!("data/heist.mquest");
const TICKS: u32 = 600;

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

fn cook(source: &str) -> Arc<QuestGraph> {
    Arc::new(
        QuestSource::from_ron(source)
            .unwrap()
            .cook(AssetId(0x51))
            .unwrap(),
    )
}

fn started(graph: &QuestGraph) -> MissionJournal {
    let mut journal = MissionJournal::new(graph, 1);
    journal
        .apply_event(graph, QuestEvent::Start, &mut Vec::new())
        .unwrap();
    journal
}

/// A mission with `n` one-shot objectives off the start node.
fn wide(n: usize) -> String {
    let objectives: String = (1..=n)
        .map(|i| format!("(id: {i}, text: {}),", 2000 + i))
        .collect();
    let nodes: String = (1..=n)
        .map(|i| {
            format!(
                "(id: {}, kind: Objective(objective: {i}, on: Event({i}))),",
                100 + i
            )
        })
        .collect();
    let edges: String = (1..=n).map(|i| format!("(10, {}),", 100 + i)).collect();
    format!(
        "(version: 1, title: 1, failure: Abandon, objectives: [{objectives}], \
         nodes: [(id: 10, kind: Start), {nodes}], edges: [{edges}])"
    )
}

fn server() -> World {
    let mut world = World::new(WorldDesc::default());
    let mut builder = ReplicationRegistry::builder();
    register_replication(&mut builder).unwrap();
    let registry = builder.finish(&mut world).unwrap();
    add_journal_replication(&mut world, registry.class(JOURNAL_CLASS).unwrap());
    world
}

/// The allocations of `TICKS` ticks of `world`'s schedule, after two to warm up.
fn ticks(world: &mut World) -> u64 {
    world.run_schedule();
    world.run_schedule();
    let before = allocations();
    for _ in 0..TICKS {
        world.run_schedule();
    }
    allocations() - before
}

/// What the schedule allocates by itself over `TICKS` ticks with one system that does nothing.
fn schedule_alone() -> u64 {
    let mut world = World::new(WorldDesc::default());
    world.add_system_with(
        SystemDesc {
            name: "test.nothing",
            reads: &[],
            writes: &[],
        },
        |_: &mut World| {},
    );
    ticks(&mut world)
}

/// What `world`'s one system allocated over `TICKS` idle ticks.
fn idle(world: &mut World) -> u64 {
    let base = schedule_alone();
    assert_eq!(base, schedule_alone(), "the schedule's own count is steady");
    ticks(world)
        .checked_sub(base)
        .expect("at least the schedule's own")
}

fn main() {
    an_idle_server_tick_allocates_nothing();
    println!("an_idle_server_tick_allocates_nothing ... ok");
    an_idle_client_tick_allocates_nothing();
    println!("an_idle_client_tick_allocates_nothing ... ok");
}

fn an_idle_server_tick_allocates_nothing() {
    // No mission.
    let mut world = server();
    assert_eq!(idle(&mut world), 0, "no mission");

    // A mission under way that does not change.
    let graph = cook(HEIST);
    world.insert_resource(started(&graph));
    assert_eq!(idle(&mut world), 0, "an unchanged mission");
    assert!(world
        .resource::<JournalReplication>()
        .unwrap()
        .entity
        .is_some());

    // A change is sent, and the ticks after it are idle again.
    world
        .resource_mut::<MissionJournal>()
        .unwrap()
        .apply_event(
            &graph,
            QuestEvent::Overlap(QuestKey::from_name("vault_door")),
            &mut Vec::new(),
        )
        .unwrap();
    assert_eq!(idle(&mut world), 0, "after a change");

    // A mission over the cap: refused once, then nothing each tick.
    let graph = cook(&wide(MAX_NET_OBJECTIVES + 1));
    world.insert_resource(started(&graph));
    assert_eq!(idle(&mut world), 0, "a refused mission");
    let rep = world.resource::<JournalReplication>().unwrap();
    assert_eq!((rep.entity, rep.refused), (None, 1));
    assert!(rep.error.is_some());
}

fn an_idle_client_tick_allocates_nothing() {
    let graph = cook(HEIST);
    let net = NetJournal::capture(&started(&graph)).unwrap();
    let client = |resolve: Option<Arc<QuestGraph>>| {
        let mut world = World::new(WorldDesc::default());
        let mut builder = ReplicationRegistry::builder();
        register_replication(&mut builder).unwrap();
        builder.finish(&mut world).unwrap();
        add_journal_follow(&mut world, move |_| resolve.clone());
        world
    };

    // No journal has arrived.
    let mut world = client(Some(graph.clone()));
    assert_eq!(idle(&mut world), 0, "no journal");
    assert_eq!(
        world.resource::<JournalFollow>().unwrap().sync,
        JournalSync::NoMission
    );

    // The journal is there and resolved.
    let proxy = world.spawn();
    world.insert(proxy, net.clone()).unwrap();
    assert_eq!(idle(&mut world), 0, "a resolved journal");
    assert_eq!(
        world.resource::<JournalFollow>().unwrap().sync,
        JournalSync::Synced
    );
    assert!(world.resource::<ReplicatedJournal>().is_some());

    // The journal is there and the client has no graph for it: tried again every tick.
    let mut world = client(None);
    let proxy = world.spawn();
    world.insert(proxy, net).unwrap();
    assert_eq!(idle(&mut world), 0, "an unresolved journal");
    assert_eq!(
        world.resource::<JournalFollow>().unwrap().sync,
        JournalSync::UnknownMission(AssetId(0x51))
    );
}
