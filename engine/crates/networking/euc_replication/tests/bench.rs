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

thread_local!(
    /// The server's seconds over the timed steps, for the mean the benches print.
    static TOOK: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) }
);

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
    TOOK.with(|t| t.set(t.get() + took));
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
    run_16x60("bench_repl_16x60", None);
}

/// Reported, not gated (REPL-07 review, Q1): the same with the byte budget lifted, so every
/// changed entity is written every tick.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_16x60_unbudgeted() {
    run_16x60("bench_repl_16x60_unbudgeted", Some((1 << 20, 1 << 20)));
}

fn run_16x60(name: &str, budget: Option<(u32, u32)>) {
    let (mut s, entities) = fixture(16, 2000);
    if let Some((avg, peak)) = budget {
        s.server.core.set_budget_kbps(avg, peak);
    }
    let mut rng = Rng(11);
    for _ in 0..120 {
        churn(&mut s, &entities, &mut rng, 200);
        timed_step(&mut s);
    }
    let mut client = 0.0;
    let mut ticks = 0u32;
    let mut deferred = 0u64;
    let mut written = 0u64;
    let mut candidates = 0u64;
    let mut bytes = 0u64;
    TOOK.with(|t| t.set(0.0));
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let mut total = 0.0;
            for _ in 0..60 {
                churn(&mut s, &entities, &mut rng, 200);
                let (server, clients) = timed_step(&mut s);
                total += server;
                client += clients;
                ticks += 1;
                deferred += u64::from(s.last_send.budget_deferred);
                written += u64::from(s.last_send.deltas + s.last_send.full_states);
                candidates += u64::from(s.last_send.candidates);
                bytes += s.last_send.bytes;
            }
            total / 60.0
        })
        .collect();
    let mean = TOOK.with(|t| t.get()) * 1e3 / f64::from(ticks);
    let per_tick = |n: u64| n as f64 / f64::from(ticks);
    // Reported, not recorded.
    println!(
        "{name}: server mean {mean:.3} ms; {:.0} candidates, {:.0} written, {:.0} deferred a tick; \
         {:.1} KB/s a client; client receive {:.3} ms mean",
        per_tick(candidates),
        per_tick(written),
        per_tick(deferred),
        per_tick(bytes) * 60.0 / 1024.0 / s.clients.len() as f64,
        client * 1e3 / f64::from(ticks * s.clients.len() as u32)
    );
    if budget.is_none() {
        // The gate measures the backlog path: the default budget must hold entities back.
        assert!(
            deferred > 0,
            "the fixture does not saturate the default budget"
        );
    }
    euc_verify_harness::bench::record(
        &format!("{}::{name}", env!("CARGO_PKG_NAME")),
        "s",
        &samples,
    );
    s.run(30);
    s.check_complete().unwrap();
}

/// REPL-20 review N5 and REPL-07 review N2, reported and not gated: the gate's fixture with 10
/// entities despawned and 10 spawned every tick beside the 200 changes, at the default budget.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_churn_16x60() {
    let (mut s, mut entities) = fixture(16, 2000);
    let mut rng = Rng(13);
    let tick = |s: &mut Session, entities: &mut Vec<Entity>, rng: &mut Rng| {
        for _ in 0..10 {
            let k = rng.below(entities.len() as u64) as usize;
            let gone = entities.swap_remove(k);
            s.server.world.despawn(gone).unwrap();
            s.spawned.retain(|e| *e != gone);
            let e = s.spawn();
            s.server
                .world
                .insert(e, Position { x: 1.0, y: 2.0 })
                .unwrap();
            s.server.world.insert(e, Pose { lean: 0.0 }).unwrap();
            entities.push(e);
        }
        churn(s, entities, rng, 200);
        timed_step(s).0
    };
    for _ in 0..120 {
        tick(&mut s, &mut entities, &mut rng);
    }
    TOOK.with(|t| t.set(0.0));
    let mut ticks = 0u32;
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let mut total = 0.0;
            for _ in 0..60 {
                total += tick(&mut s, &mut entities, &mut rng);
                ticks += 1;
            }
            total / 60.0
        })
        .collect();
    println!(
        "bench_repl_churn_16x60: server mean {:.3} ms",
        TOOK.with(|t| t.get()) * 1e3 / f64::from(ticks)
    );
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_repl_churn_16x60"),
        "s",
        &samples,
    );
    s.run(30);
    s.check_complete().unwrap();
}

/// A uniform draw in [0, 1].
fn u01(rng: &mut Rng) -> f64 {
    f64::from(rng.unit()) * 0.5 + 0.5
}

/// Classes with the spec's radii: props at 150 m, pawns at 1,000 m.
fn spatial_builder() -> euc_replication::ReplicationRegistryBuilder {
    let mut b = builder();
    b.register_class(euc_replication::NetClassDesc::new("bench_prop", 150.0))
        .unwrap();
    b.register_class(euc_replication::NetClassDesc::new("bench_pawn", 1_000.0))
        .unwrap();
    b
}

fn origin(x: f64, z: f64) -> euc_replication::NetOrigin {
    euc_replication::NetOrigin(euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z)))
}

fn view_at(x: f64, z: f64) -> euc_replication::ViewPoint {
    euc_replication::ViewPoint {
        position: euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z)),
        direction: euc_math::Vec3::new(1.0, 0.0, 0.0),
    }
}

/// REPL-06, reported and not gated: 16 clients moving over 1 km², 1,800 props and 200 pawns,
/// pawns moving and 10% of entities changing a tick. Each sample is the mean of 60 ticks of the
/// server's receive and send.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_relevancy_16x60() {
    let mut s = Session::with_builder(16, |_| None, &spatial_builder());
    s.server
        .core
        .set_relevancy_mode(euc_replication::RelevancyMode::Spatial);
    s.connect_all();
    let mut rng = Rng(29);
    let (prop, pawn) = (s.class("bench_prop"), s.class("bench_pawn"));
    let mut pawns = Vec::new();
    let mut all = Vec::new();
    for k in 0..2000 {
        let w = &mut s.server.world;
        let e = w.spawn();
        let class = if k < 200 { pawn } else { prop };
        w.insert(
            e,
            euc_replication::NetReplicate {
                class,
                template: None,
            },
        )
        .unwrap();
        w.insert(e, Position { x: 0.0, y: 0.0 }).unwrap();
        w.insert(e, Pose { lean: 0.0 }).unwrap();
        let (x, z) = (u01(&mut rng) * 1000.0, u01(&mut rng) * 1000.0);
        w.insert(e, origin(x, z)).unwrap();
        if k < 200 {
            pawns.push((e, x, z));
        }
        all.push(e);
    }
    let conns: Vec<_> = (0..16).map(|i| s.server_conn(i).unwrap()).collect();
    let mut views: Vec<(f64, f64)> = (0..16)
        .map(|_| (u01(&mut rng) * 1000.0, u01(&mut rng) * 1000.0))
        .collect();
    let mut tick = |s: &mut Session, rng: &mut Rng| {
        for (c, v) in conns.iter().zip(views.iter_mut()) {
            v.0 = (v.0 + (u01(rng) - 0.5) * 10.0).clamp(0.0, 1000.0);
            v.1 = (v.1 + (u01(rng) - 0.5) * 10.0).clamp(0.0, 1000.0);
            s.server.core.set_view(*c, Some(view_at(v.0, v.1)));
        }
        for p in &mut pawns {
            p.1 = (p.1 + (u01(rng) - 0.5) * 2.0).clamp(0.0, 1000.0);
            p.2 = (p.2 + (u01(rng) - 0.5) * 2.0).clamp(0.0, 1000.0);
            s.server.world.insert(p.0, origin(p.1, p.2)).unwrap();
        }
        churn(s, &all, rng, 200);
        timed_step(s).0
    };
    for _ in 0..300 {
        tick(&mut s, &mut rng);
    }
    let mut relevant = 0u64;
    let mut visits = 0u64;
    let mut ticks = 0u64;
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| {
            let mut total = 0.0;
            for _ in 0..60 {
                total += tick(&mut s, &mut rng);
                relevant += u64::from(s.last_send.relevant);
                visits += u64::from(s.last_send.relevancy_visits);
                ticks += 1;
            }
            total / 60.0
        })
        .collect();
    println!(
        "relevant per client {:.0}, grid visits per client per tick {:.0}",
        relevant as f64 / (ticks * 16) as f64,
        visits as f64 / (ticks * 16) as f64
    );
    euc_verify_harness::bench::record(
        concat!(env!("CARGO_PKG_NAME"), "::bench_repl_relevancy_16x60"),
        "s",
        &samples,
    );
}

/// REPL-06's one-off scale measurement for REPL-13 (not recorded): the relevancy pass alone for
/// 64 clients over 10,000 entities on 11 km × 11 km, views moving, mixed radii.
#[test]
#[ignore = "a measurement"]
fn measure_relevancy_64x10k() {
    let mut s = Session::with_builder(0, |_| None, &spatial_builder());
    s.server
        .core
        .set_relevancy_mode(euc_replication::RelevancyMode::Spatial);
    let mut rng = Rng(31);
    let (prop, pawn) = (s.class("bench_prop"), s.class("bench_pawn"));
    for k in 0..10_000 {
        let w = &mut s.server.world;
        let e = w.spawn();
        let class = if k < 500 { pawn } else { prop };
        w.insert(
            e,
            euc_replication::NetReplicate {
                class,
                template: None,
            },
        )
        .unwrap();
        w.insert(e, Position { x: 0.0, y: 0.0 }).unwrap();
        w.insert(
            e,
            origin(u01(&mut rng) * 11_000.0, u01(&mut rng) * 11_000.0),
        )
        .unwrap();
    }
    s.step();
    let mut views: Vec<(f64, f64)> = (0..64)
        .map(|_| (u01(&mut rng) * 11_000.0, u01(&mut rng) * 11_000.0))
        .collect();
    let mut total = 0.0;
    let mut visits = 0u64;
    let mut relevant = 0u64;
    let ticks = 600u64;
    for t in 0..ticks + 60 {
        for (i, v) in views.iter_mut().enumerate() {
            v.0 = (v.0 + (u01(&mut rng) - 0.5) * 10.0).clamp(0.0, 11_000.0);
            v.1 = (v.1 + (u01(&mut rng) - 0.5) * 10.0).clamp(0.0, 11_000.0);
            s.server.core.set_view(
                euc_transport::ConnectionId(1_000 + i as u32),
                Some(view_at(v.0, v.1)),
            );
        }
        let started = Instant::now();
        let (v, r) = s
            .server
            .core
            .bench_relevancy_pass(&s.server.world, s.tick + t);
        let took = started.elapsed().as_secs_f64();
        if t >= 60 {
            total += took;
            visits += u64::from(v);
            relevant += u64::from(r);
        }
    }
    println!(
        "64 clients x 10,000 entities: {:.2} us per client per tick ({:.3} ms a tick), \
         {:.0} grid visits and {:.0} relevant per client",
        total * 1e6 / (ticks * 64) as f64,
        total * 1e3 / ticks as f64,
        visits as f64 / (ticks * 64) as f64,
        relevant as f64 / (ticks * 64) as f64,
    );
}
