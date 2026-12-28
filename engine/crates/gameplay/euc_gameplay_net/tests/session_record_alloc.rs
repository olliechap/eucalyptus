//! GAME-79: the tick thread allocates nothing for a recording without a network: not in a recorded
//! tick once warm, keyframes included, and not in a tick that no file has.
//!
//! The writer has a thread of its own, so this binary installs `EucAllocator`, which counts by
//! thread and tag. It runs without libtest's harness.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/session.rs"]
mod session;

use std::sync::atomic::{AtomicU64, Ordering};

use cars::*;
use euc_ecs::{Entity, SystemDesc, World};
use euc_gameplay::{start_mount_on, RESPAWN};
use euc_gameplay_net::SESSION_RECORD;
use euc_memory::{flush_thread_counters, tag_stats, with_tag, EucAllocator, MemTag};
use session::*;

#[global_allocator]
static GLOBAL: EucAllocator = EucAllocator::new();

const TAG: MemTag = MemTag::Tools;

static BEFORE: AtomicU64 = AtomicU64::new(0);
/// What [`SESSION_RECORD`] allocated.
static USED: AtomicU64 = AtomicU64::new(0);
static RUNS: AtomicU64 = AtomicU64::new(0);

fn counted() -> u64 {
    flush_thread_counters();
    tag_stats(TAG).allocations
}

/// Systems right before and after the one that is counted.
fn probe(world: &mut World) {
    let desc = |name| SystemDesc {
        name,
        reads: &[],
        writes: &[],
    };
    world.add_system_between(RESPAWN, SESSION_RECORD, desc("test.before"), |_| {
        BEFORE.store(counted(), Ordering::Relaxed);
    });
    world.add_system_after(SESSION_RECORD, desc("test.after"), |_| {
        let used = counted() - BEFORE.load(Ordering::Relaxed);
        USED.fetch_add(used, Ordering::Relaxed);
        RUNS.fetch_add(1, Ordering::Relaxed);
    });
    // Nothing runs between them and it.
    world.chain(
        euc_ecs::ScheduleLabel::Tick,
        &[
            "test.before",
            SESSION_RECORD,
            "test.after",
            euc_gameplay::LOUDNESS,
        ],
    );
}

struct Moving {
    session: Session,
    cars: Vec<Entity>,
    walkers: Vec<Entity>,
    tick: u64,
}

impl Moving {
    fn new() -> Self {
        let session = Session::new(Kind::Recordable);
        let cars: Vec<Entity> = (0..4)
            .map(|i| session.car(at(30.0 + 6.0 * i as f64, RIDE_M, 200.0), 0.0))
            .collect();
        for (i, car) in cars.iter().enumerate() {
            let (_, pawn) = session.player(at(28.4 + 6.0 * i as f64, 0.0, 200.0), 0.0);
            session.world(|w| start_mount_on(w, pawn, *car, 0)).unwrap();
        }
        let walkers = (0..8)
            .map(|i| session.player(at(-5.0 * i as f64, 0.0, 100.0), 0.0).0)
            .collect();
        session.world(probe);
        Self {
            session,
            cars,
            walkers,
            tick: 0,
        }
    }

    /// A tick by hand, as `RecorderPlugin` runs it: what the system and `record` allocated.
    fn tick(&mut self) -> (u64, u64) {
        self.tick += 1;
        let recorder = self.session.recorder.clone().unwrap();
        let mut recorder = recorder.lock().unwrap();
        self.session.world(|w| {
            for car in &self.cars {
                drive_car(w, *car, 0.5, 0.0, 0.05);
            }
            for walker in &self.walkers {
                walk(w, *walker, self.tick as f32 * 0.01, 1.0);
            }
            USED.store(0, Ordering::Relaxed);
            let begin = with_tag(TAG, || {
                let before = counted();
                recorder.begin_tick(w, self.tick);
                counted() - before
            });
            with_tag(TAG, || w.run_schedule());
            let record = with_tag(TAG, || {
                let before = counted();
                recorder.record(w, self.tick).unwrap();
                counted() - before
            });
            (USED.load(Ordering::Relaxed), begin + record)
        })
    }

    fn quiet(&mut self, ticks: u32, what: &str) {
        let (mut system, mut record) = (0, 0);
        RUNS.store(0, Ordering::Relaxed);
        for _ in 0..ticks {
            let (s, r) = self.tick();
            system += s;
            record += r;
        }
        assert_eq!(RUNS.load(Ordering::Relaxed), u64::from(ticks), "{what}");
        println!("{what}: {system} in the system, {record} in the recorder, {ticks} ticks");
        assert_eq!((system, record), (0, 0), "{what}");
    }
}

fn main() {
    let mut moving = Moving::new();
    moving.quiet(120, "never recorded");
    let file = moving.session.record(30);
    // Until each buffer has been to the writer and back.
    for _ in 0..600 {
        moving.tick();
    }
    moving.quiet(240, "recorded");
    assert!(!moving.session.finish(file).is_empty());
    // The first tick after a file says that none is written.
    moving.tick();
    moving.quiet(120, "after a recording");
    println!("a_recorded_tick_allocates_nothing ... ok");
}
