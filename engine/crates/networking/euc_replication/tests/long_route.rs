//! TRAN-21 at session level: a client 150 ms each way (σ 8 ms, 2% loss) joins and holds every
//! entity, in both modes. Before TRAN-21 such a link never had a packet acked once its round
//! trip with ack delay passed 266 ms, so the server never counted its `Hello` acked and sent it
//! no snapshot state.

mod common;

use common::*;
use euc_replication::SendMode;
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

fn link(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 150.0,
            jitter: JitterModel::Normal { sigma_ms: 8.0 },
            loss: LossModel::Random { p: 0.02 },
            ..LinkModel::default()
        },
        seed,
    )
}

fn joins_and_holds(mode: SendMode) {
    let mut s = Session::new(0);
    s.set_mode(mode);
    let mut es = Vec::new();
    for i in 0..200 {
        let e = s.spawn();
        insert_bulk(&mut s.server.world, e, 2, i);
        s.server.world.insert(e, Label(i as u32)).unwrap();
        es.push(e);
    }
    s.run(5);
    s.record = true;
    let joiner = s.add_client_with(Some(link(3)), &builder());
    let snapshot = s.channels.snapshot.0;
    // The first snapshot goes only once the server's `Hello` is acked.
    let mut connected_at = None;
    let mut first_snapshot = None;
    let mut tick = 0i64;
    // Ten entities change a tick, so the link carries traffic both ways, as a game's does.
    let mut step = |s: &mut Session| {
        tick += 1;
        for k in 0..10 {
            let e = es[((tick * 10 + k) % 200) as usize];
            insert_bulk(&mut s.server.world, e, 2, tick * 1_000 + k);
        }
        s.step();
    };
    for t in 0..600u64 {
        step(&mut s);
        if connected_at.is_none() && s.server_conn(joiner).is_some() {
            connected_at = Some(t);
        }
        if first_snapshot.is_none()
            && s.clients[joiner]
                .received
                .last()
                .is_some_and(|r| r.iter().any(|(c, _)| *c == snapshot))
        {
            first_snapshot = Some(t);
        }
    }
    let (c, f) = (
        connected_at.expect("connected"),
        first_snapshot.expect("a snapshot: the `Hello` was acked"),
    );
    assert!(
        f - c <= 120,
        "{mode:?}: first snapshot {} ticks after connecting",
        f - c
    );
    // Warm-up: 3 s after connecting, once the join's first full states have settled.
    let conn = s.server_conn(joiner).unwrap();
    for _ in 0..180 {
        step(&mut s);
    }
    let warm = s.server.endpoint.connection(conn).unwrap().stats().clone();
    for _ in 0..600 {
        step(&mut s);
    }
    s.run(60);
    s.check(joiner).unwrap();
    s.check_complete().unwrap();
    let stats = s.server.endpoint.connection(conn).unwrap().stats().clone();
    println!(
        "{mode:?}: first snapshot {} ticks after connecting; srtt {:.1} ms, loss {:.3}, \
         spurious {} then {} of {} packets",
        f - c,
        stats.srtt_ms,
        stats.loss_ratio,
        warm.spurious_losses,
        stats.spurious_losses,
        stats.packets_sent
    );
    // At 2% loss two lost acks in a row now and then hold an ack past the loss limit: such a
    // verdict is false, and taken back. Under 0.1% of packets after warm-up.
    let spurious = stats.spurious_losses - warm.spurious_losses;
    let sent = stats.packets_sent - warm.packets_sent;
    assert!(
        spurious * 1_000 <= sent,
        "{mode:?}: {spurious} false losses in {sent} packets after warm-up"
    );
    assert!(
        (stats.srtt_ms - 300.0).abs() <= 30.0,
        "{mode:?}: srtt {} ms",
        stats.srtt_ms
    );
}

#[test]
fn a_client_150_ms_away_joins_and_holds_everything() {
    joins_and_holds(SendMode::Delta);
}

#[test]
fn a_client_150_ms_away_joins_and_holds_everything_full_state() {
    joins_and_holds(SendMode::FullState);
}
