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
    let tick = s.tick;
    // One unit of the instruction report (VER-16) once a bench opens its count.
    s.last_send = euc_verify_harness::bench::counted(|| {
        srv.core
            .receive(&mut srv.world, &mut srv.endpoint, &srv.events, tick)
            .unwrap();
        srv.core
            .send(&mut srv.world, &mut srv.endpoint, tick)
            .unwrap()
    });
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    run_16x60("bench_repl_16x60", None);
}

/// Reported, not gated (REPL-07 review, Q1): the same with the byte budget lifted, so every
/// changed entity is written every tick.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_16x60_unbudgeted() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    run_16x60("bench_repl_16x60_unbudgeted", Some((1 << 20, 1 << 20)));
}

fn run_16x60(name: &str, budget: Option<(u32, u32)>) {
    println!("{name}: {}", euc_verify_harness::bench::host_header());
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
    euc_replication::faults::take_gather_ns();
    euc_verify_harness::bench::count_from_here();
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
    euc_verify_harness::bench::record_counted(
        &format!("{}::{name}", env!("CARGO_PKG_NAME")),
        "tick",
    );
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
    println!("{name}: {}", fast_deltas(&s.server.registry));
    // REPL-39: the server's delta gather, within the server mean.
    let gather =
        euc_replication::faults::take_gather_ns().map(|ns| ns as f64 / 1e3 / f64::from(ticks));
    println!(
        "{name}: gather {:.1} us a tick of the server mean (changes {:.1}, assign {:.1}, encode \
         {:.1}, the rest {:.1})",
        gather.iter().sum::<f64>(),
        gather[0],
        gather[1],
        gather[2],
        gather[3]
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

/// The module spec's P6 row (REPL-12): 150 clients among 60,000 entities, 3,000 of them
/// changing a tick, at 60 Hz. The time is the send phase's own, over the pool a dedicated server
/// starts on this machine; the same on one thread is printed beside it.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_150x60() {
    let _alone = euc_verify_harness::bench::exclusive();
    run_spread("bench_repl_150x60", 150, 60_000, 3000, 60);
}

/// The P6 row for a smaller session at 128 Hz: 48 clients among 20,000 entities, 1,000 of them
/// changing a tick.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_48x128() {
    let _alone = euc_verify_harness::bench::exclusive();
    run_spread("bench_repl_48x128", 48, 20_000, 1000, 128);
}

/// Clients spread over a square world, walking, each with about 160 entities relevant to it (as
/// printed: `Rng::unit` is -1 to 1, so there is one entity for each 471 m²); the entities that
/// change are anywhere in it.
fn run_spread(name: &str, clients: usize, entities: usize, changes: usize, hz: u16) {
    use euc_kernel::JobSystem;
    use euc_math::{DVec3, Vec3, WorldPos};
    use euc_replication::{NetOrigin, RelevancyMode, ViewPoint};

    println!("{name}: {}", euc_verify_harness::bench::host_header());
    // They all come from one address at once.
    let many = |desc: &mut euc_transport::EndpointDesc| {
        desc.config.max_connections = clients as u32;
        desc.config.handshake_burst = 1000;
    };
    let mut s = Session::with(clients, |_| None, many);
    s.server.core.set_relevancy_mode(RelevancyMode::Spatial);
    s.server.core.set_tick_rate(hz);
    s.connect_all();
    let conns: Vec<_> = (0..clients).map(|i| s.server_conn(i).unwrap()).collect();
    let mut rng = Rng(17);
    let side = (entities as f64 * 117.8).sqrt();
    let mut anywhere = |_: usize| {
        let (x, z) = (f64::from(rng.unit()) * side, f64::from(rng.unit()) * side);
        DVec3::new(x, 0.0, z)
    };
    let starts: Vec<DVec3> = (0..clients).map(&mut anywhere).collect();
    let list: Vec<Entity> = (0..entities)
        .map(|k| {
            let at = WorldPos(anywhere(k));
            let e = s.spawn();
            let world = &mut s.server.world;
            world.insert(e, NetOrigin(at)).unwrap();
            world.insert(e, Position { x: 0.0, y: 0.0 }).unwrap();
            world.insert(e, Pose { lean: 0.0 }).unwrap();
            e
        })
        .collect();
    let mut rng = Rng(11);
    let mut tick = |s: &mut Session| {
        churn(s, &list, &mut rng, changes);
        let walked = s.tick as f64 * 5.0 / f64::from(hz);
        for (conn, at) in conns.iter().zip(&starts) {
            let position = WorldPos(DVec3::new(at.x + walked, 0.0, at.z));
            let direction = Vec3::new(1.0, 0.0, 0.0);
            let view = ViewPoint {
                position,
                direction,
            };
            s.server.core.set_view(*conn, Some(view));
        }
        timed_step(s).0
    };
    for _ in 0..240 {
        tick(&mut s);
    }
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let pool = std::sync::Arc::new(JobSystem::new(workers.saturating_sub(2)));
    for jobs in [None, Some(pool)] {
        let threads = jobs.as_ref().map_or(1, |j| j.worker_count() + 1);
        let pooled = jobs.is_some();
        s.server.core.set_jobs(jobs);
        let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
            .map(|_| (0..20).map(|_| tick(&mut s)).sum::<f64>() / 20.0)
            .collect();
        let mean = samples.iter().sum::<f64>() * 1e3 / samples.len().max(1) as f64;
        println!(
            "{name}: {threads} threads, server mean {mean:.3} ms; {} relevant, {} candidates, {} \
             held back in the last tick",
            s.last_send.relevant, s.last_send.candidates, s.last_send.budget_deferred
        );
        if pooled {
            euc_verify_harness::bench::record(
                &format!("{}::{name}", env!("CARGO_PKG_NAME")),
                "s",
                &samples,
            );
        }
    }
}

/// REPL-10's CPU report, not gated (the P3 CPU gate is carried to REPL-12): the gate's
/// fixture with 15 settled clients, then a 16th joining. Prints the server's mean and worst
/// tick during the join against the same number of ticks before it, and the tick of the
/// joiner's first walk (which orders its catch-up) on its own.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_16x60_join() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let name = "bench_repl_16x60_join";
    println!("{name}: {}", euc_verify_harness::bench::host_header());
    let (mut s, entities) = fixture(15, 2000);
    let mut rng = Rng(11);
    for _ in 0..120 {
        churn(&mut s, &entities, &mut rng, 200);
        timed_step(&mut s);
    }
    let mut before = Vec::new();
    for _ in 0..240 {
        churn(&mut s, &entities, &mut rng, 200);
        before.push(timed_step(&mut s).0);
    }
    let joiner = s.add_client();
    let mut during = Vec::new();
    let mut first_walk = None;
    for _ in 0..1200 {
        churn(&mut s, &entities, &mut rng, 200);
        let (took, _) = timed_step(&mut s);
        let status = s
            .server_conn(joiner)
            .and_then(|c| s.server.core.join_status(c));
        if let Some(st) = status {
            if st.began_tick == Some(s.tick) {
                first_walk = Some(took);
            } else if st.began_tick.is_some() {
                during.push(took);
            }
        }
        if s.clients[joiner].core.catching_up().is_none() {
            break;
        }
    }
    let stats = |v: &[f64]| {
        let mean = v.iter().sum::<f64>() / v.len().max(1) as f64;
        let worst = v.iter().copied().fold(0.0, f64::max);
        (mean * 1e3, worst * 1e3)
    };
    let n = during.len().min(before.len());
    let (bm, bw) = stats(&before[before.len() - n..]);
    let (dm, dw) = stats(&during);
    println!(
        "{name}: join {} ticks; server mean {dm:.3} ms, worst {dw:.3} ms during it, against \
         {bm:.3} ms and {bw:.3} ms over the {n} ticks before; first walk {:.3} ms",
        during.len() + 1,
        first_walk.unwrap_or(0.0) * 1e3
    );
    s.run(30);
    s.check_complete().unwrap();
}

/// REPL-20 review N5 and REPL-07 review N2, reported and not gated: the gate's fixture with 10
/// entities despawned and 10 spawned every tick beside the 200 changes, at the default budget.
#[test]
#[ignore = "a benchmark"]
fn bench_repl_churn_16x60() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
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

/// A sink that keeps a recording's bytes.
#[derive(Clone, Default)]
struct ReplayFile(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for ReplayFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A pawn's moving state for the replay fixture: a position, a facing and a velocity,
/// quantised as a game would: 19 bytes.
#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Debug,
    PartialEq,
)]
#[replicated(stream = snapshot, condition = All)]
pub struct Motion {
    #[net(range = -2048.0..=2048.0, precision = 0.01)]
    pub x: f32,
    #[net(range = -2048.0..=2048.0, precision = 0.01)]
    pub y: f32,
    #[net(range = -2048.0..=2048.0, precision = 0.01)]
    pub z: f32,
    #[net(range = -3.1416..=3.1416, bits = 12)]
    pub yaw: f32,
    #[net(range = -1.5708..=1.5708, bits = 12)]
    pub pitch: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    pub vx: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    pub vy: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    pub vz: f32,
}
impl euc_ecs::Component for Motion {}

// The append budget rests on a pawn's state writing its deltas from bits (TRAN-22).
euc_transport::assert_delta_bits!(Motion);

/// How many of a registry's components write their deltas from bits, for a bench's output.
fn fast_deltas(registry: &euc_replication::ReplicationRegistry) -> String {
    let all = registry.components().len();
    let fast = registry.components().filter(|c| c.delta_bits).count();
    format!("{fast} of {all} registered components write deltas from bits")
}

/// REPL-09's fixture at the spec's 150-player scale: 150 pawns whose `Motion` and `Pose`
/// change every tick, and 200 other entities, half of them moving each tick; recorded with a
/// keyframe every 10 s. With `heavy`, every pawn also carries a `Bulk0`, two of whose
/// fields change every tick (reported, not gated: a file nearly twice the size the spec
/// assumes). No client is
/// connected, so a tick's send is the gather, and the recorder's tick is timed alone through
/// `bench_record_tick`. Returns the seconds each tick's append took, which ticks were
/// keyframes, the file and its manifest.
fn replay_fixture(
    ticks: u64,
    heavy: bool,
) -> (
    Vec<f64>,
    Vec<bool>,
    Vec<u8>,
    euc_replication::ReplayManifest,
    std::sync::Arc<euc_replication::ReplicationRegistry>,
) {
    use euc_replication::{ReplayDesc, WhenBehind};
    let mut b = builder();
    b.register::<Motion>().unwrap();
    let mut s = Session::with_builder(0, |_| None, &b);
    let motion = |rng: &mut Rng| Motion {
        x: rng.unit() * 2000.0,
        y: rng.unit() * 2000.0,
        z: rng.unit() * 50.0,
        yaw: rng.unit() * 3.0,
        pitch: rng.unit(),
        vx: rng.unit() * 10.0,
        vy: rng.unit() * 10.0,
        vz: rng.unit(),
    };
    let mut rng = Rng(23);
    let pawns: Vec<Entity> = (0..150)
        .map(|k| {
            let e = s.spawn();
            let w = &mut s.server.world;
            w.insert(e, motion(&mut rng)).unwrap();
            w.insert(e, Pose { lean: 0.0 }).unwrap();
            if heavy {
                w.insert(e, Bulk0::filled(k)).unwrap();
            }
            e
        })
        .collect();
    let others: Vec<Entity> = (0..200)
        .map(|k| {
            let e = s.spawn();
            let p = Position {
                x: 0.0,
                y: k as f32,
            };
            s.server.world.insert(e, p).unwrap();
            e
        })
        .collect();
    let file = ReplayFile::default();
    // `WhenBehind::Stop`, a live server's mode: the tick never waits for the writer thread, so
    // no measured tick holds a wait. A writer that fell behind would stop the recording, which
    // the check after the loop would fail on.
    let mut d = ReplayDesc::new(9);
    d.when_behind = WhenBehind::Stop;
    s.server
        .core
        .start_replay(d, Box::new(file.clone()))
        .unwrap();
    s.server.core.bench_hold_replay(true);
    let mut took = Vec::new();
    let mut keyframes = Vec::new();
    for t in 0..ticks {
        // Before the tick, outside the timed region, the writer thread catches up: a live server
        // at 60 Hz gives it most of each 16.7 ms, and a fixture that ran its ticks back to back
        // would pass or fail by how the machine scheduled the writer (batch 15 ruling A4 H2).
        // The wait never sits inside a measured tick, and `Stop` and the check after the loop
        // stay: a writer that fails or a message dropped still fails the fixture.
        writer_caught_up(&s);
        for (k, &e) in pawns.iter().enumerate() {
            // A pawn moves a little each tick, as one does.
            let mut m = s.server.world.get::<Motion>(e).cloned().unwrap();
            m.x = (m.x + m.vx / 60.0).clamp(-2000.0, 2000.0);
            m.y = (m.y + m.vy / 60.0).clamp(-2000.0, 2000.0);
            m.yaw = (m.yaw + rng.unit() * 0.05).clamp(-3.0, 3.0);
            m.pitch = (m.pitch + rng.unit() * 0.02).clamp(-1.5, 1.5);
            m.vx = (m.vx + rng.unit() * 0.5).clamp(-60.0, 60.0);
            m.vy = (m.vy + rng.unit() * 0.5).clamp(-60.0, 60.0);
            let w = &mut s.server.world;
            w.insert(e, m).unwrap();
            w.insert(e, Pose { lean: rng.unit() }).unwrap();
            if heavy {
                let mut bulk = Bulk0::filled(k as i64);
                bulk.a = t as i64;
                bulk.h = rng.next_u64() as i64;
                w.insert(e, bulk).unwrap();
            }
        }
        for _ in 0..100 {
            let e = others[rng.below(others.len() as u64) as usize];
            let (x, y) = (rng.unit() * 500.0, rng.unit() * 500.0);
            s.server.world.insert(e, Position { x, y }).unwrap();
        }
        s.step();
        if t == 120 {
            // The instruction report counts the ticks the bench times, past the warm-up (VER-16).
            euc_verify_harness::bench::count_from_here();
        }
        let started = Instant::now();
        euc_verify_harness::bench::counted(|| s.server.core.bench_record_tick(&s.server.world));
        took.push(started.elapsed().as_secs_f64());
        keyframes.push(t.is_multiple_of(600));
    }
    euc_verify_harness::bench::stop_counting();
    let status = s.server.core.replay_status().unwrap();
    assert!(
        status.recording && status.dropped_messages == 0,
        "{status:?}"
    );
    let manifest = s.server.core.finish_replay().unwrap().unwrap();
    assert_eq!(manifest.ticks, ticks);
    let bytes = file.0.lock().unwrap().clone();
    (took, keyframes, bytes, manifest, s.server.registry)
}

/// Waits, yielding, until the replay writer has nothing pending or the recording stopped. The
/// deadline only guards a hang; nothing is asserted about the time.
fn writer_caught_up(s: &Session) {
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let status = s.server.core.replay_status().unwrap();
        if status.pending == 0 || !status.recording {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the replay writer never caught up: {status:?}"
        );
        std::thread::yield_now();
    }
}

/// TRAN-22: the bench fixture records the same file with every delta written by value as it
/// does from bits, and its pawn components take the bitwise path.
#[test]
fn bench_replay_fixture_is_the_same_by_value() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (_, _, bits, manifest, registry) = replay_fixture(700, false);
    for name in ["Motion", "Pose", "Position"] {
        assert!(
            registry
                .components()
                .any(|c| c.delta_bits && c.name.ends_with(name)),
            "{name} has no bitwise delta"
        );
    }
    euc_replication::value_deltas::force(true);
    let (_, _, value, by_value, _) = replay_fixture(700, false);
    euc_replication::value_deltas::force(false);
    assert_eq!(manifest.raw_bytes, by_value.raw_bytes);
    assert!(
        bits == value,
        "the two delta paths recorded different files"
    );
}

#[test]
fn bench_replay_fixture_smoke() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let (took, keyframes, bytes, manifest, _) = replay_fixture(700, false);
    assert_eq!(took.len(), 700);
    assert_eq!(keyframes.iter().filter(|k| **k).count(), 2);
    assert_eq!(manifest.chunks, 2);
    assert_eq!(manifest.bytes, bytes.len() as u64);
    // Every entity is in each keyframe, and the pawns' state in every tick: a `Motion` is 19
    // bytes whole, and at least 8 as a delta.
    assert!(manifest.keyframe_raw_bytes > 2 * 150 * 19);
    assert!(manifest.raw_bytes > 700 * 150 * 8);
    let (.., heavy, _) = replay_fixture(700, true);
    assert!(heavy.keyframe_raw_bytes > manifest.keyframe_raw_bytes + 2 * 150 * 8);
}

/// The module spec's row "Replay log write cost on server": the recorder's time on the tick
/// thread per tick at 150-player scale, keyframes included (REPL-09, C12). Each sample is the
/// mean of 60 ticks. The target (0.1 ms) is held by the mean over the session and the hard
/// limit (0.3 ms) by every tick, the keyframe ticks among them; compression and IO are on the
/// writer thread and reported apart, with the file's size.
#[test]
#[ignore = "a benchmark"]
fn bench_replay_append() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    run_replay_append("bench_replay_append", false);
}

/// Reported, not gated: the same with a `Bulk0` on every pawn, two of whose fields change every
/// tick, which makes a file nearly twice the size the spec assumes.
#[test]
#[ignore = "a benchmark"]
fn bench_replay_append_heavy() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    run_replay_append("bench_replay_append_heavy", true);
}

fn run_replay_append(name: &str, heavy: bool) {
    println!("{name}: {}", euc_verify_harness::bench::host_header());
    let steal = euc_verify_harness::bench::StealMeter::start();
    let samples_wanted = euc_verify_harness::bench::sample_count();
    let ticks = (samples_wanted as u64 * 60).max(1800) + 120;
    let (took, keyframes, bytes, manifest, registry) = replay_fixture(ticks, heavy);
    println!("{name}: {}", fast_deltas(&registry));
    // The first two seconds warm the buffers; the first keyframe is in them, so the keyframe
    // ticks measured are the later ones.
    let (took, keyframes) = (&took[120..], &keyframes[120..]);
    // The session is the same every run, so what one tick costs is the least it took over
    // three runs: a tick the machine's scheduler interrupted reads slow in one run only. The
    // mean and the samples are the first run's, as measured.
    let mut least = took.to_vec();
    // Each run's worst tick and which of its ticks were over the hard limit, as measured, by
    // session tick (VER-17): a tick over in every run is the code's, one over in one run only
    // is the host's.
    let over = |run: &[f64]| {
        let worst = run.iter().copied().fold(0.0, f64::max);
        let ticks: Vec<usize> = (0..run.len()).filter(|&i| run[i] > 0.0003).collect();
        format!(
            "{:.3} ms ({} over 0.3 ms{})",
            worst * 1e3,
            ticks.len(),
            over_ticks(&ticks, 120)
        )
    };
    let mut runs = vec![over(took)];
    for _ in 0..2 {
        let (again, ..) = replay_fixture(ticks, heavy);
        runs.push(over(&again[120..]));
        for (l, a) in least.iter_mut().zip(&again[120..]) {
            *l = l.min(*a);
        }
    }
    euc_verify_harness::bench::record_counted(
        &format!("{}::{name}", env!("CARGO_PKG_NAME")),
        "tick",
    );
    let worst_least = least.iter().copied().fold(0.0, f64::max);
    println!("{name}: {} over the three runs", steal.report());
    // Reported: the mean with each tick at its least over the three runs, which leaves out
    // what the machine's scheduler added. The gate is on the first run's mean, as measured.
    let mean_least = least.iter().sum::<f64>() / least.len() as f64;
    let samples: Vec<f64> = took
        .as_chunks::<60>()
        .0
        .iter()
        .take(samples_wanted)
        .map(|c| c.iter().sum::<f64>() / 60.0)
        .collect();
    let mean = took.iter().sum::<f64>() / took.len() as f64;
    let keys: Vec<String> = took
        .iter()
        .zip(keyframes)
        .filter(|(_, k)| **k)
        .map(|(t, _)| format!("{:.3}", t * 1e3))
        .collect();
    // What the writer thread does, timed here: the same records cut and compressed the same
    // way.
    let mut reader = euc_replication::ReplayReader::open(
        euc_replication::ReplaySource::Bytes(bytes.clone().into()),
        &registry,
    )
    .unwrap();
    // The ticks timed as keyframes are the file's.
    let first = reader.first_tick().unwrap();
    let at: Vec<u64> = reader.keyframes().map(|k| k - first).collect();
    let flagged: Vec<u64> = (0..ticks).filter(|t| t.is_multiple_of(600)).collect();
    assert_eq!(at, flagged);
    let records = reader.records(1 << 30).unwrap();
    let started = Instant::now();
    let mut out = Vec::new();
    for block in records.chunks(euc_replication::BLOCK_BYTES) {
        out.clear();
        euc_compress::compress_zstd(block, 3, None, &mut out).unwrap();
    }
    let compress = started.elapsed().as_secs_f64();
    let seconds = ticks as f64 / 60.0;
    let per_player_minute = |n: u64| n as f64 / 1024.0 / 150.0 / (seconds / 60.0);
    println!(
        "{name}: mean {:.4} ms a tick ({:.4} ms with each tick at its least of three runs); \
         worst tick {:.3} ms (least of three runs; each run's \
         worst: {}); keyframe ticks {} ms; writer thread {:.2} ms of compression a second of session; file {:.1} KB/s, \
         {:.1} KB a player-minute ({:.1} raw), keyframes {:.1}% of the raw records",
        mean * 1e3,
        mean_least * 1e3,
        worst_least * 1e3,
        runs.join(", "),
        keys.join(", "),
        compress * 1e3 / seconds,
        manifest.bytes as f64 / 1024.0 / seconds,
        per_player_minute(manifest.bytes),
        per_player_minute(manifest.raw_bytes),
        100.0 * manifest.keyframe_raw_bytes as f64 / manifest.raw_bytes as f64,
    );
    euc_verify_harness::bench::record(
        &format!("{}::{name}", env!("CARGO_PKG_NAME")),
        "s",
        &samples,
    );
    // The session's worst tick, judged by `gate.perf` against the hard limit (rule 11; batch 15
    // ruling A4 H1, A-P1): one sample, so the gate's median is that tick. Each tick is taken at
    // its least over the three runs, so a tick the scheduler interrupted in one run does not
    // count. It is the worst tick printed above.
    let worst = [worst_least];
    euc_verify_harness::bench::record(
        &format!("{}::{name}_worst", env!("CARGO_PKG_NAME")),
        "s",
        &worst,
    );
}

/// The ticks over a hard limit, as `: ticks 130, 731` (indices into the measured ticks plus
/// `skipped`, the warm-up left out), at most 32 of them and then how many more; empty when
/// there are none.
fn over_ticks(ticks: &[usize], skipped: usize) -> String {
    const SHOWN: usize = 32;
    if ticks.is_empty() {
        return String::new();
    }
    let listed: Vec<String> = ticks
        .iter()
        .take(SHOWN)
        .map(|t| (t + skipped).to_string())
        .collect();
    let more = ticks.len().saturating_sub(SHOWN);
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!(": ticks {}{tail}", listed.join(", "))
}

#[test]
fn over_ticks_lists_session_ticks() {
    assert_eq!(over_ticks(&[], 120), "");
    assert_eq!(over_ticks(&[10, 611], 120), ": ticks 130, 731");
    let many: Vec<usize> = (0..40).collect();
    assert!(over_ticks(&many, 0).ends_with("31 and 8 more"));
}

/// Reported for REPL-09's Built note: the file a recording of the 16-client soak scene makes
/// (2,000 entities, 200 changes a tick, 16 clients connected), by player-minute.
#[test]
#[ignore = "a measurement"]
fn measure_replay_16x60() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    use euc_replication::{ReplayDesc, WhenBehind};
    let (mut s, entities) = fixture(16, 2000);
    let file = ReplayFile::default();
    let mut d = ReplayDesc::new(9);
    d.when_behind = WhenBehind::Wait;
    s.server
        .core
        .start_replay(d, Box::new(file.clone()))
        .unwrap();
    let mut rng = Rng(11);
    let ticks = 3600u64;
    for _ in 0..ticks {
        churn(&mut s, &entities, &mut rng, 200);
        s.step();
    }
    let manifest = s.server.core.finish_replay().unwrap().unwrap();
    assert_eq!(manifest.ticks, ticks);
    let minutes = ticks as f64 / 3600.0;
    let per = |n: u64| n as f64 / 1024.0 / 16.0 / minutes;
    println!(
        "measure_replay_16x60: {:.1} KB a player-minute ({:.1} raw), {:.1} KB/s; at 150 \
         players and the same changes a player, 30 minutes is {:.0} MB",
        per(manifest.bytes),
        per(manifest.raw_bytes),
        manifest.bytes as f64 / 1024.0 / (minutes * 60.0),
        per(manifest.bytes) * 150.0 * 30.0 / 1024.0,
    );
}
