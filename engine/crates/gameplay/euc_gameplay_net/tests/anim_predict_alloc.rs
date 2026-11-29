//! ANIM-23: `gameplay_net.anim_predict` allocates nothing of its own in steady state
//! (`reviews/p4m-b15-plan-ruling.md` A4).
//!
//! An owned pawn plays `net_pawn_root_graph` over a clean link, on both sides: it walks (its
//! footsteps are notifies), then stands (no notifies). Two probe systems bracket
//! `gameplay_net.anim_predict` in the prediction list after the physics step, one just before it
//! and one just after, so only its own allocations are counted, not netcode's or the rest of
//! the session's. After a warm-up, every tick allocates exactly once for each `AnimNotifyEvent`
//! it sends (each is one box in the ECS's event queue, which `late_alloc.rs` allows for too),
//! and a stretch of ticks with no notify allocates nothing at all.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

mod common;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use euc_animation::{AnimGraphInstance, AnimNotifies};
use euc_ecs::{Entity, With, World};
use euc_gameplay_net::{NetAnimLibrary, NetAnimStats, NetSide};
use euc_memory::CountingAllocator;
use euc_netcode::{Predicted, Prediction, PredictionContext};
use euc_replication::ReplicationRegistry;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// The count when the probe before `anim_predict` ran.
static BEFORE: AtomicU64 = AtomicU64::new(0);
/// Whether the warm-up is over and the probes record.
static ARMED: AtomicBool = AtomicBool::new(false);

/// Each first-time tick `anim_predict` ran on while armed, on either side: (side is the server,
/// allocations, notify events sent). A re-simulated tick is counted apart.
static ROWS: Mutex<Vec<(bool, u64, u64)>> = Mutex::new(Vec::new());
static RESIMULATED: AtomicU64 = AtomicU64::new(0);
/// Notifies seen during the warm-up, by side (client, server).
static WARM: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

fn before(p: &mut Prediction, _side: NetSide) {
    p.add_after_physics(
        "test.alloc_before",
        |_: &mut World, _: &PredictionContext<'_>| {
            // The last thing it does, so nothing of its own is counted.
            BEFORE.store(allocations(), Ordering::Relaxed);
        },
    );
}

fn after(p: &mut Prediction, side: NetSide) {
    let server = side == NetSide::Server;
    // The probe's own scratch, sized before the counted ticks.
    let mut found: Vec<Entity> = Vec::with_capacity(16);
    p.add_after_physics(
        "test.alloc_after",
        move |world: &mut World, cx: &PredictionContext<'_>| {
            // The first thing it does.
            let used = allocations() - BEFORE.load(Ordering::Relaxed);
            let armed = ARMED.load(Ordering::Relaxed);
            if !cx.first_time_predicted {
                if armed {
                    RESIMULATED.fetch_add(1, Ordering::Relaxed);
                }
                return;
            }
            // `anim_predict` sends one event for each notify it writes on a first-time tick.
            found.clear();
            found.extend(
                world
                    .query_filtered::<Entity, (With<Predicted>, With<AnimGraphInstance>)>()
                    .iter(world),
            );
            let sent = found
                .iter()
                .map(|e| {
                    world
                        .get::<AnimNotifies>(*e)
                        .map_or(0, |n| n.0.len() as u64)
                })
                .sum();
            if armed {
                ROWS.lock().unwrap().push((server, used, sent));
            } else if sent > 0 {
                // The first notify grows the list and the event queue once: warm-up.
                WARM[usize::from(server)].fetch_add(1, Ordering::Relaxed);
            }
        },
    );
}

fn server(world: &mut World, _reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = euc_gameplay_net::harness::net_pawn_root_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
}

fn client(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![
        euc_gameplay_net::harness::net_pawn_root_graph(),
    ]));
}

/// Start and stop walking (each start gives a footstep) for 420 script ticks, then stand
/// (no notify).
fn script(t: u64) -> &'static [&'static str] {
    match t {
        0..420 if t % 24 < 10 => &["move_forward"],
        _ => &[],
    }
}

const WARM_UP: u64 = 60;
const TICKS: u64 = 600;
/// The shortest run of notify-free ticks the standing stretch must give, per side.
const QUIET: usize = 150;

fn main() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            anim: true,
            server,
            client,
            script,
            before_anim_predict: Some(before),
            anim_predict: Some(after),
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    // At least the warm-up, and until each side has sent a notify.
    scene.frames(WARM_UP);
    let mut extra = 0;
    while WARM.iter().any(|w| w.load(Ordering::Relaxed) == 0) {
        scene.frame();
        extra += 1;
        assert!(extra < 600, "no notify in the warm-up");
    }
    let corrections = scene.clients[0]
        .world
        .lock()
        .unwrap()
        .resource::<NetAnimStats>()
        .map_or(0, |s| s.corrections);
    ROWS.lock().unwrap().reserve(4 * TICKS as usize);
    ARMED.store(true, Ordering::Relaxed);
    scene.frames(TICKS);
    ARMED.store(false, Ordering::Relaxed);
    let rows = std::mem::take(&mut *ROWS.lock().unwrap());
    let stats = scene.clients[0]
        .world
        .lock()
        .unwrap()
        .resource::<NetAnimStats>()
        .copied()
        .unwrap();
    assert_eq!(
        RESIMULATED.load(Ordering::Relaxed),
        0,
        "a clean link re-simulated after the warm-up"
    );
    assert_eq!(stats.corrections, corrections, "{stats:?}");
    for side in [true, false] {
        let name = if side { "server" } else { "client" };
        let mine: Vec<(u64, u64)> = rows
            .iter()
            .filter(|r| r.0 == side)
            .map(|r| (r.1, r.2))
            .collect();
        assert!(
            mine.len() as u64 >= TICKS - 2,
            "{name}: {} ticks counted",
            mine.len()
        );
        let used: u64 = mine.iter().map(|r| r.0).sum();
        let sent: u64 = mine.iter().map(|r| r.1).sum();
        for (i, (u, s)) in mine.iter().enumerate() {
            assert_eq!(
                u, s,
                "{name}, counted tick {i}: {u} allocations for {s} notify events"
            );
        }
        assert!(sent >= 4, "{name}: only {sent} notifies while walking");
        // The longest run of ticks with no notify, each of which allocated nothing.
        let (mut run, mut longest) = (0, 0);
        for (u, s) in &mine {
            if *s == 0 {
                assert_eq!(*u, 0);
                run += 1;
                longest = longest.max(run);
            } else {
                run = 0;
            }
        }
        assert!(
            longest >= QUIET,
            "{name}: the longest notify-free stretch is {longest} ticks"
        );
        println!(
            "anim_predict_alloc {name}: {} predicted ticks after a {}-tick warm-up, \
             {sent} notify events, {used} allocations (one event box each); \
             {longest} notify-free ticks in a row allocated nothing",
            mine.len(),
            WARM_UP + extra
        );
    }
}
