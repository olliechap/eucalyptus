//! A steady send allocates nothing (REPL-04). Its own test binary without libtest's harness, so
//! nothing else allocates on another thread while the counting allocator counts.

mod common;

use common::*;
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// `Session::step`, counting the allocations of the server's `send` alone.
fn step_counting(s: &mut Session) -> u64 {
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
    for c in &mut s.clients {
        c.endpoint.poll(now, &mut c.events).unwrap();
        c.last = c.core.receive(&mut c.world, &mut c.endpoint, &c.events);
    }
    used
}

fn main() {
    steady_send_allocates_nothing();
    println!("steady_send_allocates_nothing ... ok");
}

fn steady_send_allocates_nothing() {
    let mut s = Session::new(4);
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
    let mut rng = Rng(17);
    let mut tick = |s: &mut Session| {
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
    let mut sent = 0;
    for _ in 0..200 {
        total += tick(&mut s);
        sent += s.last_send.deltas;
    }
    assert!(sent > 1000, "{sent}");
    assert_eq!(total, 0, "allocations in 200 steady sends");
    s.check_all().unwrap();
}
