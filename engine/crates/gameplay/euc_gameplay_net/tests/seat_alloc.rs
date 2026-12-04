//! ANIM-26's seat systems allocate nothing in steady state (the #926 review, C1).
//!
//! A server bot rides a bot mount, replicated to one client. Two probe systems bracket
//! `gameplay_net.publish_seats` on the server and `gameplay_net.follow_seats` on the client, so
//! only those systems' own allocations are counted. After a warm-up with the rider seated on
//! both sides, every tick of both systems allocates nothing.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

mod common;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use euc_animation::{AnimGraphInstance, RiderSeat, ANIM_ACCESS};
use euc_ecs::{Entity, Resource, SystemDesc, World};
use euc_gameplay::{
    spawn_player, start_mount, ControllerKind, MountSeat, Mountable, MovementParams, PlayerId,
    RidePhase,
};
use euc_gameplay_net::{make_networked, NetAnimLibrary, NetRiderSeat, FOLLOW_SEATS, PUBLISH_SEATS};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_replication::ReplicationRegistry;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// The count when the probe before a seat system ran.
static BEFORE: AtomicU64 = AtomicU64::new(0);
/// Whether the warm-up is over and the probes record.
static ARMED: AtomicBool = AtomicBool::new(false);
/// Each armed run of a seat system: (side is the server, allocations).
static ROWS: Mutex<Vec<(bool, u64)>> = Mutex::new(Vec::new());

const WARM_UP: u64 = 90;
const TICKS: u64 = 240;

#[derive(Clone, Copy)]
struct Cast {
    rider: Entity,
    mount: Entity,
}

impl Resource for Cast {}

fn probe(name: &'static str) -> SystemDesc {
    SystemDesc {
        name,
        reads: &[],
        writes: &[ANIM_ACCESS],
    }
}

/// Probes just before `system` and just after it: between `prev` and it, and between it and
/// `next` (or after it), its neighbours in the schedule.
fn bracket(
    world: &mut World,
    prev: &'static str,
    system: &'static str,
    next: Option<&'static str>,
    server: bool,
) {
    world.add_system_between(
        prev,
        system,
        probe("test.seat_alloc_before"),
        |_: &mut World| {
            // The last thing it does, so nothing of its own is counted.
            BEFORE.store(allocations(), Ordering::Relaxed);
        },
    );
    let after = move |_: &mut World| {
        let used = allocations() - BEFORE.load(Ordering::Relaxed);
        if ARMED.load(Ordering::Relaxed) {
            // Capacity reserved before arming, so the push allocates nothing.
            ROWS.lock().unwrap().push((server, used));
        }
    };
    let desc = probe("test.seat_alloc_after");
    match next {
        Some(next) => world.add_system_between(system, next, desc, after),
        None => world.add_system_after(system, desc, after),
    }
}

fn server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    let graph = net_pawn_graph();
    for p in pawns {
        world
            .insert(*p, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
    }
    let class = reg.class("pawn").unwrap();
    let mut bot = |id: u64, x: f64| {
        let (_, pawn) = spawn_player(
            world,
            PlayerId(id),
            ControllerKind::Bot,
            MovementParams::default(),
            WorldPos(DVec3::new(x, 0.0, 3.0)),
            0.0,
        )
        .unwrap();
        make_networked(world, pawn, class).unwrap();
        world
            .insert(pawn, AnimGraphInstance::new(Arc::clone(&graph)))
            .unwrap();
        pawn
    };
    let rider = bot(20, -4.0);
    let mount = bot(21, -2.0);
    let mut seat = MountSeat::new("spine");
    seat.offset.translation = Vec3::new(0.0, 0.1, 0.0);
    let mut mountable = Mountable::new(
        vec![seat],
        vec![Vec3::new(1.5, 0.0, 0.0), Vec3::new(-1.5, 0.0, 0.0)],
    );
    mountable.seat_blend_s = 0.1;
    world.insert(mount, mountable).unwrap();
    world.insert_resource(Cast { rider, mount });
    bracket(
        world,
        "gameplay_net.publish_anim",
        PUBLISH_SEATS,
        None,
        true,
    );
}

fn client(world: &mut World) {
    world.insert_resource(NetAnimLibrary(vec![net_pawn_graph()]));
    bracket(
        world,
        "gameplay_net.follow_anim",
        FOLLOW_SEATS,
        Some(euc_animation::EVALUATE),
        false,
    );
}

fn main() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            anim: true,
            server,
            client,
            script: |_| &[],
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(30);
    {
        let mut s = scene.server_world.lock().unwrap();
        let cast = *s.resource::<Cast>().unwrap();
        assert_eq!(
            start_mount(&mut s, cast.rider, cast.mount),
            Ok(RidePhase::Seated)
        );
    }
    scene.frames(WARM_UP);
    {
        let c = scene.clients[0].world.lock().unwrap();
        let plan: Vec<_> = c.last_plan().iter().flatten().copied().collect();
        let i = plan.iter().position(|n| *n == FOLLOW_SEATS).unwrap();
        eprintln!(
            "DEBUG client {:?}",
            &plan[i.saturating_sub(3)..(i + 4).min(plan.len())]
        );
    }
    {
        let mut c = scene.clients[0].world.lock().unwrap();
        let seated = c.query::<(&NetRiderSeat, &RiderSeat)>().iter(&c).count();
        assert_eq!(seated, 1, "the client seated the rider in the warm-up");
    }
    ROWS.lock().unwrap().reserve(4 * TICKS as usize);
    ARMED.store(true, Ordering::Relaxed);
    scene.frames(TICKS);
    ARMED.store(false, Ordering::Relaxed);
    let rows = std::mem::take(&mut *ROWS.lock().unwrap());
    for side in [true, false] {
        let name = if side {
            "publish_seats"
        } else {
            "follow_seats"
        };
        let mine: Vec<u64> = rows.iter().filter(|r| r.0 == side).map(|r| r.1).collect();
        assert!(
            mine.len() as u64 >= TICKS - 2,
            "{name}: {} runs",
            mine.len()
        );
        let used: u64 = mine.iter().sum();
        println!("{name}: {} runs, {used} allocations", mine.len());
        assert_eq!(used, 0, "{name} allocated in steady state");
    }
    println!("seat_alloc: ok");
}
