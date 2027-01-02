//! REPL-09 (C6): recording allocates nothing on the tick thread once warm, keyframes included,
//! and a damaged replay file never makes a reader allocate more than a block and a message.
//!
//! The recorder's writer thread compresses while the tick thread runs, so a process-wide count
//! would see its allocations too. This binary installs `EucAllocator`, which counts per thread
//! and per tag: each `send` runs under a tag of its own, and only the tick thread's allocations
//! (and bytes, which a `Vec` that grows in place changes without a new allocation) are read.
//! Its own test binary without libtest's harness, so nothing else runs on the measuring thread.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::rpcs::rpc_builder;
use common::*;
use euc_memory::{flush_thread_counters, tag_stats, with_tag, EucAllocator, MemTag};
use euc_replication::{ReplayDesc, WhenBehind};

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

const TAG: MemTag = MemTag::Tools;

/// REPL-38 (T10): a value holding an entity reference, changed on some entities every tick, so
/// the recorder maps references on every send.
#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Debug,
    PartialEq,
)]
#[replicated(stream = snapshot, condition = All)]
pub struct Link {
    pub to: euc_replication::NetEntity,
    pub n: u32,
}
impl euc_ecs::Component for Link {}

fn builder_with_link() -> euc_replication::ReplicationRegistryBuilder {
    let mut b = rpc_builder();
    b.register::<Link>().unwrap();
    b
}

/// The file a recording writes into; a slow one sleeps on each write, on the writer thread, so
/// the tick thread outruns it and waits for buffers (REPL-40).
#[derive(Clone, Default)]
struct File(Arc<Mutex<Vec<u8>>>, bool);

impl Write for File {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.1 {
            // Several times what 30 ticks take, so a busy machine's slow ticks still outrun it.
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The tick thread's allocations and live bytes under [`TAG`].
fn counted() -> (u64, i64) {
    flush_thread_counters();
    let s = tag_stats(TAG);
    (s.allocations, s.live_bytes)
}

/// One tick with the server's `send` alone under the tag.
fn step_tagged(s: &mut Session) {
    s.now = s.now.add_micros(TICK_US);
    s.tick += 1;
    let now = s.now;
    let srv = &mut s.server;
    srv.endpoint.poll(now, &mut srv.events).unwrap();
    srv.core
        .receive(&mut srv.world, &mut srv.endpoint, &srv.events, s.tick)
        .unwrap();
    s.last_send = with_tag(TAG, || {
        srv.core
            .send(&mut srv.world, &mut srv.endpoint, s.tick)
            .unwrap()
    });
    srv.endpoint.flush(now).unwrap();
}

fn main() {
    a_recorded_send_allocates_nothing_once_warm();
    println!("a_recorded_send_allocates_nothing_once_warm ... ok");
    a_send_waiting_on_a_slow_writer_allocates_nothing();
    println!("a_send_waiting_on_a_slow_writer_allocates_nothing ... ok");
}

/// What [`run`] measured: the tick thread's allocations and bytes over the measured sends, and
/// the hand-overs that waited for the writer in them.
struct Measured {
    counted: (u64, i64),
    waits: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Recording {
    Off,
    On,
    /// Behind a slow writer, beside a thread spinning on each other core.
    Behind,
}

/// 200 entities, a tenth moving each tick, five changing a `Link` to another entity (REPL-38) and
/// an event-stream value changing every few, with a keyframe every 30 ticks. With no client
/// connected the send is the gather and the recorder.
/// After a warm-up in which every buffer has been through the writer thread and back, 300
/// sends, ten keyframes among them, allocate nothing and grow nothing on the tick thread; and
/// they allocate exactly what the same sends do without the recorder.
fn a_recorded_send_allocates_nothing_once_warm() {
    let plain = run(Recording::Off).counted;
    let recorded = run(Recording::On).counted;
    println!("  300 sends: plain {plain:?}, recorded {recorded:?} (allocations, bytes)");
    assert_eq!(recorded, plain, "recording allocated on the tick thread");
    assert_eq!(recorded, (0, 0));
}

/// REPL-40: in Wait mode behind a writer that sleeps on each write, with every other core busy,
/// the tick thread waits for buffers many times in the measured sends, parked, and still
/// allocates nothing; the recording writes every tick.
fn a_send_waiting_on_a_slow_writer_allocates_nothing() {
    let plain = run(Recording::Off).counted;
    let behind = run(Recording::Behind);
    println!(
        "  300 sends behind a slow writer: plain {plain:?}, recorded {:?}, {} waits",
        behind.counted, behind.waits
    );
    assert!(behind.waits > 0, "the writer never fell behind");
    assert_eq!(behind.counted, plain, "a wait allocated on the tick thread");
    assert_eq!(behind.counted, (0, 0));
}

/// 200 entities as in [`a_recorded_send_allocates_nothing_once_warm`]: 900 warm-up sends, then
/// 300 measured.
fn run(recording: Recording) -> Measured {
    {
        let mut s = Session::with_builder(0, |_| None, &builder_with_link());
        let entities: Vec<_> = (0..200)
            .map(|k| {
                let e = s.spawn();
                let w = &mut s.server.world;
                w.insert(
                    e,
                    Position {
                        x: k as f32,
                        y: 0.0,
                    },
                )
                .unwrap();
                w.insert(e, Pose { lean: 0.25 }).unwrap();
                w.insert(e, Label(k)).unwrap();
                e
            })
            .collect();
        let file = File(Default::default(), recording == Recording::Behind);
        if recording != Recording::Off {
            let mut d = ReplayDesc::new(1);
            d.chunk_ticks = Some(30);
            d.when_behind = WhenBehind::Wait;
            s.server
                .core
                .start_replay(d, Box::new(file.clone()))
                .unwrap();
        }
        let mut rng = Rng(17);
        let mut tick = |s: &mut Session| {
            for _ in 0..20 {
                let e = entities[rng.below(entities.len() as u64) as usize];
                let (x, y) = (rng.unit() * 500.0, rng.unit() * 500.0);
                s.server.world.insert(e, Position { x, y }).unwrap();
            }
            for _ in 0..5 {
                let e = entities[rng.below(entities.len() as u64) as usize];
                let to = entities[rng.below(entities.len() as u64) as usize];
                if let Some(to) = s.server.core.net_entity(to) {
                    let n = s.tick as u32;
                    s.server.world.insert(e, Link { to, n }).unwrap();
                }
            }
            if s.tick.is_multiple_of(7) {
                let e = entities[rng.below(entities.len() as u64) as usize];
                s.server.world.insert(e, Label(s.tick as u32)).unwrap();
            }
            step_tagged(s);
        };
        for _ in 0..900 {
            tick(&mut s);
        }
        // Spawned before the count: a thread spinning on each other core.
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let busy: Vec<_> = if recording == Recording::Behind {
            let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
            (1..cores)
                .map(|_| {
                    let stop = Arc::clone(&stop);
                    std::thread::spawn(move || {
                        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                            std::hint::spin_loop();
                        }
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let waits_before = s.server.core.replay_status().map_or(0, |r| r.waits);
        let before = counted();
        for _ in 0..300 {
            tick(&mut s);
        }
        let after = counted();
        let waits = s.server.core.replay_status().map_or(0, |r| r.waits) - waits_before;
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for b in busy {
            b.join().unwrap();
        }
        if recording != Recording::Off {
            let status = s.server.core.replay_status().unwrap();
            assert!(
                status.recording && status.dropped_messages == 0,
                "{status:?}"
            );
            let manifest = s.server.core.finish_replay().unwrap().unwrap();
            assert_eq!((manifest.ticks, manifest.chunks), (1200, 40));
            assert!(file.0.lock().unwrap().len() as u64 == manifest.bytes);
        }
        Measured {
            counted: (after.0 - before.0, after.1 - before.1),
            waits,
        }
    }
}
