//! REPL-10's gate: a 16th client joins 15 settled ones and 2,000 entities with steady churn.
//! Its catch-up stays within its budget and a stated bound, and the other 15 receive exactly
//! what they would without it.

mod common;

use common::*;
use euc_ecs::Entity;
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

const ENTITIES: usize = 2_000;
const SETTLED: usize = 15;
const JOIN_AT: u64 = 120;
const TICKS: u64 = 900;
/// `repl.budget_kbps_avg` and `_peak`'s defaults (64 and 128 KB a second), in bytes a second.
const AVG_BYTES: u64 = 64 * 1024;
const PEAK_BYTES: u64 = 128 * 1024;

fn link(seed: u64, loss: f32) -> NetConditioner {
    let model = LinkModel {
        latency_ms: 50.0,
        jitter: if loss > 0.0 {
            JitterModel::Normal { sigma_ms: 15.0 }
        } else {
            JitterModel::None
        },
        loss: LossModel::Random { p: loss },
        ..LinkModel::default()
    };
    NetConditioner::symmetric(model, seed)
}

/// What one client received, tick by tick: each message's channel and bytes.
type Received = Vec<Vec<(u8, Vec<u8>)>>;

struct Run {
    /// What each settled client received.
    received: Vec<Received>,
    /// The server's budget bytes each tick, over every client.
    budget_bytes: Vec<u64>,
    join_ticks: Option<u64>,
    status: Option<euc_replication::JoinStatus>,
    overdrafts: u32,
    wire_bytes: u64,
    /// Transport's payload bytes on `blob` to the joiner, resends included, and its resent
    /// fragments.
    blob_bytes: u64,
    blob_resends: u64,
    /// Each settled client's stats when the churn stops.
    stats: Vec<euc_replication::ClientReplicationStats>,
}

/// The scene with or without the joiner: 2,000 entities, 200 position changes a tick and a
/// birth every half second, all seeded.
fn run(joiner: bool, loss: f32) -> Run {
    run_with(joiner, loss, false)
}

fn run_with(joiner: bool, loss: f32, despawns: bool) -> Run {
    let mut s = Session::with(SETTLED, |i| Some(link(i as u64 + 1, loss)), |_| {});
    s.connect_all();
    let mut es: Vec<Entity> = Vec::new();
    for i in 0..ENTITIES {
        let e = s.spawn();
        let x = (i % 100) as f32;
        s.server
            .world
            .insert(
                e,
                Position {
                    x,
                    y: (i / 100) as f32,
                },
            )
            .unwrap();
        s.server.world.insert(e, Label(i as u32)).unwrap();
        es.push(e);
    }
    s.run(60);
    s.record = true;
    for c in &mut s.clients {
        c.received.clear();
    }
    let mut rng = Rng(7);
    let mut budget_bytes = Vec::new();
    let mut join = None;
    let (mut join_ticks, mut overdrafts) = (None, 0);
    for t in 0..TICKS {
        if joiner && t == JOIN_AT {
            join = Some(s.add_client_with(Some(link(99, loss)), &builder()));
        }
        for _ in 0..200 {
            let e = es[rng.below(es.len() as u64) as usize];
            let x = rng.unit() * 100.0;
            s.server.world.insert(e, Position { x, y: 0.0 }).unwrap();
        }
        if despawns && t % 10 == 5 {
            let e = es.swap_remove(rng.below(es.len() as u64) as usize);
            s.server.world.despawn(e).unwrap();
        }
        if t % 30 == 0 {
            let e = s.spawn();
            s.server
                .world
                .insert(e, Position { x: 1.0, y: 1.0 })
                .unwrap();
            es.push(e);
        }
        s.step();
        budget_bytes.push(s.last_send.budget_bytes);
        overdrafts += s.last_send.join_overdrafts;
        if let Some(j) = join {
            if let Err(e) = &s.clients[j].last {
                panic!("the joiner refused a message at tick {t}: {e}");
            }
            let (queued, flying) = s
                .server_conn(j)
                .map(|c| s.server.core.join_states(c))
                .unwrap_or_default();
            assert!(
                queued.iter().all(|n| flying.binary_search(n).is_err()),
                "an entity both queued and in flight at tick {t}"
            );
            // Under churn the client is always a little behind; the join is done when every
            // batch has arrived (the end state is checked after the churn stops).
            if join_ticks.is_none() && s.clients[j].core.catching_up().is_none() {
                join_ticks = Some(t - JOIN_AT);
            }
        }
    }
    let stats = (0..SETTLED)
        .map(|i| {
            s.server
                .core
                .client_stats(s.server_conn(i).unwrap())
                .unwrap()
        })
        .collect();
    s.run(60);
    let status = join.and_then(|j| s.server_conn(j).and_then(|c| s.server.core.join_status(c)));
    let conn = join
        .and_then(|j| s.server_conn(j))
        .and_then(|c| s.server.endpoint.connection(c));
    let wire_bytes = conn.map_or(0, |c| {
        c.stats().per_channel.iter().map(|ch| ch.bytes_sent).sum()
    });
    let blob = s.channels.blob.0 as usize;
    let (blob_bytes, blob_resends) = conn.map_or((0, 0), |c| {
        let ch = &c.stats().per_channel[blob];
        (ch.bytes_sent, ch.resends)
    });
    if let Some(j) = join {
        s.check(j).unwrap();
    }
    s.check_complete().unwrap();
    Run {
        received: s.clients[..SETTLED]
            .iter()
            .map(|c| c.received.clone())
            .collect(),
        budget_bytes,
        join_ticks,
        status,
        overdrafts,
        wire_bytes,
        blob_bytes,
        blob_resends,
        stats,
    }
}

#[test]
fn a_16th_client_joins_within_its_budget_and_the_bound() {
    let with = run(true, 0.0);
    let without = run(false, 0.0);
    // The other 15: exactly what they would have had.
    for i in 0..SETTLED {
        assert!(
            with.received[i] == without.received[i],
            "client {i} received something else because of the join"
        );
    }
    // The joiner's put bytes each tick: the session's budget bytes less the others', which
    // are the same in both runs.
    let joiner: Vec<u64> = with
        .budget_bytes
        .iter()
        .zip(&without.budget_bytes)
        .map(|(a, b)| a - b)
        .collect();
    let worst = joiner
        .windows(60)
        .map(|w| w.iter().sum::<u64>())
        .max()
        .unwrap();
    let status = with.status.unwrap();
    let ticks = with
        .join_ticks
        .unwrap_or_else(|| panic!("the join did not complete: {status:?}"));
    // The bound: the catch-up's bits over 3/4 of the per-tick refill, two round trips (the
    // `Hello` ack and the last batch's ack, 6 ticks each at 50 ms each way), and 60 ticks of
    // slack for the connection and the first walk.
    let refill_bits = AVG_BYTES * 8 / 60;
    let bound = (status.bytes * 8).div_ceil(refill_bits * 3 / 4) + 2 * 6 + 60;
    println!(
        "join: {ticks} ticks ({:.2} s), bound {bound}; {} batches, {} entries, {} bytes \
         (transport sent {} to the joiner, resends included); worst second {worst} B \
         (peak {PEAK_BYTES}, avg {AVG_BYTES}); overdrafts {}",
        ticks as f32 / 60.0,
        status.batches,
        status.entries,
        status.bytes,
        with.wire_bytes,
        with.overdrafts
    );
    // What the joiner was put besides its batches from the join's start to a round trip after
    // its end: the first full snapshot of each entity, with the churn's deltas after it.
    let window = JOIN_AT as usize..(JOIN_AT + ticks + 12) as usize;
    let put: u64 = joiner[window].iter().sum();
    println!(
        "joiner put {put} B over the join and a round trip: batches {}, snapshots and the rest {}",
        status.bytes,
        put - status.bytes
    );
    assert_eq!(
        with.overdrafts, 0,
        "the fixture's entries are smaller than the share"
    );
    assert!(worst <= PEAK_BYTES, "{worst} bytes in one second");
    assert!(ticks <= bound, "{ticks} ticks, bound {bound}");
    assert!(status.entries as usize >= ENTITIES);
}

#[test]
fn a_join_under_loss_and_reordering_completes() {
    // 5% loss and jitter that reorders: it completes, and no message about an entity the
    // joiner does not hold ever reaches it (the run fails on any refused message).
    let with = run(true, 0.05);
    let ticks = with
        .join_ticks
        .unwrap_or_else(|| panic!("the join did not complete: {:?}", with.status));
    let status = with.status.unwrap();
    println!(
        "join under 5% loss: {ticks} ticks, {status:?}, transport sent {} B; on blob {} B for \
         {} B of batches, {} fragments resent",
        with.wire_bytes, with.blob_bytes, status.bytes, with.blob_resends
    );
}

#[test]
fn with_despawns_the_others_are_no_worse_for_the_join() {
    // Despawns while batches are in flight may number later entities differently (an
    // in-flight index is held), so the bytes need not be identical: each settled client's
    // bytes a second, budget saturation and staleness are no worse than without the joiner.
    let with = run_with(true, 0.0, true);
    let without = run_with(false, 0.0, true);
    assert!(with.join_ticks.is_some(), "{:?}", with.status);
    for (i, (a, b)) in with.stats.iter().zip(&without.stats).enumerate() {
        println!(
            "client {i}: {} / {} B/s, saturation {:.3} / {:.3}, staleness {:.1} / {:.1} ms",
            a.bytes_per_s,
            b.bytes_per_s,
            a.budget_saturation,
            b.budget_saturation,
            a.mean_staleness_ms,
            b.mean_staleness_ms
        );
        assert!(a.bytes_per_s <= b.bytes_per_s, "client {i}");
        assert!(a.budget_saturation <= b.budget_saturation, "client {i}");
        assert!(a.mean_staleness_ms <= b.mean_staleness_ms, "client {i}");
    }
}
