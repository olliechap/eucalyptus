//! A client that joins a populated world (REPL-10): its catch-up goes as `SpawnBatch`es on
//! `blob` under a share of its budget, each entity counts as spawned once its batch is acked,
//! and a batch never acked ends the join.

mod common;

use common::raw::*;
use common::*;
use euc_ecs::Entity;
use euc_replication::faults::{self, FaultKind, SendFault};
use euc_replication::{NetEntity, ReplicationError, SendMode};
use euc_transport::{DisconnectReason, LinkModel, NetConditioner};

fn link(latency_ms: f32, max_datagram: Option<u16>) -> NetConditioner {
    NetConditioner {
        upstream: LinkModel {
            latency_ms,
            ..LinkModel::default()
        },
        downstream: LinkModel {
            latency_ms,
            max_datagram,
            ..LinkModel::default()
        },
        seed: 1,
    }
}

/// A session with one connected client and `n` replicated entities.
fn populated(n: usize) -> (Session, Vec<Entity>) {
    let mut s = Session::new(1);
    s.connect_all();
    let mut es = Vec::new();
    for i in 0..n {
        let e = s.spawn();
        insert_bulk(&mut s.server.world, e, 2, i as i64);
        s.server.world.insert(e, Label(i as u32)).unwrap();
        es.push(e);
    }
    settle(&mut s, 600);
    (s, es)
}

/// The clients already there take most of a mass spawn as a mass enter (REPL-31): steps until
/// every one has it all, so a test's joiner is the only join running.
fn settle(s: &mut Session, limit: u64) {
    for _ in 0..limit {
        s.step();
        let settled = (0..s.clients.len()).all(|i| {
            let st = s
                .server
                .core
                .join_status(s.server_conn(i).unwrap())
                .unwrap();
            st.queued + st.in_flight + st.parked == 0 && s.check(i).is_ok()
        });
        if settled {
            break;
        }
    }
    s.run(5);
}

/// Steps until client `i`'s join is done and it holds what the server says, or `limit` ticks.
fn until_joined(s: &mut Session, i: usize, limit: u64) -> u64 {
    for t in 0..limit {
        s.step();
        if s.clients[i].core.catching_up().is_none() && s.check(i).is_ok() {
            return t;
        }
    }
    panic!(
        "client {i} did not finish its join in {limit} ticks: {:?}",
        s.server_conn(i).and_then(|c| s.server.core.join_status(c))
    );
}

#[test]
fn a_join_goes_in_batches_on_blob_and_completes() {
    let (mut s, _) = populated(700);
    let before = s
        .server
        .core
        .join_status(s.server_conn(0).unwrap())
        .unwrap()
        .entries;
    let joiner = s.add_client();
    let (mut batches, mut entries, mut overdrafts) = (0, 0, 0);
    for _ in 0..600 {
        s.step();
        batches += s.last_send.join_batches;
        entries += s.last_send.join_entries;
        overdrafts += s.last_send.join_overdrafts;
        if s.clients[joiner].core.catching_up().is_none() && s.check_all().is_ok() {
            break;
        }
    }
    s.check_complete().unwrap();
    assert_eq!(s.clients[joiner].core.map().len(), 700);
    assert_eq!(entries, 700, "every entity once, in a batch");
    // The client has every batch; the server hears the last ack a moment later.
    s.run(10);
    assert!(batches > 1, "cut into datagram-sized batches: {batches}");
    assert_eq!(overdrafts, 0);
    let status = s
        .server
        .core
        .join_status(s.server_conn(joiner).unwrap())
        .unwrap();
    assert_eq!((status.queued, status.in_flight, status.parked), (0, 0, 0));
    assert!(status.done_tick.is_some(), "{status:?}");
    // The client that was there before the join got no batch of it (its own batches were
    // the mass enter of the 700, before).
    assert_eq!(
        s.server
            .core
            .join_status(s.server_conn(0).unwrap())
            .unwrap()
            .entries,
        before
    );
}

#[test]
fn the_first_batch_waits_for_the_hello_ack() {
    // 100 ms each way: the `Hello` reaches the client at about 6 ticks, its ack the server at
    // about 12, so a batch arrives no sooner than about 18 ticks after the connection.
    let (mut s, _) = populated(50);
    s.record = true;
    let joiner = s.add_client_with(Some(link(100.0, None)), &builder());
    until_joined(&mut s, joiner, 600);
    let blob = s.channels.blob.0;
    let events = s.channels.events.0;
    let received = &s.clients[joiner].received;
    let first = |ch: u8| {
        received
            .iter()
            .position(|r| r.iter().any(|(c, _)| *c == ch))
    };
    let hello = first(events).expect("the `Hello`");
    let batch = first(blob).expect("a batch");
    // A round trip at 60 Hz is 12 ticks.
    assert!(
        batch >= hello + 11,
        "hello at {hello}, first batch at {batch}"
    );
}

#[test]
fn a_batch_never_acked_ends_the_join() {
    let (mut s, _) = populated(200);
    // Once the transport is connected, datagrams over 200 bytes never reach the joiner: the
    // `Hello` does, every batch is lost.
    let joiner = s.add_client_with(Some(link(20.0, None)), &builder());
    while s.server_conn(joiner).is_none() {
        s.step();
    }
    s.clients[joiner]
        .endpoint
        .set_conditioner(&link(20.0, Some(200)));
    let mut ended = None;
    for t in 0..1200 {
        s.step();
        if s.last_send.join_timeouts > 0 {
            ended = Some(t);
            break;
        }
    }
    let t = ended.unwrap_or_else(|| {
        panic!(
            "the join did not time out: {:?}, connected {}",
            s.server_conn(joiner)
                .and_then(|c| s.server.core.join_status(c)),
            s.clients[joiner].core.server_tick().is_some()
        )
    });
    // `JOIN_ACK_TIMEOUT_S` is 10 s: 600 ticks after the first batch, plus the handshake.
    assert!((600..700).contains(&t), "ended at tick {t}");
    assert_eq!(s.server.core.join_timeouts(), 1);
    s.run(10);
    assert!(s.server_conn(joiner).is_none());
    assert_eq!(s.server.core.clients().count(), 1, "its state is freed");
    s.check(0).unwrap();
}

#[test]
fn an_owned_entity_goes_in_the_first_batch() {
    let (mut s, es) = populated(700);
    // 100 ms each way: the joiner's `Hello`, and with it its first walk, comes about 6 ticks
    // after its connection, so the ownership below is settled before the walk orders it.
    let joiner = s.add_client_with(Some(link(100.0, None)), &builder());
    while s.server_conn(joiner).is_none() {
        s.step();
    }
    let owned = *es.last().unwrap();
    s.own(owned, joiner);
    s.step();
    assert_eq!(
        s.server
            .core
            .join_status(s.server_conn(joiner).unwrap())
            .map_or(0, |st| st.batches),
        0,
        "owned before the first walk"
    );
    let mut first = None;
    for t in 0..600 {
        s.step();
        if first.is_none() && s.proxy(joiner, owned).is_some() {
            first = Some((t, s.clients[joiner].core.map().len()));
        }
        if s.clients[joiner].core.catching_up().is_none() && s.check_all().is_ok() {
            break;
        }
    }
    let (_, held) = first.expect("the owned entity arrived");
    assert!(
        held < 100,
        "it came with the first entities, {held} held then"
    );
    s.check_complete().unwrap();
}

#[test]
fn a_second_joiner_during_the_first_and_a_disconnect_mid_join() {
    let (mut s, _) = populated(700);
    let a = s.add_client();
    s.run(20);
    let b = s.add_client();
    let c = s.add_client();
    s.run(10);
    assert!(s.clients[c].core.catching_up().is_some());
    // `c` leaves mid-join.
    let cl = &mut s.clients[c];
    let id = cl.endpoint.connections().next().unwrap().id();
    cl.endpoint.disconnect(id, DisconnectReason::Closed);
    for _ in 0..600 {
        s.step();
        let done = [a, b]
            .iter()
            .all(|&i| s.clients[i].core.catching_up().is_none());
        if done && s.check(a).is_ok() && s.check(b).is_ok() {
            break;
        }
    }
    s.check(a).unwrap();
    s.check(b).unwrap();
    assert_eq!(s.clients[a].core.map().len(), 700);
    assert_eq!(s.clients[b].core.map().len(), 700);
    assert!(s.server_conn(c).is_none());
}

#[test]
fn entities_born_during_the_join_arrive_as_steady_spawns() {
    let (mut s, _) = populated(700);
    let joiner = s.add_client();
    s.run(15);
    assert!(s.clients[joiner].core.catching_up().is_some());
    let born = s.spawn();
    s.server
        .world
        .insert(born, Position { x: 1.0, y: 2.0 })
        .unwrap();
    let mut seen = None;
    for t in 0..600 {
        s.step();
        if seen.is_none() && s.proxy(joiner, born).is_some() {
            seen = Some(t);
        }
        if s.clients[joiner].core.catching_up().is_none() && s.check_all().is_ok() {
            break;
        }
    }
    // An enter on `events`, not behind the 700 queued for catch-up.
    let t = seen.expect("the new entity arrived");
    assert!(t < 30, "visible after {t} ticks");
    s.check_complete().unwrap();
}

#[test]
fn full_state_mode_joins_too() {
    let mut s = Session::new(1);
    s.set_mode(SendMode::FullState);
    s.connect_all();
    for i in 0..300 {
        let e = s.spawn();
        insert_bulk(&mut s.server.world, e, 2, i);
    }
    let joiner = s.add_client();
    until_joined(&mut s, joiner, 600);
    s.check_complete().unwrap();
}

/// 1,536 bits on the event stream: an entry larger than a small budget's share.
#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Debug,
    PartialEq,
)]
#[replicated(stream = event)]
pub struct Big {
    pub a: i64,
    pub b: i64,
    pub c: i64,
    pub d: i64,
    pub e: i64,
    pub f: i64,
    pub g: i64,
    pub h: i64,
    pub i: i64,
    pub j: i64,
    pub k: i64,
    pub l: i64,
    pub m: i64,
    pub n: i64,
    pub o: i64,
    pub p: i64,
    pub q: i64,
    pub r: i64,
    pub s: i64,
    pub t: i64,
    pub u: i64,
    pub v: i64,
    pub w: i64,
    pub x: i64,
}
impl euc_ecs::Component for Big {}

impl Big {
    fn filled(v: i64) -> Self {
        Self {
            a: v,
            b: v,
            c: v,
            d: v,
            e: v,
            f: v,
            g: v,
            h: v,
            i: v,
            j: v,
            k: v,
            l: v,
            m: v,
            n: v,
            o: v,
            p: v,
            q: v,
            r: v,
            s: v,
            t: v,
            u: v,
            v,
            w: v,
            x: v,
        }
    }
}

/// One `SpawnBatch` entry: a `Spawn` body for `n` (class 0, no template, not owned, no
/// components) after its length in bits.
fn entry(w: &mut euc_transport::BitWriter<'_>, n: NetEntity) {
    // 32 + 16 + 1 + 1 + 8 (a varuint 0).
    w.write_varuint(58).unwrap();
    w.write_bits(u64::from(n.to_bits()), 32).unwrap();
    w.write_bits(0, 16).unwrap();
    w.write_bool(false).unwrap();
    w.write_bool(false).unwrap();
    w.write_varuint(0).unwrap();
}

/// A `SpawnBatch`: kind 9, tick, seq, remaining, count, then the entries.
fn batch(tick: u64, seq: u32, remaining: u32, count: u16, nets: &[NetEntity]) -> Vec<u8> {
    message(|w| {
        w.write_bits(9, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_bits(u64::from(seq), 32).unwrap();
        w.write_bits(u64::from(remaining), 32).unwrap();
        w.write_bits(u64::from(count), 16).unwrap();
        for &n in nets {
            entry(w, n);
        }
    })
}

fn refused(r: &Result<euc_replication::ApplyReport, ReplicationError>) -> bool {
    matches!(r, Err(ReplicationError::Protocol { .. }))
}

#[test]
fn a_hand_made_batch_is_applied_whole() {
    let mut raw = RawServer::ready();
    let m = (
        raw.channels.blob,
        batch(12, 0, 0, 2, &[net(1, 0), net(2, 0)]),
    );
    raw.step(&[m]).as_ref().unwrap();
    assert!(raw.proxy(net(1, 0)).is_some() && raw.proxy(net(2, 0)).is_some());
    assert_eq!(raw.client.core.catching_up(), None);
}

#[test]
fn batches_out_of_order_do_not_end_the_join_early() {
    let mut raw = RawServer::ready();
    // Batch 1 says nothing remains, but batch 0 has not arrived: still catching up.
    let one = (raw.channels.blob, batch(12, 1, 0, 1, &[net(2, 0)]));
    raw.step(&[one]).as_ref().unwrap();
    assert!(raw.client.core.catching_up().is_some());
    let zero = (raw.channels.blob, batch(11, 0, 1, 1, &[net(1, 0)]));
    raw.step(&[zero]).as_ref().unwrap();
    assert_eq!(raw.client.core.catching_up(), None);
}

#[test]
fn bad_batches_are_refused_and_apply_nothing() {
    fn blob(raw: &RawServer, m: Vec<u8>) -> (euc_transport::ChannelId, Vec<u8>) {
        (raw.channels.blob, m)
    }
    // Before the `Hello`.
    let mut raw = RawServer::new();
    let m = blob(&raw, batch(12, 0, 0, 1, &[net(1, 0)]));
    assert!(refused(raw.step(&[m])));
    assert!(raw.proxy(net(1, 0)).is_none());
    type Make = Box<dyn Fn(&RawServer) -> (euc_transport::ChannelId, Vec<u8>)>;
    let cases: Vec<(&str, Make)> = vec![
        (
            "on events",
            Box::new(|r| r.events(batch(12, 0, 0, 1, &[net(1, 0)]))),
        ),
        (
            "another kind on blob",
            Box::new(|r| blob(r, despawn(12, net(1, 0)))),
        ),
        (
            "an entity twice",
            Box::new(|r| blob(r, batch(12, 0, 0, 2, &[net(1, 0), net(1, 0)]))),
        ),
        (
            "a count past the bytes",
            Box::new(|r| blob(r, batch(12, 0, 0, 60_000, &[net(1, 0)]))),
        ),
        (
            "a count short of the entries",
            Box::new(|r| blob(r, batch(12, 0, 0, 1, &[net(1, 0), net(2, 0)]))),
        ),
        ("an empty message", Box::new(|r| blob(r, Vec::new()))),
    ];
    for (name, make) in cases {
        let mut raw = RawServer::ready();
        let m = make(&raw);
        assert!(refused(raw.step(&[m])), "{name}: {:?}", raw.client.last);
        assert!(raw.proxy(net(1, 0)).is_none(), "{name}: applied");
    }
    // An entity the client already holds, beside a new one: neither is applied.
    let mut raw = RawServer::ready();
    let held = raw.events(spawn(11, net(1, 0), |w| w.write_varuint(0).unwrap()));
    raw.step(&[held]).as_ref().unwrap();
    let m = blob(&raw, batch(12, 0, 0, 2, &[net(2, 0), net(1, 0)]));
    assert!(refused(raw.step(&[m])));
    assert!(raw.proxy(net(2, 0)).is_none());
}

#[test]
fn an_entity_that_fits_no_message_is_parked_until_it_changes() {
    let (mut s, es) = populated(1);
    let joiner = s.add_client();
    while s.server_conn(joiner).is_none() {
        s.step();
    }
    let conn = s.server_conn(joiner).unwrap();
    faults::inject(conn, FaultKind::SpawnBatch, SendFault::TooBig, 1);
    let mut parked = 0;
    for _ in 0..120 {
        s.step();
        parked = parked.max(s.last_send.parked);
    }
    faults::clear();
    assert_eq!(parked, 1);
    // The join completes without it, and nothing is sent while it is unchanged.
    let status = s.server.core.join_status(conn).unwrap();
    assert_eq!(
        (status.parked, status.queued, status.in_flight),
        (1, 0, 0),
        "{status:?}"
    );
    assert!(status.done_tick.is_some(), "{status:?}");
    assert_eq!(s.clients[joiner].core.catching_up(), None);
    assert!(s.proxy(joiner, es[0]).is_none());
    // A change sends it again, as a steady `Spawn`.
    s.server.world.insert(es[0], Label(99)).unwrap();
    s.run(30);
    assert!(s.proxy(joiner, es[0]).is_some());
    assert_eq!(s.last_send.parked, 0);
    s.check_complete().unwrap();
}

#[test]
fn a_full_state_join_stays_under_the_in_flight_cap() {
    let mut s = Session::new(1);
    s.set_mode(SendMode::FullState);
    s.connect_all();
    for i in 0..700 {
        let e = s.spawn();
        insert_bulk(&mut s.server.world, e, 2, i64::MIN + i);
        s.server.world.insert(e, Label(i as u32)).unwrap();
    }
    s.run(5);
    s.record = true;
    let joiner = s.add_client();
    let (mut most, mut bytes, mut ticks) = (0, 0u64, 0u64);
    for _ in 0..600 {
        s.step();
        if let Some(st) = s
            .server_conn(joiner)
            .and_then(|c| s.server.core.join_status(c))
        {
            most = most.max(st.in_flight_bytes);
            if st.done_tick.is_none() && st.began_tick.is_some() {
                bytes += s.last_send.join_bytes;
                ticks += 1;
            }
        }
        if s.clients[joiner].core.catching_up().is_none() && s.check_all().is_ok() {
            break;
        }
    }
    s.check_complete().unwrap();
    assert_eq!(s.clients[joiner].core.map().len(), 700);
    assert!(most <= 32 * 1024, "{most} bytes unacked");
    // With no budget to cut them, the datagram does: every batch fits one.
    let datagram = s
        .server
        .endpoint
        .connection(s.server_conn(joiner).unwrap())
        .unwrap()
        .max_unreliable_bytes();
    let batches: Vec<usize> = s.clients[joiner]
        .received
        .iter()
        .flatten()
        .filter(|(ch, _)| *ch == s.channels.blob.0)
        .map(|(_, m)| m.len())
        .collect();
    assert!(batches.len() > 1);
    assert!(
        batches.iter().all(|&n| n <= datagram),
        "a batch over the {datagram}-byte datagram: {:?}",
        batches.iter().max()
    );
    println!(
        "full-state join: {ticks} ticks, {bytes} bytes, {} bytes a tick, at most {most} unacked",
        bytes / ticks.max(1)
    );
}

/// A joiner whose batches are held (dropped by a path that carries only small datagrams) once
/// its transport connects; returns it with its server connection.
fn held_joiner(s: &mut Session) -> (usize, euc_transport::ConnectionId) {
    let joiner = s.add_client_with(Some(link(20.0, None)), &builder());
    while s.server_conn(joiner).is_none() {
        s.step();
    }
    s.clients[joiner]
        .endpoint
        .set_conditioner(&link(20.0, Some(200)));
    let conn = s.server_conn(joiner).unwrap();
    for _ in 0..100 {
        s.step();
        if !s.server.core.join_states(conn)[1].is_empty() {
            return (joiner, conn);
        }
    }
    panic!("no batch in flight");
}

#[test]
fn changes_to_entities_in_flight_reach_the_client_after_the_ack() {
    let (mut s, es) = populated(60);
    let (joiner, conn) = held_joiner(&mut s);
    let flying = s.server.core.join_states(conn)[1].clone();
    let in_flight: Vec<Entity> = es
        .iter()
        .copied()
        .filter(|&e| flying.contains(&s.server.core.net_entity(e).unwrap()))
        .collect();
    assert!(in_flight.len() >= 4, "{} in flight", in_flight.len());
    let [label, owned, team, gone] = [in_flight[0], in_flight[1], in_flight[2], in_flight[3]];
    // An event-stream value, the owner (with an owner-only value), team facts and a despawn,
    // all while the batch is unacked.
    s.server.world.insert(label, Label(1_000)).unwrap();
    s.own(owned, joiner);
    s.server.world.insert(owned, Secret { code: 7 }).unwrap();
    s.server
        .core
        .set_team(conn, Some(euc_replication::NetTeam(3)));
    s.server
        .world
        .insert(team, euc_replication::NetTeam(3))
        .unwrap();
    s.server.world.insert(team, Plan(5)).unwrap();
    let gone_net = s.server.core.net_entity(gone).unwrap();
    s.server.world.despawn(gone).unwrap();
    // Twenty births: none may take the index of an entity whose batch is unacked.
    for _ in 0..20 {
        let e = s.spawn();
        s.server
            .world
            .insert(e, Position { x: 0.0, y: 0.0 })
            .unwrap();
    }
    s.run(3);
    for &e in &s.spawned {
        if let Some(n) = s.server.core.net_entity(e)
            && !es.contains(&e)
        {
            assert_ne!(n.index(), gone_net.index(), "an in-flight index was reused");
        }
    }
    s.run(30);
    s.clients[joiner]
        .endpoint
        .set_conditioner(&link(20.0, None));
    until_joined(&mut s, joiner, 600);
    s.run(30);
    s.check_complete().unwrap();
    let p = s.proxy(joiner, label).unwrap();
    assert_eq!(s.clients[joiner].world.get::<Label>(p), Some(&Label(1_000)));
    let p = s.proxy(joiner, owned).unwrap();
    assert_eq!(
        s.clients[joiner].world.get::<Secret>(p),
        Some(&Secret { code: 7 })
    );
    let p = s.proxy(joiner, team).unwrap();
    assert_eq!(s.clients[joiner].world.get::<Plan>(p), Some(&Plan(5)));
    assert!(s.clients[joiner].core.map().entity(gone_net).is_none());
}

#[test]
fn a_reconnect_mid_join_is_a_fresh_join() {
    let (mut s, _) = populated(700);
    let (first, conn) = held_joiner(&mut s);
    let cl = &mut s.clients[first];
    let id = cl.endpoint.connections().next().unwrap().id();
    cl.endpoint.disconnect(id, DisconnectReason::Closed);
    s.run(10);
    assert!(
        s.server.core.join_status(conn).is_none(),
        "the old join is freed"
    );
    let again = s.add_client();
    until_joined(&mut s, again, 600);
    s.check(0).unwrap();
    s.check(again).unwrap();
    assert_eq!(s.clients[again].core.map().len(), 700);
}

#[test]
fn an_entity_larger_than_the_share_goes_alone_and_never_with_debt() {
    // 8 kbit/s: about 133 bits a tick, a share of 100. Every entry is larger, so each batch
    // holds one entity sent alone, and none goes while the budget is in debt.
    let mut config = euc_replication::ReplicationConfig::default();
    config.budget_kbps_avg = 8;
    config.budget_kbps_peak = 8;
    let mut b = builder();
    b.register::<Big>().unwrap();
    let mut s = Session::configured_with(1, |_| None, &config, &b);
    s.connect_all();
    for i in 0..20 {
        let e = s.spawn();
        s.server.world.insert(e, Big::filled(i64::MAX - i)).unwrap();
    }
    settle(&mut s, 3000);
    let joiner = s.add_client_with(None, &b);
    let (mut batches, mut entries, mut overdrafts, mut sends_with_two) = (0, 0, 0, 0);
    for _ in 0..3000 {
        s.step();
        let r = &s.last_send;
        batches += r.join_batches;
        entries += r.join_entries;
        overdrafts += r.join_overdrafts;
        if r.join_batches > 1 {
            sends_with_two += 1;
        }
        if s.clients[joiner].core.catching_up().is_none() && s.check(joiner).is_ok() {
            break;
        }
    }
    s.check_complete().unwrap();
    assert_eq!(entries, 20);
    assert_eq!(
        (batches, overdrafts),
        (20, 20),
        "one entity a batch, each an overdraft"
    );
    assert_eq!(sends_with_two, 0, "never a second overdraft in one send");
}

#[test]
fn a_batch_is_applied_before_events_in_the_same_receive() {
    // The client skipped receives, so a batch and an `EventState` about one of its entities
    // arrive together, the `EventState` first on the wire: the batch still goes first.
    let mut raw = RawServer::ready();
    let cid = raw.cid::<Label>();
    let label = raw.events(event_state(13, net(1, 0), cid, Some(&Label(42))));
    let b = (raw.channels.blob, batch(12, 0, 0, 1, &[net(1, 0)]));
    raw.step(&[label, b]).as_ref().unwrap();
    let p = raw.proxy(net(1, 0)).expect("spawned by the batch");
    assert_eq!(raw.client.world.get::<Label>(p), Some(&Label(42)));
}

#[test]
fn an_entity_owned_mid_join_moves_to_the_front() {
    let (mut s, es) = populated(2_000);
    let joiner = s.add_client_with(Some(link(50.0, None)), &builder());
    // Once the client holds the first batches, the last entity in the order becomes its own.
    let mut t = 0;
    while s.clients[joiner].core.map().is_empty() {
        s.step();
        t += 1;
        assert!(t < 600, "no batch arrived");
    }
    let owned = *es.last().unwrap();
    s.own(owned, joiner);
    let held_then = s.clients[joiner].core.map().len();
    let mut arrived = None;
    for _ in 0..900 {
        s.step();
        if arrived.is_none() && s.proxy(joiner, owned).is_some() {
            arrived = Some(s.clients[joiner].core.map().len());
        }
        if s.clients[joiner].core.catching_up().is_none() && s.check_all().is_ok() {
            break;
        }
    }
    let arrived = arrived.expect("the owned entity arrived");
    // It goes in the next batch the server cuts: at most a round trip of batches (about 6
    // ticks at 50 ms each way) are already in flight ahead of it.
    assert!(
        arrived - held_then < 600,
        "{held_then} held when it became owned, {arrived} when it arrived"
    );
    assert!(held_then < 1_000, "owned mid-join: {held_then} held");
    s.check_complete().unwrap();
}

#[test]
fn the_join_leaves_a_quarter_for_the_snapshots() {
    // Every entity changes every tick, so the snapshots of what the joiner already holds want
    // far more than its budget. The join spends at most 3/4 of what is available at each send
    // and the snapshots get the rest: no client but the joiner, so the session's budget bytes
    // are its own.
    let mut s = Session::new(0);
    let mut es = Vec::new();
    for i in 0..1_500 {
        let e = s.spawn();
        insert_bulk(&mut s.server.world, e, 2, i);
        es.push(e);
    }
    s.run(5);
    let joiner = s.add_client_with(Some(link(20.0, None)), &builder());
    let (mut join, mut all) = (0u64, 0u64);
    for t in 0..1_200i64 {
        for (i, e) in es.iter().enumerate() {
            insert_bulk(&mut s.server.world, *e, 2, t * 10_000 + i as i64);
        }
        s.step();
        // From the first send with snapshots to the last with a batch.
        if s.last_send.join_bytes > 0 && s.last_send.budget_bytes > s.last_send.join_bytes {
            join += s.last_send.join_bytes;
            all += s.last_send.budget_bytes;
        }
        if s.clients[joiner].core.catching_up().is_none() {
            break;
        }
    }
    assert!(
        s.clients[joiner].core.catching_up().is_none(),
        "the join completed"
    );
    let share = join as f64 / all.max(1) as f64;
    println!("while snapshots compete: join {join} of {all} budget bytes ({share:.3})");
    assert!(all > 10_000, "{all}");
    // Whole entries make the join's part a little under 3/4, never over it.
    assert!(share <= 0.76, "the join took {share:.3} of the budget");
    assert!(share >= 0.5, "the join kept going: {share:.3}");
}

#[test]
fn a_batch_transport_forgot_ends_the_join() {
    // A batch whose id has left transport's ring of message states reads `Unknown`. That is
    // never taken as acked: the join ends at once, as a timeout does, and nothing in it is
    // counted as spawned.
    let (mut s, _) = populated(200);
    let joiner = s.add_client_with(Some(link(20.0, None)), &builder());
    let mut ended = None;
    for t in 0..600 {
        s.step();
        let started = s
            .server_conn(joiner)
            .and_then(|c| s.server.core.join_status(c))
            .is_some_and(|st| st.batches > 0);
        faults::set_join_acks_forgotten(started);
        if s.last_send.join_timeouts > 0 {
            ended = Some(t);
            break;
        }
    }
    faults::set_join_acks_forgotten(false);
    let t = ended.expect("the join ended");
    assert!(t < 120, "ended at tick {t}, long before the 10 s timeout");
    assert_eq!(s.server.core.join_timeouts(), 1);
    s.run(10);
    assert!(s.server_conn(joiner).is_none());
    s.check(0).unwrap();
}

#[test]
fn births_and_deaths_during_a_join_never_take_the_budget_below_zero() {
    // REPL-10 review F1: this send's `Despawn`s and steady `Spawn`s on `events` are put before
    // the join's batches and charged after them, so the join's share is of what they left.
    // Two births and two deaths a tick take about a third of each send.
    let (mut s, _) = populated(700);
    let joiner = s.add_client_with(Some(link(20.0, None)), &builder());
    let mut born: std::collections::VecDeque<Entity> = Default::default();
    let mut put_before = 0u64;
    let mut k = 0i64;
    for _ in 0..1_200 {
        for _ in 0..2 {
            let e = s.spawn();
            insert_bulk(&mut s.server.world, e, 4, k);
            k += 1;
            born.push_back(e);
        }
        while born.len() > 20 {
            let e = born.pop_front().unwrap();
            s.server.world.despawn(e).unwrap();
        }
        s.step();
        if s.last_send.join_batches > 0 {
            put_before += 1;
        }
        if s.clients[joiner].core.catching_up().is_none() {
            break;
        }
    }
    assert!(
        s.clients[joiner].core.catching_up().is_none(),
        "the join completed"
    );
    let st = s
        .server
        .core
        .join_status(s.server_conn(joiner).unwrap())
        .unwrap();
    println!("with churn on events: {st:?}, {put_before} sends with a batch");
    assert_eq!(st.overdrafts, 0);
    let least = st.least_budget_bits.expect("a send with batches");
    assert!(least >= 0, "the join took the budget to {least} bits");
    s.run(60);
    s.check_complete().unwrap();
}

/// A spatial session of `n` props round the origin, every client looking at it, with no grace.
fn spatial_props(n: usize) -> (Session, Vec<Entity>) {
    let mut config = euc_replication::ReplicationConfig::default();
    config.despawn_grace_s = 0.0;
    let mut s = Session::configured_with(1, |_| None, &config, &builder());
    s.server
        .core
        .set_relevancy_mode(euc_replication::RelevancyMode::Spatial);
    s.connect_all();
    look_at_origin(&mut s, 0);
    let class = s.class("prop");
    let mut es = Vec::new();
    for i in 0..n {
        let e = s.server.world.spawn();
        s.server
            .world
            .insert(
                e,
                euc_replication::NetReplicate {
                    class,
                    template: None,
                },
            )
            .unwrap();
        insert_bulk(&mut s.server.world, e, 2, i as i64);
        place(&mut s, e, (i % 10) as f64, (i / 10) as f64);
        s.spawned.push(e);
        es.push(e);
    }
    s.run(5);
    (s, es)
}

fn look_at_origin(s: &mut Session, i: usize) {
    let conn = s.server_conn(i).unwrap();
    s.server.core.set_view(
        conn,
        Some(euc_replication::ViewPoint {
            position: euc_math::WorldPos(euc_math::DVec3::new(0.0, 0.0, 0.0)),
            direction: euc_math::Vec3::new(1.0, 0.0, 0.0),
        }),
    );
}

fn place(s: &mut Session, e: Entity, x: f64, z: f64) {
    s.server
        .world
        .insert(
            e,
            euc_replication::NetOrigin(euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z))),
        )
        .unwrap();
}

#[test]
fn an_entity_in_flight_that_leaves_and_comes_back_is_not_spawned_twice() {
    // REPL-10 review F2: an enter of an entity whose batch is unacked is not a steady `Spawn`
    // as well; `Session::step` checks queued, in flight, spawned and parked disjoint at every
    // send.
    let (mut s, es) = spatial_props(60);
    let joiner = s.add_client_with(Some(link(20.0, None)), &builder());
    while s.server_conn(joiner).is_none() {
        s.step();
    }
    look_at_origin(&mut s, joiner);
    s.clients[joiner]
        .endpoint
        .set_conditioner(&link(20.0, Some(200)));
    let conn = s.server_conn(joiner).unwrap();
    let mut flying = Vec::new();
    for _ in 0..100 {
        s.step();
        flying = s.server.core.join_states(conn)[1].clone();
        if !flying.is_empty() {
            break;
        }
    }
    let e = *es
        .iter()
        .find(|&&e| flying.contains(&s.server.core.net_entity(e).unwrap()))
        .expect("a batch in flight");
    place(&mut s, e, 5_000.0, 0.0);
    let (mut left, mut back) = (false, false);
    for _ in 0..30 {
        s.step();
        left |= s.last_send.relevancy_leaves > 0;
    }
    place(&mut s, e, 1.0, 1.0);
    for _ in 0..30 {
        s.step();
        back |= s.last_send.relevancy_enters > 0;
    }
    assert!(left && back, "left {left}, back {back}");
    s.clients[joiner]
        .endpoint
        .set_conditioner(&link(20.0, None));
    until_joined(&mut s, joiner, 600);
    s.run(30);
    s.check_complete().unwrap();
    assert!(s.proxy(joiner, e).is_some());
}
