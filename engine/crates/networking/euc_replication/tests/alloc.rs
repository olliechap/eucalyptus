//! A steady send allocates nothing (REPL-04), and neither does a steady client receive, world
//! and event queues included (REPL-23). The RPC decoders take 20,000 seeded random messages
//! each without a panic or an allocation over 64 KB (REPL-05). A spatial send with moving views
//! allocates nothing either (REPL-06). Its own test binary without libtest's harness, so nothing
//! else allocates on another thread while the counting allocator counts.

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use common::*;
use euc_ecs::{Entity, World, WorldDesc};
use euc_kernel::{JobSystem, Reservation};
use euc_memory::CountingAllocator;
use euc_replication::{
    ComponentNetId, RegisteredComponent, ReplicationSink, SinkRemoval, SinkValue,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// `Session::step`, counting the allocations of the server's `send` alone, and of the clients'
/// `receive`s.
fn step_counting(s: &mut Session) -> (u64, u64) {
    s.now = s.now.add_micros(TICK_US);
    s.tick += 1;
    let now = s.now;
    for c in &mut s.clients {
        c.endpoint.flush(now).unwrap();
    }
    let srv = &mut s.server;
    srv.endpoint.poll(now, &mut srv.events).unwrap();
    srv.core
        .receive(&mut srv.world, &mut srv.endpoint, &srv.events, s.tick)
        .unwrap();
    let before = allocations();
    s.last_send = srv
        .core
        .send(&mut srv.world, &mut srv.endpoint, s.tick)
        .unwrap();
    let used = allocations() - before;
    srv.endpoint.flush(now).unwrap();
    let mut client = 0;
    for c in &mut s.clients {
        c.endpoint.poll(now, &mut c.events).unwrap();
        let before = allocations();
        c.last = c.core.receive(&mut c.world, &mut c.endpoint, &c.events);
        client += allocations() - before;
    }
    (used, client)
}

fn main() {
    steady_send_allocates_nothing();
    println!("steady_send_allocates_nothing ... ok");
    a_steady_send_with_snapshot_digests_allocates_nothing();
    println!("a_steady_send_with_snapshot_digests_allocates_nothing ... ok");
    a_steady_client_receive_allocates_nothing();
    println!("a_steady_client_receive_allocates_nothing ... ok");
    a_routed_component_allocates_no_more();
    println!("a_routed_component_allocates_no_more ... ok");
    rpc_decoders_take_random_messages();
    println!("rpc_decoders_take_random_messages ... ok");
    a_spatial_send_with_moving_views_allocates_nothing();
    println!("a_spatial_send_with_moving_views_allocates_nothing ... ok");
    a_saturated_budgeted_send_with_moving_views_allocates_nothing();
    println!("a_saturated_budgeted_send_with_moving_views_allocates_nothing ... ok");
    a_saturated_send_over_a_job_pool_allocates_nothing();
    println!("a_saturated_send_over_a_job_pool_allocates_nothing ... ok");
    damaged_replay_files_allocate_no_more_than_a_block_and_a_message();
    println!("damaged_replay_files_allocate_no_more_than_a_block_and_a_message ... ok");
    damaged_batches_allocate_within_the_row();
    println!("damaged_batches_allocate_within_the_row ... ok");
}

/// A `SpawnBatch` of `nets`, each entry a `Label` (REPL-10's wire layout).
fn batch(count: u16, nets: &[u32], label: u64) -> Vec<u8> {
    message(|w| {
        w.write_bits(9, 8).unwrap();
        w.write_bits(5, 64).unwrap();
        w.write_bits(0, 32).unwrap();
        w.write_bits(0, 32).unwrap();
        w.write_bits(u64::from(count), 16).unwrap();
        for &n in nets {
            // net, class, no template, not owned, one component: `Label`'s id and value.
            let mut body = vec![0u8; 64];
            let mut b = euc_transport::BitWriter::new(&mut body);
            b.write_bits(
                u64::from(euc_replication::NetEntity::new(n, 0).unwrap().to_bits()),
                32,
            )
            .unwrap();
            b.write_bits(0, 16).unwrap();
            b.write_bool(false).unwrap();
            b.write_bool(false).unwrap();
            b.write_varuint(1).unwrap();
            b.write_varuint(label >> 32).unwrap();
            b.write_bits(label & 0xffff_ffff, 32).unwrap();
            let bits = b.bits_written();
            w.write_varuint(bits).unwrap();
            let mut r = euc_transport::BitReader::new(&body);
            let mut left = bits;
            while left > 0 {
                let n = left.min(32);
                w.write_bits(r.read_bits(n as u32).unwrap(), n as u32)
                    .unwrap();
                left -= n;
            }
        }
    })
}

/// REPL-10's fuzz row: damaged and random `SpawnBatch`es into a fresh client never panic and
/// never allocate more than 64 KB at once; nothing is sized from `count` or `remaining`.
fn damaged_batches_allocate_within_the_row() {
    use euc_replication::fuzz;
    let (mut world, registry) = world_with(&builder());
    let channels = euc_replication::ReplicationChannels::from_layout(&layout()).unwrap();
    let label = u64::from(registry.net_id::<Label>().unwrap().index()) << 32 | 7;
    let nets: Vec<u32> = (1..=40).collect();
    let good = batch(40, &nets, label);
    assert_eq!(
        fuzz::client_batch(&registry, channels, &mut world, &good).unwrap(),
        40
    );
    let mut check = |input: &[u8], what: &str| {
        GLOBAL.reset_largest();
        let ok = fuzz::client_batch(&registry, channels, &mut world, input).is_ok();
        let largest = GLOBAL.largest_allocation();
        assert!(largest <= MAX_ALLOCATION, "{what}: {largest} bytes");
        world.run_schedule();
        ok
    };
    let (mut played, mut refused) = (0u32, 0u32);
    let mut input = good.clone();
    for at in 0..good.len() {
        for mask in [0x01u8, 0x10, 0x80, 0xff] {
            input.copy_from_slice(&good);
            input[at] ^= mask;
            if check(&input, "a changed byte") {
                played += 1;
            } else {
                refused += 1;
            }
        }
    }
    assert!(played > 0 && refused > 0, "{played} {refused}");
    // A count of 65,535 over a few bytes, and random tails after a good head.
    assert!(!check(&batch(u16::MAX, &nets[..2], label), "a large count"));
    let mut rng = Rng(0x0a);
    for i in 0..5_000 {
        let mut m = good[..19].to_vec();
        let n = rng.below(400) as usize;
        m.extend((0..n).map(|_| rng.next_u64() as u8));
        check(&m, &format!("random tail {i}"));
    }
}

/// A sink for a recording.
#[derive(Clone, Default)]
struct ReplayFile(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for ReplayFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// REPL-09 (C8), the spec's fuzz row for the replay decoders: every single-byte change to a
/// small replay file, and 20,000 seeded inputs of random bytes after a good header, are read
/// without a panic and without one allocation over a block (64 KB) and 64 KB more. A block's
/// stated size is checked against the cap and against its frame before its output is
/// allocated, so a file cannot make the reader allocate what it does not hold.
fn damaged_replay_files_allocate_no_more_than_a_block_and_a_message() {
    use euc_replication::{fuzz, ReplayDesc, WhenBehind, MAX_BLOCK_BYTES};
    let builder = common::rpcs::rpc_builder();
    let bytes = {
        let mut s = Session::with_builder(0, |_| None, &builder);
        let file = ReplayFile::default();
        let mut d = ReplayDesc::new(3);
        d.chunk_ticks = Some(10);
        d.when_behind = WhenBehind::Wait;
        s.server
            .core
            .start_replay(d, Box::new(file.clone()))
            .unwrap();
        let entities: Vec<_> = (0..6)
            .map(|k| {
                let e = s.spawn();
                s.server.world.insert(e, Label(k)).unwrap();
                e
            })
            .collect();
        for t in 0..30 {
            for (k, e) in entities.iter().enumerate() {
                let p = Position {
                    x: t as f32,
                    y: k as f32,
                };
                s.server.world.insert(*e, p).unwrap();
            }
            s.step();
        }
        s.server.core.finish_replay().unwrap().unwrap();
        // The guard is dropped before the block's value is used.
        let guard = file.0.lock().unwrap();
        guard.clone()
    };
    let (mut world, registry) = world_with(&builder);
    let channels = euc_replication::ReplicationChannels::from_layout(&layout()).unwrap();
    let limit = (MAX_BLOCK_BYTES as u64) + MAX_ALLOCATION;
    assert_eq!(
        fuzz::replay_file(&registry, channels, &mut world, &bytes).unwrap(),
        30
    );
    let mut input = bytes.clone();
    let (mut played, mut refused) = (0u32, 0u32);
    let check = |input: &[u8], what: &str, world: &mut World| {
        GLOBAL.reset_largest();
        let ok = fuzz::replay_file(&registry, channels, world, input).is_ok();
        let largest = GLOBAL.largest_allocation();
        assert!(largest <= limit, "{what}: {largest} bytes");
        // The spawn and despawn events the proxies left: a frame's schedule clears them.
        world.run_schedule();
        ok
    };
    for at in 0..bytes.len() {
        for mask in [0x01u8, 0x10, 0x80, 0xff] {
            input.copy_from_slice(&bytes);
            input[at] ^= mask;
            if check(&input, "a changed byte", &mut world) {
                played += 1;
            } else {
                refused += 1;
            }
        }
    }
    assert!(played > 0 && refused > 0, "{played} {refused}");
    // Random bytes after a good header: sometimes a chunk header, sometimes a block header
    // that states a size, so the block checks run.
    let header = 73 + bytes[72] as usize;
    let mut rng = Rng(0x09);
    let mut input = Vec::with_capacity(4096);
    for _ in 0..20_000 {
        input.clear();
        input.extend_from_slice(&bytes[..header]);
        if rng.chance(70) {
            input.extend_from_slice(b"MRCK");
            input.extend_from_slice(&1u64.to_le_bytes());
            input.extend_from_slice(&(1 + rng.below(3) as u32).to_le_bytes());
            input.extend_from_slice(&(rng.below(400) as u32).to_le_bytes());
            if rng.chance(50) {
                // A block that states up to 4 GB.
                let stated = [16, 65_536, 65_537, 1 << 24, u32::MAX][rng.below(5) as usize];
                input.extend_from_slice(&stated.to_le_bytes());
                input.extend_from_slice(&(rng.below(300) as u32).to_le_bytes());
                if rng.chance(50) {
                    input.extend_from_slice(&0xFD2F_B528u32.to_le_bytes());
                }
            }
        }
        for _ in 0..rng.below(400) {
            input.push(rng.next_u64() as u8);
        }
        check(&input, "random bytes", &mut world);
    }
}

/// REPL-07 review, R6: the same with state changing and a byte budget that holds most of it
/// back, so selection, the backlog and the budget run every send.
fn a_saturated_budgeted_send_with_moving_views_allocates_nothing() {
    spatial_sends(true, None);
}

/// REPL-06: the relevancy pass allocates nothing once warm. Views and entities move every tick,
/// which runs the grid, the candidate checks, the grace list and a policy; membership churn
/// (spawns and despawns, which encode messages) is counted and reported, not gated.
fn a_spatial_send_with_moving_views_allocates_nothing() {
    spatial_sends(false, None);
}

/// REPL-12: nor do a pass and a send split over a job pool: 16 clients in two bands.
fn a_saturated_send_over_a_job_pool_allocates_nothing() {
    let jobs = JobSystem::new(1);
    jobs.reserve(Reservation {
        queue_depth: 64,
        scope_states: 4,
    });
    spatial_sends(true, Some(Arc::new(jobs)));
}

fn spatial_sends(saturate: bool, jobs: Option<Arc<JobSystem>>) {
    use euc_math::{DVec3, Vec3, WorldPos};
    use euc_replication::{
        ClientView, NetOrigin, RelevancyCandidate, RelevancyMode, RelevancyPolicy,
        RelevancyVerdicts, ViewPoint,
    };

    struct KeepAll;
    impl RelevancyPolicy for KeepAll {
        type ClientState = ();

        fn name(&self) -> &'static str {
            "keep_all"
        }
        fn filter(
            &self,
            _: &ClientView<'_>,
            _: &World,
            _: &mut [RelevancyCandidate],
            _: &mut RelevancyVerdicts,
            _: &mut (),
        ) {
        }
    }

    let clients = if jobs.is_some() { 16 } else { 4 };
    let mut s = Session::new(clients);
    s.server.core.set_relevancy_mode(RelevancyMode::Spatial);
    if jobs.is_none() {
        // A policy keeps the pass on one thread.
        s.server.core.add_policy(KeepAll);
    }
    s.server.core.set_jobs(jobs);
    if saturate {
        s.server.core.set_budget_kbps(8, 16);
    }
    s.connect_all();
    let conns: Vec<_> = (0..clients).map(|i| s.server_conn(i).unwrap()).collect();
    // 200 pawns (150 m) on a 1 km line, in four clusters the views stay inside.
    let entities: Vec<_> = (0..200)
        .map(|k| {
            let e = s.spawn();
            let x = f64::from(k % 4) * 250.0 + f64::from(k / 4);
            s.server
                .world
                .insert(e, NetOrigin(WorldPos(DVec3::new(x, 0.0, 0.0))))
                .unwrap();
            s.server
                .world
                .insert(e, Position { x: 0.0, y: 0.0 })
                .unwrap();
            e
        })
        .collect();
    // Every fifth pawn carries the next one (REPL-26): children follow their roots each pass.
    for k in (1..entities.len()).step_by(5) {
        s.server
            .world
            .insert(
                entities[k],
                euc_replication::NetRelevancyParent(entities[k - 1]),
            )
            .unwrap();
    }
    let view = |s: &mut Session, t: u64| {
        for (i, c) in conns.iter().enumerate() {
            let wobble = ((t % 40) as f64) - 20.0;
            s.server.core.set_view(
                *c,
                Some(ViewPoint {
                    position: WorldPos(DVec3::new(
                        (i % 4) as f64 * 250.0 + 25.0 + wobble,
                        0.0,
                        0.0,
                    )),
                    direction: Vec3::new(1.0, 0.0, 0.0),
                }),
            );
        }
    };
    let mut rng = Rng(23);
    let mut tick = |s: &mut Session| {
        let t = s.tick;
        view(s, t);
        for _ in 0..20 {
            let k = rng.below(entities.len() as u64) as usize;
            let x =
                f64::from((k % 4) as u32) * 250.0 + f64::from((k / 4) as u32) + rng.unit() as f64;
            s.server
                .world
                .insert(entities[k], NetOrigin(WorldPos(DVec3::new(x, 0.0, 0.0))))
                .unwrap();
        }
        if saturate {
            for _ in 0..100 {
                let k = rng.below(entities.len() as u64) as usize;
                let p = Position {
                    x: rng.unit() * 100.0,
                    y: rng.unit() * 100.0,
                };
                s.server.world.insert(entities[k], p).unwrap();
            }
        }
        step_counting(s)
    };
    // Saturated, the backlog's buffers reach their high-water mark late (none grows over a
    // further 3,000 sends).
    for _ in 0..if saturate { 2000 } else { 400 } {
        tick(&mut s);
    }
    let mut total = 0;
    let mut visits = 0;
    let mut churn = 0;
    let mut deferred = 0;
    for _ in 0..200 {
        let (server, _) = tick(&mut s);
        total += server;
        visits += s.last_send.relevancy_visits;
        churn += s.last_send.relevancy_enters + s.last_send.relevancy_leaves;
        deferred += s.last_send.budget_deferred;
    }
    assert!(visits > 10_000, "{visits}");
    assert_eq!(saturate, deferred > 0, "{deferred} held back");
    assert_eq!(churn, 0, "the views stay inside their clusters");
    assert_eq!(total, 0, "allocations in 200 spatial sends");
    if !saturate {
        s.check_all().unwrap();
    }
}

/// The most one untrusted input may make a decoder allocate (the replication spec's fuzz row).
const MAX_ALLOCATION: u64 = 64 * 1024;

/// One random message: a quarter are a registered RPC's well-formed message, half of those with
/// a bit flipped; a quarter keep a real header over random bytes; the rest are random bytes.
fn random_rpc(rng: &mut Rng, ids: &[u16]) -> Vec<u8> {
    use common::rpcs::*;
    use euc_transport::NetCodec;
    let pick = rng.below(4);
    if pick == 0 {
        let mut m = match rng.below(5) {
            0 => rpc_message(
                rng.next_u64(),
                ids[rng.below(ids.len() as u64) as usize],
                None,
                |w| w.write_bits(0, 16).unwrap(),
            ),
            1 => message(|w| {
                w.write_bits(8, 8).unwrap();
                w.write_bits(rng.next_u64(), 64).unwrap();
            }),
            _ => {
                let id = ids[rng.below(ids.len() as u64) as usize];
                let words = rng.below(140) as u16;
                rpc_message(rng.next_u64(), id, None, |w| {
                    Words(words).encode(w).unwrap()
                })
            }
        };
        if rng.chance(50) && !m.is_empty() {
            let bit = rng.below(m.len() as u64 * 8);
            m[(bit / 8) as usize] ^= 1 << (bit % 8);
        }
        return m;
    }
    let len = rng.below(1200) as usize;
    let mut m: Vec<u8> = (0..len).map(|_| rng.next_u64() as u8).collect();
    if pick == 1 && m.len() >= 11 {
        m[0] = 8;
        let id = ids[rng.below(ids.len() as u64) as usize];
        m[9..11].copy_from_slice(&id.to_le_bytes());
    }
    m
}

/// 20,000 seeded random messages into the server's RPC receive and 20,000 into the client's:
/// none panics, and none makes either allocate more than 64 KB at once. The deterministic
/// stand-in for the nightly fuzzers.
fn rpc_decoders_take_random_messages() {
    use euc_replication::fuzz;
    let (mut world, registry) = world_with(&common::rpcs::rpc_builder());
    let mut ids: Vec<u16> = registry.rpcs().map(|r| r.id).collect();
    // Ids past the registry's.
    ids.extend([ids.len() as u16, 999, u16::MAX]);
    let mut rng = Rng(0x05);
    let (mut server_ok, mut client_ok) = (0, 0);
    for i in 0..20_000u64 {
        let m = random_rpc(&mut rng, &ids);
        let on_events = rng.chance(50);
        GLOBAL.reset_largest();
        server_ok += u32::from(fuzz::server_rpc(&registry, &mut world, on_events, &m, i).is_ok());
        let largest = GLOBAL.largest_allocation();
        assert!(
            largest <= MAX_ALLOCATION,
            "server input {i}: {largest} bytes"
        );
        let m = random_rpc(&mut rng, &ids);
        GLOBAL.reset_largest();
        client_ok += u32::from(fuzz::client_rpc(&registry, &mut world, on_events, &m).is_ok());
        let largest = GLOBAL.largest_allocation();
        assert!(
            largest <= MAX_ALLOCATION,
            "client input {i}: {largest} bytes"
        );
    }
    // Some inputs were well formed, so delivery ran too.
    assert!(server_ok > 0 && client_ok > 0, "{server_ok} {client_ok}");
}

/// A sink that takes `Position` and allocates nothing.
struct Quiet(Arc<AtomicU64>);

impl ReplicationSink for Quiet {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        component.name.ends_with("::Position")
    }

    fn receive(&mut self, _: &mut World, _: Entity, _: u64, value: SinkValue<'_>) {
        if value.downcast_ref::<Position>().is_some() {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn remove(&mut self, _: &mut World, _: Entity, _: u64, _: ComponentNetId, _: SinkRemoval) {}
}

/// A sink that takes `Pose` and allocates nothing.
struct QuietPose(Arc<AtomicU64>);

impl ReplicationSink for QuietPose {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        component.name.ends_with("::Pose")
    }

    fn receive(&mut self, _: &mut World, _: Entity, _: u64, value: SinkValue<'_>) {
        if value.downcast_ref::<Pose>().is_some() {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn remove(&mut self, _: &mut World, _: Entity, _: u64, _: ComponentNetId, _: SinkRemoval) {}
}

/// A steady receive with `Position` routed to a sink allocates no more than with it in the
/// world (REPL-22; REPL-23 gates the total at 0).
fn a_routed_component_allocates_no_more() {
    let run = |routed: bool| {
        let handed = Arc::new(AtomicU64::new(0));
        let mut s = Session::new(2);
        if routed {
            for c in &mut s.clients {
                c.core
                    .add_sink(Box::new(Quiet(Arc::clone(&handed))))
                    .unwrap();
            }
        }
        s.connect_all();
        let entities: Vec<_> = (0..100)
            .map(|k| {
                let e = s.spawn();
                let p = Position {
                    x: k as f32,
                    y: 0.0,
                };
                s.server.world.insert(e, p).unwrap();
                s.server.world.insert(e, Pose { lean: 0.25 }).unwrap();
                e
            })
            .collect();
        let mut rng = Rng(23);
        let mut tick = |s: &mut Session| {
            for _ in 0..10 {
                let e = entities[rng.below(entities.len() as u64) as usize];
                let p = Position {
                    x: rng.unit() * 500.0,
                    y: rng.unit() * 500.0,
                };
                s.server.world.insert(e, p).unwrap();
            }
            step_counting(s).1
        };
        for _ in 0..300 {
            tick(&mut s);
        }
        let counted: u64 = (0..100).map(|_| tick(&mut s)).sum();
        s.check_complete().unwrap();
        (counted, handed.load(Ordering::Relaxed))
    };
    let (plain, none) = run(false);
    let (routed, handed) = run(true);
    assert_eq!(none, 0);
    assert!(handed > 1000, "{handed}");
    assert!(routed <= plain, "routed {routed} > in the world {plain}");
    println!("client receive allocations: {plain} in the world, {routed} routed");
}

/// What the client fixture adds to a steady receive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fixture {
    /// Value changes only: gated at 0.
    Steady,
    /// And one entity spawned and one despawned a tick: reported.
    Structural,
    /// And change events turned on for both components: reported.
    Notify,
}

/// The receives a client warms for before the client gates count.
const WARM_RECEIVES: usize = 1000;

/// REPL-23's gate: a steady client receive allocates nothing in total, the world and event
/// queues included. 4 clients, 200 entities, 20 value changes a tick (15 `Position`, in the
/// world, and 5 `Pose`, routed to a sink), no structural change and no change events;
/// [`WARM_RECEIVES`] receives a client to warm, then 200 counted. The structural and change-event fixtures are
/// reported, not gated.
fn a_steady_client_receive_allocates_nothing() {
    let (steady, handed) = client_receives(Fixture::Steady);
    assert!(handed > 1000, "{handed} routed values");
    assert_eq!(steady, 0, "allocations in 800 steady client receives");
    let (structural, _) = client_receives(Fixture::Structural);
    let (notify, _) = client_receives(Fixture::Notify);
    println!(
        "client receive allocations in 800 receives: steady {steady}, with a spawn and a despawn \
         a tick {structural}, with change events {notify}"
    );
}

/// The allocations of 200 counted receives on each of 4 clients, and the values the sinks took.
fn client_receives(fixture: Fixture) -> (u64, u64) {
    let handed = Arc::new(AtomicU64::new(0));
    let mut s = Session::new(4);
    for c in &mut s.clients {
        c.core
            .add_sink(Box::new(QuietPose(Arc::clone(&handed))))
            .unwrap();
        if fixture == Fixture::Notify {
            c.core.notify::<Position>().unwrap();
            c.core.notify::<Pose>().unwrap();
        }
    }
    s.connect_all();
    let mut entities: Vec<_> = (0..200)
        .map(|k| {
            let e = s.spawn();
            let p = Position {
                x: k as f32,
                y: 0.0,
            };
            s.server.world.insert(e, p).unwrap();
            s.server.world.insert(e, Pose { lean: 0.25 }).unwrap();
            e
        })
        .collect();
    let mut rng = Rng(29);
    let bare_run = schedule_run_cost();
    let mut tick = |s: &mut Session| {
        for k in 0..20 {
            let e = entities[rng.below(entities.len() as u64) as usize];
            if k < 15 {
                let p = Position {
                    x: rng.unit() * 500.0,
                    y: rng.unit() * 500.0,
                };
                s.server.world.insert(e, p).unwrap();
            } else {
                let lean = rng.unit() * 2.0 - 1.0;
                s.server.world.insert(e, Pose { lean }).unwrap();
            }
        }
        if fixture == Fixture::Structural {
            let gone = entities.swap_remove(rng.below(entities.len() as u64) as usize);
            s.server.world.despawn(gone).unwrap();
            let e = s.spawn();
            s.server
                .world
                .insert(e, Position { x: 1.0, y: 2.0 })
                .unwrap();
            s.server.world.insert(e, Pose { lean: 0.5 }).unwrap();
            entities.push(e);
        }
        let mut used = step_counting(s).1;
        // The frame's schedule run flips the event queues the receive filled: counted too, less
        // the run's own cost on an empty world (euc_ecs's sync list, one a run, not the
        // receive's).
        for c in &mut s.clients {
            let before = allocations();
            c.world.run_schedule();
            used += (allocations() - before).saturating_sub(bare_run);
        }
        used
    };
    // Long enough for every entity's history index to reach the most states it holds at once
    // (it starts small and grows: REPL-23 review S2).
    for _ in 0..WARM_RECEIVES {
        tick(&mut s);
    }
    let counted: u64 = (0..200).map(|_| tick(&mut s)).sum();
    s.check_complete().unwrap();
    (counted, handed.load(Ordering::Relaxed))
}

/// What one schedule run on an empty world allocates: the schedule's own cost, which the client
/// gate takes off each counted run.
fn schedule_run_cost() -> u64 {
    let mut world = World::new(WorldDesc::default());
    for _ in 0..10 {
        world.run_schedule();
    }
    let before = allocations();
    world.run_schedule();
    allocations() - before
}

fn steady_send_allocates_nothing() {
    steady_send(false);
}

/// REPL-47: with the snapshot digest sampler on, server and clients, a steady send still
/// allocates nothing; the rings are allocated when the sampler is set.
fn a_steady_send_with_snapshot_digests_allocates_nothing() {
    steady_send(true);
}

fn steady_send(digests: bool) {
    // Three clients there from the start, and a fourth that joins the populated world through
    // `SpawnBatch`es (REPL-10) before anything is counted.
    let mut s = Session::new(3);
    s.connect_all();
    let entities: Vec<_> = (0..200)
        .map(|k| {
            let e = s.spawn();
            s.server
                .world
                .insert(
                    e,
                    Position {
                        x: k as f32,
                        y: 0.0,
                    },
                )
                .unwrap();
            s.server.world.insert(e, Pose { lean: 0.25 }).unwrap();
            e
        })
        .collect();
    let joiner = s.add_client();
    for _ in 0..600 {
        s.step();
        if s.clients[joiner].core.catching_up().is_none() && s.check(joiner).is_ok() {
            break;
        }
    }
    s.check_complete().unwrap();
    if digests {
        let sampler = Some(euc_replication::DigestSampler { every_ticks: 2 });
        s.server.core.set_digest_sampler(sampler);
        for c in &mut s.clients {
            c.core.set_digest_sampler(sampler);
        }
    }
    // Owned entities take the resend path; every client's owner slot is set every tick.
    for (k, e) in entities.iter().take(12).enumerate() {
        s.own(*e, k % 4);
    }
    let conns: Vec<_> = (0..4).map(|i| s.server_conn(i).unwrap()).collect();
    let mut slot = [0u8; 64];
    let mut rng = Rng(17);
    let mut tick = |s: &mut Session| {
        slot[..8].copy_from_slice(&s.tick.to_le_bytes());
        for c in &conns {
            s.server.core.set_owner_slot(*c, &slot[..24]).unwrap();
        }
        // 10% of the entities change a tick.
        for _ in 0..20 {
            let e = entities[rng.below(entities.len() as u64) as usize];
            s.server
                .world
                .insert(
                    e,
                    Position {
                        x: rng.unit() * 500.0,
                        y: rng.unit() * 500.0,
                    },
                )
                .unwrap();
        }
        step_counting(s)
    };
    // Warm: every arena, ring bucket, queue and transport pool reaches its peak.
    for _ in 0..400 {
        tick(&mut s);
    }
    let mut total = 0;
    let mut client = 0;
    let mut sent = 0;
    let mut applied = 0;
    for _ in 0..200 {
        let (server, clients) = tick(&mut s);
        total += server;
        client += clients;
        sent += s.last_send.deltas;
        applied += s
            .clients
            .iter()
            .map(|c| c.last.as_ref().unwrap().deltas)
            .sum::<u32>();
    }
    assert!(sent > 1000, "{sent}");
    assert_eq!(total, 0, "allocations in 200 steady sends");
    if digests {
        let conn = s.server_conn(0).unwrap();
        assert!(s.server.core.snapshot_digests(conn).count() > 50);
        assert!(s.clients[0].core.snapshot_digests().count() > 50);
    }
    // Reported here; `a_steady_client_receive_allocates_nothing` gates the client.
    let receives = 200 * s.clients.len() as u64;
    println!(
        "steady client receive: {} allocations per receive, {:.1} per applied delta \
         ({} receives, {} deltas)",
        client / receives,
        client as f64 / f64::from(applied.max(1)),
        receives,
        applied
    );
    s.check_complete().unwrap();
}
