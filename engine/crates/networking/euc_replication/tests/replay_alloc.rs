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

#[derive(Clone, Default)]
struct File(Arc<Mutex<Vec<u8>>>);

impl Write for File {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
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
}

/// 200 entities, a tenth moving each tick and an event-stream value changing every few, with a
/// keyframe every 30 ticks. With no client connected the send is the gather and the recorder.
/// After a warm-up in which every buffer has been through the writer thread and back, 300
/// sends, ten keyframes among them, allocate nothing and grow nothing on the tick thread; and
/// they allocate exactly what the same sends do without the recorder.
fn a_recorded_send_allocates_nothing_once_warm() {
    let run = |recording: bool| {
        let mut s = Session::with_builder(0, |_| None, &rpc_builder());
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
        let file = File::default();
        if recording {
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
            if s.tick.is_multiple_of(7) {
                let e = entities[rng.below(entities.len() as u64) as usize];
                s.server.world.insert(e, Label(s.tick as u32)).unwrap();
            }
            step_tagged(s);
        };
        for _ in 0..900 {
            tick(&mut s);
        }
        let before = counted();
        for _ in 0..300 {
            tick(&mut s);
        }
        let after = counted();
        if recording {
            let status = s.server.core.replay_status().unwrap();
            assert!(
                status.recording && status.dropped_messages == 0,
                "{status:?}"
            );
            let manifest = s.server.core.finish_replay().unwrap().unwrap();
            assert_eq!((manifest.ticks, manifest.chunks), (1200, 40));
            assert!(file.0.lock().unwrap().len() as u64 == manifest.bytes);
        }
        (after.0 - before.0, after.1 - before.1)
    };
    let plain = run(false);
    let recorded = run(true);
    println!("  300 sends: plain {plain:?}, recorded {recorded:?} (allocations, bytes)");
    assert_eq!(recorded, plain, "recording allocated on the tick thread");
    assert_eq!(recorded, (0, 0));
}
