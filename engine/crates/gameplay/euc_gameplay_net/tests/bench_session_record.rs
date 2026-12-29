//! `bench_session_record` (GAME-79): what recording a game without a network adds to its tick, with
//! 16 driven cars, their drivers, 40 pawns on foot and 40 registered types of the game's own: the
//! mirrors, the gather and the encoding. The target is 0.15 ms, the limit 0.4 ms. By hand, run it
//! optimised:
//! `cargo test --release -p euc_gameplay_net --test bench_session_record -- --ignored --nocapture`.

#[path = "common/cars.rs"]
mod cars;
mod common;
#[path = "common/session.rs"]
mod session;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use cars::*;
use euc_ecs::{Component, Entity, ScheduleLabel, SystemDesc, World};
use euc_gameplay::{seat_of, start_mount_on, LOUDNESS, RESPAWN};
use euc_gameplay_net::SESSION_RECORD;
use euc_physics::{Velocity, WorldTransform};
use euc_replication::{ReplayDesc, ReplicationRegistryBuilder, WhenBehind};
use euc_verify_harness::bench;
use session::*;

/// Types that a game has registered, on its cars and pawns.
macro_rules! own {
    ($($name:ident)*) => {
        $(
            #[derive(
                euc_reflect::Reflect,
                euc_transport::NetCodec,
                euc_replication::Replicated,
                Clone,
                Copy,
                Debug,
                PartialEq,
            )]
            #[replicated(stream = snapshot, condition = All)]
            struct $name {
                amount: u32,
            }
            impl Component for $name {}
        )*
        fn register_own(b: &mut ReplicationRegistryBuilder) {
            $(b.register::<$name>().unwrap();)*
        }
    };
}
own!(A0 A1 A2 A3 A4 A5 A6 A7 A8 A9 B0 B1 B2 B3 B4 B5 B6 B7 B8 B9
     C0 C1 C2 C3 C4 C5 C6 C7 C8 C9 D0 D1 D2 D3 D4 D5 D6 D7 D8 D9);

const CARS: usize = 16;
const WALKERS: usize = 40;
const WARM: u64 = 300;
const MINUTE: u64 = 3_600;

/// When [`SESSION_RECORD`] began, and how long it took.
static BEGAN: Mutex<Option<Instant>> = Mutex::new(None);
static TOOK: Mutex<Duration> = Mutex::new(Duration::ZERO);

#[allow(clippy::disallowed_methods)]
fn probe(world: &mut World) {
    let desc = |name| SystemDesc {
        name,
        reads: &[],
        writes: &[],
    };
    world.add_system_between(RESPAWN, SESSION_RECORD, desc("test.before"), |_| {
        *BEGAN.lock().unwrap() = Some(Instant::now());
    });
    world.add_system_after(SESSION_RECORD, desc("test.after"), |_| {
        let began = BEGAN.lock().unwrap().take().unwrap();
        *TOOK.lock().unwrap() = began.elapsed();
    });
    // Nothing runs between them and it.
    world.chain(
        ScheduleLabel::Tick,
        &["test.before", SESSION_RECORD, "test.after", LOUDNESS],
    );
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1.0e3
}

fn median(mut of: Vec<f64>) -> f64 {
    of.sort_by(f64::total_cmp);
    of[of.len() / 2]
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)]
fn bench_session_record() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let session = Session::with(Kind::Recordable, false, register_own);
    let cars: Vec<Entity> = (0..CARS)
        .map(|i| session.car(at(6.0 * i as f64 - 48.0, RIDE_M, 400.0), 0.0))
        .collect();
    let mut pawns = Vec::new();
    for (i, car) in cars.iter().enumerate() {
        let (_, pawn) = session.player(at(6.0 * i as f64 - 49.6, 0.0, 400.0), 0.0);
        session.world(|w| start_mount_on(w, pawn, *car, 0)).unwrap();
        pawns.push(pawn);
    }
    let mut walkers = Vec::new();
    for i in 0..WALKERS {
        let feet = at((i % 8) as f64 * 5.0 - 90.0, 0.0, (i / 8) as f64 * 5.0);
        let (controller, pawn) = session.player(feet, 0.0);
        walkers.push(controller);
        pawns.push(pawn);
    }
    session.world(|w| {
        for (e, amount) in cars.iter().chain(&pawns).zip(0..) {
            w.insert(*e, A0 { amount }).unwrap();
            w.insert(*e, B0 { amount }).unwrap();
            w.insert(*e, C0 { amount }).unwrap();
        }
        probe(w);
    });
    let mut desc = ReplayDesc::new(79);
    desc.when_behind = WhenBehind::Stop;
    let file = session.start(desc);
    let recorder = session.recorder.clone().unwrap();
    let mut recorder = recorder.lock().unwrap();
    let (mut samples, mut systems, mut keyframes) = (Vec::new(), Vec::new(), Vec::new());
    for t in 1..=WARM + MINUTE {
        session.world(|w| {
            for (i, car) in cars.iter().enumerate() {
                let bend = (t as f32 * 0.01 + i as f32).sin() * 0.3;
                drive_car(w, *car, 0.3, 0.0, bend);
            }
            for (i, walker) in walkers.iter().enumerate() {
                walk(w, *walker, t as f32 * 0.02 + i as f32, 1.0);
            }
            recorder.begin_tick(w, t);
            w.run_schedule();
            let began = Instant::now();
            recorder.record(w, t).unwrap();
            let record = began.elapsed();
            if t <= WARM {
                return;
            }
            let system = *TOOK.lock().unwrap();
            // A keyframe comes every ten seconds, from the first tick on.
            if (t - 1).is_multiple_of(600) {
                keyframes.push(ms(system + record));
            }
            samples.push(ms(system + record));
            systems.push(ms(system));
        });
    }
    // What was measured is cars on the floor, driven.
    session.world(|w| {
        for (i, car) in cars.iter().enumerate() {
            let height = w.get::<WorldTransform>(*car).unwrap().position.0.y - FLOOR_Y;
            assert!((height - RIDE_M).abs() < 0.3, "car {i} is {height} m up");
            let speed = w.get::<Velocity>(*car).unwrap().linear.length();
            assert!(speed > 2.0, "car {i} goes {speed} m/s");
            let seat = seat_of(w, pawns[i]).map(|(on, _)| on);
            assert_eq!(seat, Some(*car), "car {i}");
        }
    });
    let worst = samples.iter().copied().fold(0.0, f64::max);
    bench::record("euc_gameplay::bench_session_record", "ms", &samples);
    let began = Instant::now();
    let manifest = recorder.finish().unwrap().unwrap();
    let finish = ms(began.elapsed());
    assert_eq!(file.take().len() as u64, manifest.bytes);
    println!(
        "median {:.4} ms, of it the mirrors {:.4} ms",
        median(samples),
        median(systems)
    );
    println!("the worst tick {worst:.4} ms");
    println!("a keyframe's tick {:.4} ms", median(keyframes));
    println!(
        "a minute's file {} bytes",
        manifest.bytes * MINUTE / (WARM + MINUTE)
    );
    println!("finish {finish:.3} ms");
}
