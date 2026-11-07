//! The P3 replication benchmark the perf gate reads (`cargo test --release -p euc_replication
//! --test bench -- --ignored bench_`), and a smoke run of its fixture in `cargo test` (REPL-04).
// A benchmark reads the wall clock.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::time::Instant;

use common::*;
use euc_ecs::Entity;

/// 16 clients, `entities` entities with a `Position` and a `Pose`, every client holding every
/// entity, converged.
fn fixture(clients: usize, entities: usize) -> (Session, Vec<Entity>) {
    let mut s = Session::new(clients);
    s.connect_all();
    let list: Vec<Entity> = (0..entities)
        .map(|k| {
            let e = s.spawn();
            s.server
                .world
                .insert(
                    e,
                    Position {
                        x: (k % 1000) as f32 * 0.5 - 250.0,
                        y: 0.0,
                    },
                )
                .unwrap();
            s.server.world.insert(e, Pose { lean: 0.0 }).unwrap();
            e
        })
        .collect();
    for _ in 0..600 {
        s.step();
        if s.check_all().is_ok() && s.clients.iter().all(|c| c.core.map().len() == entities) {
            break;
        }
    }
    // Until every baseline is acknowledged.
    s.run(10);
    s.check_complete().unwrap();
    (s, list)
}

/// Writes a new `Position` on `changes` random entities.
fn churn(s: &mut Session, entities: &[Entity], rng: &mut Rng, changes: usize) {
    for _ in 0..changes {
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
}

/// `Session::step`, returning the seconds the server's `receive` and `send` took, and the
/// clients' `receive`s together.
fn timed_step(s: &mut Session) -> (f64, f64) {
    s.now = s.now.add_micros(TICK_US);
    s.tick += 1;
    let now = s.now;
    for c in &mut s.clients {
        c.endpoint.flush(now).unwrap();
    }
    let srv = &mut s.server;
    srv.endpoint.poll(now, &mut srv.events).unwrap();
    let started = Instant::now();
    srv.core
        .receive(&mut srv.world, &mut srv.endpoint, &srv.events, s.tick)
        .unwrap();
    s.last_send = srv
        .core
        .send(&mut srv.world, &mut srv.endpoint, s.tick)
        .unwrap();
    let took = started.elapsed().as_secs_f64();
    srv.endpoint.flush(now).unwrap();
    let mut clients = 0.0;
    for c in &mut s.clients {
        c.endpoint.poll(now, &mut c.events).unwrap();
        let started = Instant::now();
        c.last = c.core.receive(&mut c.world, &mut c.endpoint, &c.events);
        clients += started.elapsed().as_secs_f64();
    }
    (took, clients)
}

#[test]
fn bench_fixture_smoke() {
    let (mut s, entities) = fixture(4, 200);
    let mut rng = Rng(3);
    for _ in 0..30 {
        churn(&mut s, &entities, &mut rng, 20);
        timed_step(&mut s);
        assert_eq!(s.last_send.full_states, 0, "{:?}", s.last_send);
    }
    s.run(10);
    s.check_complete().unwrap();
}

/// The module spec's P3 row: server replication CPU per 60 Hz tick with 16 clients and 2,000
/// entities, 10% of them changing a tick. Each sample is the mean of 60 ticks.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_16x60() {
    let (mut s, entities) = fixture(16, 2000);
    let mut rng = Rng(11);
    for _ in 0..120 {
        churn(&mut s, &entities, &mut rng, 200);
        timed_step(&mut s);
    }
    let mut client = 0.0;
    let mut ticks = 0;
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let mut total = 0.0;
            for _ in 0..60 {
                churn(&mut s, &entities, &mut rng, 200);
                let (server, clients) = timed_step(&mut s);
                total += server;
                client += clients;
                ticks += 1;
            }
            total / 60.0
        })
        .collect();
    // Reported, not recorded: one client's receive of 200 changed entities of 2,000 held.
    println!(
        "client receive: {:.3} ms mean",
        client * 1e3 / f64::from(ticks * s.clients.len() as u32)
    );
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_repl_16x60"),
        "s",
        &samples,
    );
    s.run(30);
    s.check_complete().unwrap();
}
