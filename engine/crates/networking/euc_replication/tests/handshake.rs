//! The `Hello`, hand-made server messages against a real client, the host's checks and the
//! plugin in kernel apps (REPL-03, REPL-04).

mod common;

use std::sync::{Arc, Mutex};

use common::raw::*;
use common::*;
use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc};
use euc_replication::{
    replication_channels, AgreedSetting, AgreedSettings, NetEntity, NetRole, ReplicationChannels,
    ReplicationError, ReplicationHost, ReplicationPlugin, REPLICATION_PLUGIN, WIRE_VERSION,
};
use euc_transport::{
    BitWriter, Channel, ChannelDesc, ChannelId, ChannelLayout, Endpoint, EndpointDesc, Key,
    LinkModel, LoopbackNet, LossModel, NetClock, NetCodec, NetConditioner, TransportEvents,
    TransportPlugin, MAX_MESSAGE_BYTES, TRANSPORT_PLUGIN,
};

/// What a refused `Hello` must return.
type Expect = fn(&ReplicationError) -> bool;

/// What a host is built from.
type Parts = (
    Arc<Mutex<World>>,
    Arc<Mutex<Endpoint>>,
    Arc<Mutex<TransportEvents>>,
);

#[test]
fn hello_rules_on_the_client() {
    // Chunks before the `Hello` are dropped, not errors.
    let mut raw = RawServer::new();
    let early = raw.snapshot(chunk(3, vec![]));
    raw.step(&[early]).as_ref().unwrap();
    assert!(!raw.client.core.server_tick().is_some());
    let h = raw.events(raw.good_hello());
    raw.step(&[h]).as_ref().unwrap();
    assert!(raw.client.core.server_tick().is_some());
    assert_eq!(raw.client.core.server_tick(), Some(10));
    assert_eq!(raw.client.core.server_tick_rate(), Some(60));

    // A second `Hello`.
    let again = raw.events(raw.good_hello());
    assert!(matches!(
        raw.step(&[again]),
        Err(ReplicationError::Protocol { .. })
    ));

    let r = RawServer::new();
    let (schema, classes) = (
        r.client.registry.schema_hash(),
        r.client.registry.class_table_hash(),
    );
    let cases: Vec<(Vec<u8>, Expect)> = vec![
        // A non-`Hello` first message.
        (despawn(1, net(0, 0)), |e| {
            matches!(e, ReplicationError::Protocol { .. })
        }),
        // A short `Hello`.
        (
            hello(WIRE_VERSION, schema, classes, 60, 0)[..20].to_vec(),
            |e| matches!(e, ReplicationError::Protocol { .. }),
        ),
        (hello(WIRE_VERSION, schema, classes, 5, 0), |e| {
            matches!(e, ReplicationError::Protocol { .. })
        }),
        (hello(WIRE_VERSION, schema, classes, 241, 0), |e| {
            matches!(e, ReplicationError::Protocol { .. })
        }),
        (hello(WIRE_VERSION + 1, schema, classes, 60, 0), |e| {
            matches!(
                e,
                ReplicationError::ProtocolVersion {
                    local: 8,
                    remote: 9
                }
            )
        }),
        // A version 1 `Hello` (29 bytes, no ring) is refused for its version.
        (hello(1, schema, classes, 60, 0)[..29].to_vec(), |e| {
            matches!(
                e,
                ReplicationError::ProtocolVersion {
                    local: 8,
                    remote: 1
                }
            )
        }),
        (hello_ring(WIRE_VERSION, schema, classes, 60, 0, 31), |e| {
            matches!(e, ReplicationError::Protocol { .. })
        }),
        (hello_ring(WIRE_VERSION, schema, classes, 60, 0, 513), |e| {
            matches!(e, ReplicationError::Protocol { .. })
        }),
        (hello(WIRE_VERSION, schema ^ 1, classes, 60, 0), |e| {
            matches!(e, ReplicationError::SchemaMismatch { .. })
        }),
        (hello(WIRE_VERSION, schema, classes ^ 1, 60, 0), |e| {
            matches!(e, ReplicationError::ClassTableMismatch { .. })
        }),
    ];
    for (i, (bytes, expect)) in cases.into_iter().enumerate() {
        let mut raw = RawServer::new();
        let m = raw.events(bytes);
        match raw.step(&[m]) {
            Err(e) => assert!(expect(e), "case {i}: {e}"),
            Ok(r) => panic!("case {i} accepted: {r:?}"),
        }
        // The client disconnected itself.
        raw.step(&[]);
        assert!(
            raw.client.endpoint.connections().all(|c| !c.is_connected()),
            "case {i}"
        );
    }
}

#[test]
fn hello_rules_on_the_server() {
    let good = |s: &Session| {
        let r = &s.server.registry;
        hello(WIRE_VERSION, r.schema_hash(), r.class_table_hash(), 0, 0)
    };
    let s = Session::new(0);
    let (schema, classes) = (
        s.server.registry.schema_hash(),
        s.server.registry.class_table_hash(),
    );
    let refused: Vec<Vec<Vec<u8>>> = vec![
        vec![despawn(1, net(0, 0))],
        vec![good(&s)[..28].to_vec()],
        vec![hello(WIRE_VERSION + 1, schema, classes, 0, 0)],
        vec![hello(WIRE_VERSION, schema ^ 1, classes, 0, 0)],
        vec![hello(WIRE_VERSION, schema, classes ^ 1, 0, 0)],
        vec![good(&s), good(&s)],
        // A `SpawnBatch` on `events` after the `Hello`: a server kind (REPL-10 review N1).
        vec![good(&s), vec![9, 0, 0, 0]],
    ];
    for (i, msgs) in refused.into_iter().enumerate() {
        let mut s = Session::new(0);
        let mut raw = RawClient::new(&mut s);
        raw.until_connected(&mut s);
        for m in msgs {
            raw.send(s.channels.events, &m);
        }
        raw.run(&mut s, 5);
        assert!(!raw.connected(), "case {i}: the server kept the connection");
        assert_eq!(s.server.core.clients().count(), 0);
    }

    // Anything before the `Hello` on another channel is dropped; after it, every message is
    // dropped undecoded and the connection stays.
    let mut s = Session::new(0);
    let mut raw = RawClient::new(&mut s);
    raw.until_connected(&mut s);
    let mut x = 77u64;
    let mut noise = move || {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (0..(x % 40) as usize + 1)
            .map(|i| (x >> (i % 56)) as u8)
            .collect::<Vec<u8>>()
    };
    for _ in 0..20 {
        raw.send(s.channels.snapshot, &noise());
        raw.send(s.channels.rpc_unreliable, &noise());
    }
    raw.run(&mut s, 2);
    assert!(s.server.core.dropped_client_messages() >= 20);
    let h = good(&s);
    raw.send(s.channels.events, &h);
    raw.run(&mut s, 2);
    assert_eq!(s.server.core.clients().count(), 1);
    let before = s.server.core.dropped_client_messages();
    for _ in 0..50 {
        let mut m = noise();
        // Kinds past 9: never a second `Hello`, a server kind (a protocol error since REPL-05,
        // `SpawnBatch` since REPL-10) or an RPC.
        m[0] = m[0].max(10);
        raw.send(s.channels.events, &m);
    }
    raw.run(&mut s, 3);
    assert!(raw.connected());
    assert_eq!(s.server.core.dropped_client_messages(), before + 50);
    // A client sends nothing on `blob` (REPL-10): one message there is counted and ends it.
    raw.send(s.channels.blob, &noise());
    raw.run(&mut s, 3);
    assert_eq!(s.server.core.dropped_client_messages(), before + 51);
    assert!(!raw.connected());
    assert_eq!(s.server.core.clients().count(), 0);
}

/// A client endpoint with no replication core, next to a `Session`'s server.
struct RawClient {
    endpoint: Endpoint,
    events: TransportEvents,
}

impl RawClient {
    fn new(s: &mut Session) -> Self {
        let mut endpoint = Endpoint::loopback(
            EndpointDesc::client(PROTOCOL, layout()),
            &s.net,
            addr(42_000),
        )
        .unwrap();
        endpoint.connect(s.now, token_for(50)).unwrap();
        Self {
            endpoint,
            events: TransportEvents::default(),
        }
    }

    fn run(&mut self, s: &mut Session, ticks: u32) {
        for _ in 0..ticks {
            self.endpoint.flush(s.now).unwrap();
            s.step();
            self.endpoint.poll(s.now, &mut self.events).unwrap();
        }
    }

    fn connected(&self) -> bool {
        self.endpoint.connections().any(|c| c.is_connected())
    }

    fn until_connected(&mut self, s: &mut Session) {
        for _ in 0..50 {
            if self.connected() {
                return;
            }
            self.run(s, 1);
        }
        panic!("no connection");
    }

    fn send(&mut self, channel: ChannelId, bytes: &[u8]) {
        let conn = self.endpoint.connections_mut().next().unwrap();
        conn.send(channel, bytes).unwrap();
    }
}

#[test]
fn mismatched_schema_is_refused() {
    let mut s = Session::new(0);
    let mut fewer = euc_replication::ReplicationRegistry::builder();
    fewer.register::<Position>().unwrap();
    fewer
        .register_class(euc_replication::NetClassDesc::new("pawn", 150.0))
        .unwrap();
    fewer
        .register_class(euc_replication::NetClassDesc::new("prop", 50.0))
        .unwrap();
    s.add_client_with(None, &fewer);
    let mut seen = None;
    for _ in 0..30 {
        s.step();
        if let Err(e) = &s.clients[0].last {
            seen = Some(e.to_string());
            break;
        }
    }
    assert!(seen.unwrap().contains("schema mismatch"));
    s.run(3);
    assert_eq!(s.server.core.clients().count(), 0);
    assert!(s.server_conn(0).is_none());
}

#[test]
fn mismatched_class_table_is_refused() {
    let mut s = Session::new(0);
    let mut more = builder();
    more.register_class(euc_replication::NetClassDesc::new("vehicle", 300.0))
        .unwrap();
    s.add_client_with(None, &more);
    let mut seen = None;
    for _ in 0..30 {
        s.step();
        if let Err(e) = &s.clients[0].last {
            seen = Some(e.to_string());
            break;
        }
    }
    assert!(seen.unwrap().contains("class table mismatch"));
    s.run(3);
    assert!(s.server_conn(0).is_none());
}

#[test]
fn mismatched_wire_version_is_refused() {
    // Both directions: the client refuses a server's, and the server a client's.
    let mut raw = RawServer::new();
    let r = &raw.client.registry;
    let m = raw.events(hello(9, r.schema_hash(), r.class_table_hash(), 60, 0));
    assert!(matches!(
        raw.step(&[m]),
        Err(ReplicationError::ProtocolVersion {
            local: 8,
            remote: 9
        })
    ));
    let mut s = Session::new(0);
    let mut c = RawClient::new(&mut s);
    c.until_connected(&mut s);
    let r = &s.server.registry;
    // A version 9 `Hello` may be longer; it is refused for its version, not its length.
    let mut v9 = hello(9, r.schema_hash(), r.class_table_hash(), 0, 0);
    v9.extend_from_slice(&[0; 8]);
    c.send(s.channels.events, &v9);
    c.run(&mut s, 4);
    assert!(!c.connected());
}

#[test]
fn a_version_4_peer_is_refused_cleanly() {
    // REPL-10 moved the wire to 5: a peer from before `SpawnBatch` is refused for its version
    // at the `Hello`, both ways, before anything else is read.
    let mut raw = RawServer::new();
    let r = &raw.client.registry;
    let m = raw.events(hello(4, r.schema_hash(), r.class_table_hash(), 60, 0));
    assert!(matches!(
        raw.step(&[m]),
        Err(ReplicationError::ProtocolVersion {
            local: 8,
            remote: 4
        })
    ));
    raw.step(&[]);
    assert!(raw.client.endpoint.connections().all(|c| !c.is_connected()));
    let mut s = Session::new(0);
    let mut c = RawClient::new(&mut s);
    c.until_connected(&mut s);
    let r = &s.server.registry;
    c.send(
        s.channels.events,
        &hello(4, r.schema_hash(), r.class_table_hash(), 0, 0),
    );
    c.run(&mut s, 4);
    assert!(!c.connected());
    assert_eq!(s.server.core.clients().count(), 0);
}

/// REPL-32: an entity that leaves a client's view and comes back keeps its `NetEntity`, and its
/// `Despawn` and `Spawn` go on `events`, which a resend can hold up. A snapshot of the new stay
/// that overtakes both is applied to the old proxy and acked; the `Despawn` must not throw it
/// away, or the client ends on the `Spawn`'s older state while the server counts the newer one
/// acked. States from before the `Despawn` go with it.
#[test]
fn a_state_that_overtook_its_despawn_and_spawn_is_kept() {
    let mut raw = RawServer::ready();
    let pos = raw.cid::<Position>();
    let a = net(3, 0);
    let x = |raw: &RawServer| {
        let p = raw.proxy(a).unwrap();
        (raw.client.world.get::<Position>(p).unwrap().x * 100.0).round() / 100.0
    };
    let s = raw.events(spawn(10, a, position(pos, 1.0)));
    raw.step(&[s]).as_ref().unwrap();
    let old = raw.proxy(a).unwrap();
    // The first stay's last state, then the second stay's state at 22, ahead of the `Despawn`
    // at 20 and the `Spawn` at 21.
    let before = raw.snapshot(chunk(15, vec![(a, Box::new(position(pos, 2.0)))]));
    let ahead = raw.snapshot(chunk(22, vec![(a, Box::new(position(pos, 4.0)))]));
    raw.step(&[before, ahead]).as_ref().unwrap();
    assert_eq!(x(&raw), 4.0);
    let msgs = [
        raw.events(despawn(20, a)),
        raw.events(spawn(21, a, position(pos, 3.0))),
    ];
    let r = raw.step(&msgs).as_ref().unwrap().clone();
    assert_eq!((r.despawned, r.spawned), (1, 1));
    assert_ne!(raw.proxy(a).unwrap(), old);
    assert_eq!(x(&raw), 4.0, "the state at 22 belongs to the second stay");
    assert_eq!(raw.client.core.map().state_tick(a), Some(22));
    // A state older than the one applied is dropped: the server relies on it once a newer
    // send is acked.
    let late = raw.snapshot(chunk(21, vec![(a, Box::new(position(pos, 9.0)))]));
    assert_eq!(raw.step(&[late]).as_ref().unwrap().dropped_stale, 1);
    assert_eq!(x(&raw), 4.0);

    // With nothing from the second stay held, the `Spawn`'s state stands, and the `Despawn`
    // frees what the first stay held: its states at 15 and at the `Despawn`'s own tick (the
    // server sends none at that tick; one is not kept).
    let b = net(4, 0);
    let s = raw.events(spawn(10, b, position(pos, 1.0)));
    let before = raw.snapshot(chunk(15, vec![(b, Box::new(position(pos, 2.0)))]));
    let at = raw.snapshot(chunk(20, vec![(b, Box::new(position(pos, 2.5)))]));
    raw.step(&[s, before, at]).as_ref().unwrap();
    assert_eq!(raw.client.core.held_states(b), 2);
    let d = raw.events(despawn(20, b));
    raw.step(&[d]).as_ref().unwrap();
    assert_eq!(
        raw.client.core.held_states(b),
        0,
        "freed with no `Spawn` to follow"
    );
    let s = raw.events(spawn(21, b, position(pos, 3.0)));
    raw.step(&[s]).as_ref().unwrap();
    let q = raw.proxy(b).unwrap();
    assert!((raw.client.world.get::<Position>(q).unwrap().x - 3.0).abs() < 0.01);
    assert_eq!(raw.client.core.map().state_tick(b), Some(21));

    // A state at the `Despawn`'s own tick goes even when a next stay's state is held after it:
    // only the state from after the tick is kept.
    let f = net(7, 0);
    let s = raw.events(spawn(10, f, position(pos, 1.0)));
    let at = raw.snapshot(chunk(20, vec![(f, Box::new(position(pos, 2.0)))]));
    let ahead = raw.snapshot(chunk(22, vec![(f, Box::new(position(pos, 4.0)))]));
    raw.step(&[s, at, ahead]).as_ref().unwrap();
    assert_eq!(raw.client.core.held_states(f), 2);
    let d = raw.events(despawn(20, f));
    raw.step(&[d]).as_ref().unwrap();
    assert_eq!(
        raw.client.core.held_states(f),
        1,
        "the state at 20 went; the one at 22 stays"
    );

    // Two leaves and re-enters inside one resend delay: `events` is ordered, so the client
    // sees `Despawn` 30, `Spawn` 31, `Despawn` 40, `Spawn` 41 in that order, after states of
    // the second stay (35) and the third (45). It ends on the third stay's.
    let c = net(5, 0);
    let s = raw.events(spawn(10, c, position(pos, 1.0)));
    let second = raw.snapshot(chunk(35, vec![(c, Box::new(position(pos, 5.0)))]));
    let third = raw.snapshot(chunk(45, vec![(c, Box::new(position(pos, 7.0)))]));
    raw.step(&[s, second, third]).as_ref().unwrap();
    let msgs = [
        raw.events(despawn(30, c)),
        raw.events(spawn(31, c, position(pos, 4.0))),
        raw.events(despawn(40, c)),
    ];
    raw.step(&msgs).as_ref().unwrap();
    assert!(raw.proxy(c).is_none());
    assert_eq!(
        raw.client.core.held_states(c),
        1,
        "the second stay's state went"
    );
    let s = raw.events(spawn(41, c, position(pos, 6.0)));
    raw.step(&[s]).as_ref().unwrap();
    let q = raw.proxy(c).unwrap();
    assert!((raw.client.world.get::<Position>(q).unwrap().x - 7.0).abs() < 0.01);
    assert_eq!(raw.client.core.map().state_tick(c), Some(45));

    // A `Despawn` with no `Spawn` after it: the state held for a next stay is freed once it is
    // a second old, as any state buffered without a proxy.
    let e = net(6, 0);
    let s = raw.events(spawn(50, e, none));
    let ahead = raw.snapshot(chunk(55, vec![(e, Box::new(position(pos, 1.0)))]));
    let d = raw.events(despawn(52, e));
    raw.step(&[s, ahead, d]).as_ref().unwrap();
    assert_eq!(raw.client.core.held_states(e), 1);
    let later = raw.snapshot(chunk(200, vec![(a, Box::new(position(pos, 4.0)))]));
    let r = raw.step(&[later]).as_ref().unwrap().clone();
    assert_eq!(
        r.buffer_dropped, 2,
        "e's state, and f's held since its `Despawn`"
    );
    assert_eq!(raw.client.core.held_states(e), 0);
    assert_eq!(raw.client.core.held_states(f), 0);
}

#[test]
fn stale_state_is_not_applied() {
    let mut raw = RawServer::ready();
    let pos = raw.cid::<Position>();
    let a = net(3, 0);
    let s = raw.events(spawn(10, a, position(pos, 1.0)));
    raw.step(&[s]).as_ref().unwrap();
    let p = raw.proxy(a).unwrap();
    // The value held, rounded to the codec's 0.01.
    let x =
        |raw: &RawServer| (raw.client.world.get::<Position>(p).unwrap().x * 100.0).round() / 100.0;
    // A chunk older than the `Spawn`.
    let late = raw.snapshot(chunk(5, vec![(a, Box::new(position(pos, 2.0)))]));
    assert_eq!(raw.step(&[late]).as_ref().unwrap().dropped_stale, 1);
    assert_eq!(x(&raw), 1.0);
    // A snapshot `EventState` moves the state tick; a chunk it overtook is stale.
    let es = raw.events(event_state(12, a, pos, Some(&Position { x: 3.0, y: 0.0 })));
    let overtaken = raw.snapshot(chunk(11, vec![(a, Box::new(position(pos, 4.0)))]));
    assert_eq!(
        raw.step(&[es, overtaken]).as_ref().unwrap().dropped_stale,
        1
    );
    assert_eq!(x(&raw), 3.0);
    // The same tick applies.
    let same = raw.snapshot(chunk(12, vec![(a, Box::new(position(pos, 5.0)))]));
    assert_eq!(raw.step(&[same]).as_ref().unwrap().updated, 1);
    assert_eq!(x(&raw), 5.0);
    // An index reused after its generation wrapped: a late chunk for the old incarnation is
    // stale for the new one.
    let old = net(4, 1023);
    let new = net(4, 0);
    let msgs = [
        raw.events(spawn(20, old, none)),
        raw.events(despawn(21, old)),
        raw.events(spawn(30, new, position(pos, 6.0))),
    ];
    raw.step(&msgs).as_ref().unwrap();
    let late = raw.snapshot(chunk(6, vec![(new, Box::new(position(pos, 7.0)))]));
    assert_eq!(raw.step(&[late]).as_ref().unwrap().dropped_stale, 1);
    let q = raw.proxy(new).unwrap();
    assert!((raw.client.world.get::<Position>(q).unwrap().x - 6.0).abs() < 0.01);
}

#[test]
fn absence_is_judged_per_listed_entity() {
    let mut raw = RawServer::ready();
    let (pos, pose, label) = (raw.cid::<Position>(), raw.cid::<Pose>(), raw.cid::<Label>());
    let (a, b) = (net(0, 0), net(1, 0));
    let both = |w: &mut BitWriter<'_>| {
        // Ids are in name order: `Pose` before `Position`.
        assert!(pose < pos);
        w.write_varuint(2).unwrap();
        w.write_varuint(pose).unwrap();
        encode(w, &Pose { lean: 0.5 });
        w.write_varuint(pos).unwrap();
        encode(w, &Position { x: 1.0, y: 1.0 });
    };
    let msgs = [
        raw.events(spawn(1, a, both)),
        raw.events(spawn(1, b, both)),
        raw.events(event_state(1, a, label, Some(&Label(9)))),
    ];
    raw.step(&msgs).as_ref().unwrap();
    let (pa, pb) = (raw.proxy(a).unwrap(), raw.proxy(b).unwrap());
    // A retired version 1 chunk (kind 1) is dropped as malformed.
    let retired = raw.snapshot(vec![1, 0, 0, 0, 0, 0, 0, 0, 3, 0]);
    assert_eq!(raw.step(&[retired]).as_ref().unwrap().malformed, 1);
    // A malformed `SnapshotMsg` (a set padding bit) is dropped whole and removes nothing.
    let mut bad = chunk(2, vec![(b, Box::new(none))]);
    *bad.last_mut().unwrap() |= 1;
    let bad = raw.snapshot(bad);
    assert_eq!(raw.step(&[bad]).as_ref().unwrap().malformed, 1);
    assert!(raw.client.world.get::<Position>(pb).is_some());
    // A chunk listing `a` with no components removes its snapshot components, not its event
    // ones; `b`, unlisted, keeps everything.
    let listed = raw.snapshot(chunk(3, vec![(a, Box::new(none))]));
    assert_eq!(raw.step(&[listed]).as_ref().unwrap().removed, 2);
    let w = &raw.client.world;
    assert!(w.get::<Position>(pa).is_none() && w.get::<Pose>(pa).is_none());
    assert_eq!(w.get::<Label>(pa), Some(&Label(9)));
    assert!(w.get::<Position>(pb).is_some() && w.get::<Pose>(pb).is_some());
    // A full state for an entity not spawned yet is buffered until its `Spawn`, which then
    // applies it when it is newer. It must be newer than every event tick so far (the
    // `Hello`'s is 10): an older one cannot precede a `Spawn` still to come, and is dropped.
    let old = raw.snapshot(chunk(9, vec![(net(7, 0), Box::new(position(pos, 2.0)))]));
    let r = raw.step(&[old]).as_ref().unwrap().clone();
    assert_eq!((r.buffered, r.dropped_unknown), (0, 1));
    let early = raw.snapshot(chunk(16, vec![(net(7, 0), Box::new(position(pos, 2.0)))]));
    assert_eq!(raw.step(&[early]).as_ref().unwrap().buffered, 1);
    let late_spawn = raw.events(spawn(15, net(7, 0), position(pos, 1.0)));
    raw.step(&[late_spawn]).as_ref().unwrap();
    let p7 = raw.proxy(net(7, 0)).unwrap();
    let x7 = raw.client.world.get::<Position>(p7).unwrap().x;
    assert!((x7 - 2.0).abs() < 0.01, "{x7}");
}

#[test]
fn proxies_despawned_by_client_code_are_unmapped() {
    let mut raw = RawServer::ready();
    let a = net(0, 0);
    let m = raw.events(spawn(1, a, none));
    raw.step(&[m]).as_ref().unwrap();
    let p = raw.proxy(a).unwrap();
    raw.client.world.despawn(p).unwrap();
    assert_eq!(raw.step(&[]).as_ref().unwrap().despawned, 1);
    assert!(raw.proxy(a).is_none());
    // The server's later messages for it are ignored, not protocol errors.
    let label = raw.cid::<Label>();
    let msgs = [
        raw.events(event_state(2, a, label, Some(&Label(1)))),
        raw.events(despawn(3, a)),
    ];
    raw.step(&msgs).as_ref().unwrap();
    let again = raw.events(spawn(4, net(0, 1), none));
    raw.step(&[again]).as_ref().unwrap();
    assert!(raw.proxy(net(0, 1)).is_some());
}

#[test]
fn a_malformed_events_message_disconnects() {
    let mut raw = RawServer::ready();
    let m = raw.events(vec![2, 0, 0]);
    assert!(matches!(
        raw.step(&[m]),
        Err(ReplicationError::Protocol { .. })
    ));
    raw.step(&[]);
    assert!(raw.client.endpoint.connections().all(|c| !c.is_connected()));
}

fn host_parts(role_server: bool, net: &LoopbackNet, port: u16) -> Parts {
    let desc = if role_server {
        let mut d = EndpointDesc::server(PROTOCOL, layout(), server_key());
        d.crypto.cookie_key = Some(Key::derive("cookie", b"fixed"));
        d.server_info = 60;
        d
    } else {
        EndpointDesc::client(PROTOCOL, layout())
    };
    let endpoint = Endpoint::loopback(desc, net, addr(port)).unwrap();
    (
        Arc::new(Mutex::new(World::new(WorldDesc::default()))),
        Arc::new(Mutex::new(endpoint)),
        Arc::new(Mutex::new(TransportEvents::default())),
    )
}

#[test]
fn layout_is_checked() {
    let build = |b: euc_transport::ChannelLayoutBuilder| b.build().unwrap();
    assert!(ReplicationChannels::from_layout(&layout()).is_ok());
    let missing = build(ChannelLayout::builder().channel("snapshot", Channel::Unreliable, 2));
    assert!(matches!(
        ReplicationChannels::from_layout(&missing),
        Err(ReplicationError::Layout { .. })
    ));
    let desc = |name: &str, kind, max| ChannelDesc {
        name: name.into(),
        kind,
        priority: 9,
        weight: 4,
        max_message_bytes: max,
    };
    let full = |events: ChannelDesc| {
        build(
            ChannelLayout::builder()
                .desc(desc("snapshot", Channel::Unreliable, MAX_MESSAGE_BYTES))
                .desc(events)
                .desc(desc(
                    "rpc_unreliable",
                    Channel::Unreliable,
                    MAX_MESSAGE_BYTES,
                ))
                .desc(desc(
                    "blob",
                    Channel::Reliable { ordered: false },
                    MAX_MESSAGE_BYTES,
                )),
        )
    };
    // Priority and weight are the game's.
    let ok = full(desc(
        "events",
        Channel::Reliable { ordered: true },
        MAX_MESSAGE_BYTES,
    ));
    let channels = ReplicationChannels::from_layout(&ok).unwrap();
    assert_eq!(channels.events, ChannelId(1));
    let wrong_kind = full(desc(
        "events",
        Channel::Reliable { ordered: false },
        MAX_MESSAGE_BYTES,
    ));
    assert!(ReplicationChannels::from_layout(&wrong_kind).is_err());
    let shrunk = full(desc("events", Channel::Reliable { ordered: true }, 1024));
    assert!(ReplicationChannels::from_layout(&shrunk).is_err());
    // A game channel with a replication name is refused by transport.
    assert!(replication_channels(ChannelLayout::builder().channel(
        "events",
        Channel::Unreliable,
        1
    ))
    .build()
    .is_err());
    // The host checks the endpoint's layout.
    let net = LoopbackNet::new();
    let endpoint =
        Endpoint::loopback(EndpointDesc::client(PROTOCOL, missing), &net, addr(43_000)).unwrap();
    let mut world = World::new(WorldDesc::default());
    let registry = Arc::new(builder().finish(&mut world).unwrap());
    let host = ReplicationHost::new(
        Arc::new(Mutex::new(world)),
        Arc::new(Mutex::new(endpoint)),
        Arc::new(Mutex::new(TransportEvents::default())),
        registry,
    );
    assert!(matches!(host, Err(ReplicationError::Layout { .. })));
}

#[test]
fn registry_from_another_world_is_refused() {
    let net = LoopbackNet::new();
    let (world, endpoint, events) = host_parts(true, &net, SERVER_PORT);
    let (_other, registry) = world_with(&builder());
    let refused = ReplicationHost::new(world, Arc::clone(&endpoint), events, Arc::clone(&registry));
    assert!(matches!(refused, Err(ReplicationError::WrongWorld)));
    // The cores check on every call.
    let channels = ReplicationChannels::from_layout(&layout()).unwrap();
    let mut server = euc_replication::ReplicationServer::new(Arc::clone(&registry), channels);
    let mut client = euc_replication::ReplicationClient::new(registry, channels);
    let mut wrong = World::new(WorldDesc::default());
    let mut ep = endpoint.lock().unwrap();
    let ev = TransportEvents::default();
    assert!(matches!(
        server.send(&mut wrong, &mut ep, 1),
        Err(ReplicationError::WrongWorld)
    ));
    assert!(matches!(
        server.receive(&mut wrong, &mut ep, &ev, 1),
        Err(ReplicationError::WrongWorld)
    ));
    assert!(matches!(
        client.receive(&mut wrong, &mut ep, &ev),
        Err(ReplicationError::WrongWorld)
    ));
}

fn host(role_server: bool, net: &LoopbackNet, port: u16) -> ReplicationHost {
    let (world, endpoint, events) = host_parts(role_server, net, port);
    let registry = Arc::new(builder().finish(&mut world.lock().unwrap()).unwrap());
    ReplicationHost::new(world, endpoint, events, registry).unwrap()
}

#[test]
fn unsupported_roles_are_refused() {
    let net = LoopbackNet::new();
    for role in [NetRole::Gateway, NetRole::Shard] {
        let refused = ReplicationPlugin::new(role, host(true, &net, SERVER_PORT));
        assert!(
            matches!(refused, Err(ReplicationError::UnsupportedRole(r)) if r == role),
            "{role:?}"
        );
    }
    let server =
        ReplicationPlugin::new(NetRole::ListenServer, host(true, &net, SERVER_PORT)).unwrap();
    assert!(server.server().is_some() && server.client().is_none());
    let client = ReplicationPlugin::new(NetRole::Client, host(false, &net, 41_000)).unwrap();
    assert!(client.client().is_some() && client.server().is_none());
    // REPL-27: playback runs a client of its own, behind `player`.
    let playback =
        ReplicationPlugin::new(NetRole::ReplayPlayback, host(false, &net, 41_001)).unwrap();
    assert!(playback.player().is_some());
    assert!(playback.client().is_none() && playback.server().is_none());
}

#[test]
fn plugins_run_in_apps() {
    let net = LoopbackNet::new();
    let start = NetClock::Simulated { start: START };
    let (server_world, server_endpoint, server_events) = host_parts(true, &net, SERVER_PORT);
    let server_registry = Arc::new(builder().finish(&mut server_world.lock().unwrap()).unwrap());
    let class = server_registry.class("pawn").unwrap();
    let server_host = ReplicationHost::new(
        Arc::clone(&server_world),
        Arc::clone(&server_endpoint),
        Arc::clone(&server_events),
        server_registry,
    )
    .unwrap();
    let (client_world, client_endpoint, client_events) = host_parts(false, &net, 41_000);
    client_endpoint
        .lock()
        .unwrap()
        .connect(START, token_for(1))
        .unwrap();
    let client_registry = Arc::new(builder().finish(&mut client_world.lock().unwrap()).unwrap());
    let client_host = ReplicationHost::new(
        Arc::clone(&client_world),
        Arc::clone(&client_endpoint),
        Arc::clone(&client_events),
        client_registry,
    )
    .unwrap();

    let mut server_app = App::new(AppDesc::default()).unwrap();
    server_app
        .add_plugin(&TransportPlugin::new(server_endpoint, server_events, start))
        .unwrap();
    let server_plugin = ReplicationPlugin::new(NetRole::DedicatedServer, server_host).unwrap();
    server_app.add_plugin(&server_plugin).unwrap();
    assert_eq!(
        server_app.plugins(),
        &[TRANSPORT_PLUGIN, REPLICATION_PLUGIN]
    );

    let mut client_app = App::new(AppDesc::default()).unwrap();
    client_app
        .add_plugin(&TransportPlugin::new(client_endpoint, client_events, start))
        .unwrap();
    let client_plugin = ReplicationPlugin::new(NetRole::Client, client_host).unwrap();
    client_app.add_plugin(&client_plugin).unwrap();

    let entity = {
        let mut w = server_world.lock().unwrap();
        let e = w.spawn();
        w.insert(
            e,
            euc_replication::NetReplicate {
                class,
                template: None,
            },
        )
        .unwrap();
        w.insert(e, Position { x: 4.0, y: -4.0 }).unwrap();
        // Placed, so the server's default spatial relevancy sends it only to a client whose
        // view, set through `NetViews`, is near (REPL-06).
        w.insert(
            e,
            euc_replication::NetOrigin(euc_math::WorldPos(euc_math::DVec3::new(4.0, 0.0, -4.0))),
        )
        .unwrap();
        e
    };
    let server = server_plugin.server().unwrap();
    let mut viewed = false;
    for _ in 0..120 {
        client_app.step_frames(1, 1.0 / 60.0);
        server_app.step_frames(1, 1.0 / 60.0);
        if !viewed && let Some(conn) = server.lock().unwrap().clients().next() {
            let mut views = euc_replication::NetViews::default();
            views.set_view(
                conn,
                Some(euc_replication::ViewPoint {
                    position: euc_math::WorldPos::ORIGIN,
                    direction: euc_math::Vec3::new(0.0, 0.0, 1.0),
                }),
            );
            server_world.lock().unwrap().insert_resource(views);
            viewed = true;
        }
    }
    let net_id = server.lock().unwrap().net_entity(entity).unwrap();
    let client = client_plugin.client().unwrap();
    let client = client.lock().unwrap();
    assert!(client.server_tick().is_some());
    // The server's kernel tick rate.
    assert!(client
        .server_tick_rate()
        .is_some_and(|r| (10..=240).contains(&r)));
    let proxy = client.map().entity(net_id).unwrap();
    let held = client_world
        .lock()
        .unwrap()
        .get::<Position>(proxy)
        .cloned()
        .unwrap();
    assert!(
        (held.x - 4.0).abs() < 0.01 && (held.y + 4.0).abs() < 0.01,
        "{held:?}"
    );
}

/// A `SnapshotMsg` group of deltas against `tick − offset`, each body written by its closure.
fn deltas(tick: u64, offset: u64, entries: Vec<Entry<'_>>) -> Vec<u8> {
    message(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_varuint(0).unwrap();
        w.write_varuint(1).unwrap();
        w.write_varuint(offset).unwrap();
        w.write_varuint(entries.len() as u64).unwrap();
        let mut prev: Option<u32> = None;
        for (n, write) in &entries {
            let index = n.index();
            w.write_varuint(u64::from(prev.map_or(index, |p| index - p - 1)))
                .unwrap();
            w.write_bits(u64::from(n.generation()), 10).unwrap();
            let mut buf = vec![0u8; 1024];
            let mut body = BitWriter::new(&mut buf);
            write(&mut body);
            w.write_varuint(body.bits_written()).unwrap();
            write(w);
            prev = Some(index);
        }
        w.write_varuint(0).unwrap();
    })
}

#[test]
fn state_before_spawn_is_buffered() {
    let mut raw = RawServer::ready();
    let pos = raw.cid::<Position>();
    let (a, b, c) = (net(5, 0), net(6, 0), net(1, 0));
    let x = |raw: &RawServer, n| {
        let p = raw.proxy(n).unwrap();
        raw.client.world.get::<Position>(p).unwrap().x
    };
    // A full state, then a delta on it, both before the `Spawn`.
    let full = raw.snapshot(chunk(20, vec![(a, Box::new(position(pos, 2.0)))]));
    assert_eq!(raw.step(&[full]).as_ref().unwrap().buffered, 1);
    let delta = raw.snapshot(deltas(
        21,
        1,
        vec![(
            a,
            Box::new(|w: &mut BitWriter<'_>| {
                // One component in the base, changed and present; no additions.
                w.write_bool(true).unwrap();
                w.write_bool(true).unwrap();
                Position { x: 3.0, y: 0.0 }
                    .encode_delta(&Position { x: 2.0, y: 0.0 }, w)
                    .unwrap();
                w.write_bool(false).unwrap();
            }),
        )],
    ));
    let r = raw.step(&[delta]).as_ref().unwrap().clone();
    assert_eq!((r.buffered, r.deltas, r.missing_baseline), (1, 1, 0));
    let spawn_a = raw.events(spawn(15, a, position(pos, 1.0)));
    raw.step(&[spawn_a]).as_ref().unwrap();
    assert!((x(&raw, a) - 3.0).abs() < 0.01);
    // Buffered more than a second (60 ticks) before newer state arrives: dropped.
    let early = raw.snapshot(chunk(30, vec![(b, Box::new(position(pos, 9.0)))]));
    raw.step(&[early]).as_ref().unwrap();
    let spawn_c = raw.events(spawn(31, c, none));
    raw.step(&[spawn_c]).as_ref().unwrap();
    let later = raw.snapshot(chunk(100, vec![(c, Box::new(position(pos, 4.0)))]));
    assert_eq!(raw.step(&[later]).as_ref().unwrap().buffer_dropped, 1);
    let spawn_b = raw.events(spawn(25, b, position(pos, 5.0)));
    raw.step(&[spawn_b]).as_ref().unwrap();
    assert!((x(&raw, b) - 5.0).abs() < 0.01);
}

#[test]
fn an_owner_slot_over_64_bytes_is_refused() {
    let mut raw = RawServer::ready();
    let m = message(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(3, 64).unwrap();
        w.write_varuint(65).unwrap();
        for _ in 0..65 {
            w.write_bits(0, 8).unwrap();
        }
        w.write_varuint(0).unwrap();
        w.write_varuint(0).unwrap();
    });
    let m = raw.snapshot(m);
    assert_eq!(raw.step(&[m]).as_ref().unwrap().malformed, 1);
}

/// No snapshot and no join batch goes to a client before the server's `Hello` to it is acked
/// (TRAN-31 review F1). [`Session::step`] checks it at every send, in every scene; this scene
/// holds a client in that state with the link and checks it from both ends.
///
/// The server's first `Hello` leaves with `Connected`, so the client is let in on a later
/// `Connected` copy alone: the downstream is lost from the client's challenge response, then
/// opened tick by tick until the client is connected and shut again. A `Connected` copy answers
/// each resent response, a tick or a few apart; the `Hello` is resent only on its RTO, near a
/// second with no RTT sample, so the opening carries no `Hello`. The scene asserts that order
/// rather than assuming it. The entity moves every tick, so a snapshot is due at every send.
#[test]
fn no_snapshot_before_the_hello_is_acked() {
    let link = |lose_up: bool, lose_down: bool| {
        let side = |lose: bool| LinkModel {
            loss: if lose {
                LossModel::Random { p: 1.0 }
            } else {
                LossModel::None
            },
            ..LinkModel::default()
        };
        NetConditioner {
            upstream: side(lose_up),
            downstream: side(lose_down),
            seed: 1,
        }
    };
    let mut s = Session::with(1, |_| Some(link(false, false)), |_| {});
    s.record = true;
    let e = s.spawn();
    let step = |s: &mut Session| {
        let x = s.tick as f32;
        s.server.world.insert(e, Position { x, y: 2.0 }).unwrap();
        s.step();
    };
    let snapshots = |s: &Session| {
        s.clients[0]
            .received
            .iter()
            .flatten()
            .filter(|(ch, _)| *ch == s.channels.snapshot.0)
            .count()
    };
    // The challenge reaches the client; from its response on, nothing comes down: `Connected`
    // and the first `Hello` are lost.
    step(&mut s);
    assert_eq!(s.clients[0].endpoint.connected_count(), 0);
    assert!(s.clients[0].endpoint.set_conditioner(&link(false, true)));
    for _ in 0..8 {
        step(&mut s);
    }
    assert_eq!(s.clients[0].endpoint.connected_count(), 0);
    // Open the downstream until a `Connected` copy lets the client in, then shut it.
    assert!(s.clients[0].endpoint.set_conditioner(&link(false, false)));
    for _ in 0..20 {
        step(&mut s);
        if s.clients[0].endpoint.connected_count() == 1 {
            break;
        }
    }
    assert!(s.clients[0].endpoint.set_conditioner(&link(false, true)));
    assert_eq!(s.clients[0].endpoint.connected_count(), 1);
    assert!(
        s.clients[0].core.server_tick().is_none(),
        "the `Hello` came down with the `Connected` copy, at tick {}",
        s.tick
    );
    // The client's `Hello` passes on the server; the server's is unacked.
    for _ in 0..10 {
        step(&mut s);
        if s.server.core.clients().count() == 1 {
            break;
        }
    }
    assert_eq!(s.server.core.clients().count(), 1);
    let conn = s.server_conn(0).unwrap();
    assert_eq!(s.server.core.hello_acked(conn), Some(false));
    // A second of the gate shut, the entity moving.
    for _ in 0..60 {
        step(&mut s);
    }
    assert_eq!(s.server.core.hello_acked(conn), Some(false));
    assert!(s.clients[0].core.server_tick().is_none());
    // The server's resent `Hello` comes down, and the client's acks are lost.
    assert!(s.clients[0].endpoint.set_conditioner(&link(true, false)));
    for _ in 0..240 {
        step(&mut s);
        if s.clients[0].core.server_tick().is_some() {
            break;
        }
    }
    assert!(s.clients[0].core.server_tick().is_some());
    for _ in 0..30 {
        step(&mut s);
    }
    assert_eq!(s.server.core.hello_acked(conn), Some(false));
    assert_eq!(snapshots(&s), 0);
    // The acks go up: the gate opens.
    assert!(s.clients[0].endpoint.set_conditioner(&link(false, false)));
    for _ in 0..60 {
        step(&mut s);
    }
    assert_eq!(s.server.core.hello_acked(conn), Some(true));
    assert!(
        snapshots(&s) >= 30,
        "{} snapshots once the gate opened",
        snapshots(&s)
    );
    s.check_complete().unwrap();
}

#[test]
fn hostile_nacks_are_bounded() {
    let mut s = Session::new(0);
    let entities: Vec<_> = (0..100).map(|_| s.spawn()).collect();
    let mut raw = RawClient::new(&mut s);
    raw.until_connected(&mut s);
    let r = &s.server.registry;
    let h = hello(WIRE_VERSION, r.schema_hash(), r.class_table_hash(), 0, 0);
    raw.send(s.channels.events, &h);
    raw.run(&mut s, 10);
    assert_eq!(s.server.core.clients().count(), 1);
    let nets: Vec<NetEntity> = {
        let mut v: Vec<_> = entities
            .iter()
            .map(|e| s.server.core.net_entity(*e).unwrap())
            .collect();
        v.sort();
        v
    };
    let nack = |tick: u64, list: &[NetEntity], count: u64| {
        message(|w| {
            w.write_bits(6, 8).unwrap();
            w.write_bits(tick, 64).unwrap();
            w.write_varuint(count).unwrap();
            for n in list {
                w.write_bits(u64::from(n.to_bits()), 32).unwrap();
            }
        })
    };
    let mut rng = Rng(9);
    let mut honoured = 0;
    let mut dropped = 0;
    for round in 0..20 {
        // A flood: every entity, in 64-entity nacks, twice.
        for _ in 0..2 {
            for part in nets.chunks(64) {
                raw.send(s.channels.snapshot, &nack(round, part, part.len() as u64));
            }
        }
        // Outside the view, oversized, truncated, empty and random.
        raw.send(s.channels.snapshot, &nack(round, &[net(2_000_000, 0)], 1));
        let big: Vec<NetEntity> = (0..65).map(|i| net(i, 0)).collect();
        raw.send(s.channels.snapshot, &nack(round, &big, 65));
        let mut cut = nack(round, &nets[..10], 10);
        cut.truncate(cut.len() - 3);
        raw.send(s.channels.snapshot, &cut);
        raw.send(s.channels.snapshot, &nack(round, &[], 0));
        let noise: Vec<u8> = (0..(rng.below(60) + 1))
            .map(|_| rng.next_u64() as u8)
            .collect();
        raw.send(s.channels.snapshot, &noise);
        raw.run(&mut s, 1);
        assert!(s.last_send.nacks <= 64, "{:?}", s.last_send);
        honoured += s.last_send.nacks;
        dropped += s.last_send.nacks_dropped;
    }
    assert!(raw.connected());
    assert!(honoured > 0 && dropped > honoured, "{honoured} {dropped}");
}

/// An empty `SnapshotMsg` carrying an owner slot.
fn slot_msg(tick: u64, slot: &[u8]) -> Vec<u8> {
    message(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_varuint(slot.len() as u64).unwrap();
        for &b in slot {
            w.write_bits(u64::from(b), 8).unwrap();
        }
        // No groups, no despawn hints.
        w.write_varuint(0).unwrap();
        w.write_varuint(0).unwrap();
    })
}

#[test]
fn the_newest_slot_in_one_receive_wins() {
    let mut raw = RawServer::ready();
    // Newer first, then older, in the same receive: only the newer is handed over.
    let (newer, older) = (
        raw.snapshot(slot_msg(20, &[2, 2])),
        raw.snapshot(slot_msg(15, &[1])),
    );
    let r = raw.step(&[newer, older]).as_ref().unwrap().clone();
    assert_eq!((r.owner_slots, r.malformed), (1, 0));
    assert_eq!(raw.client.core.take_owner_slot(), Some((20, &[2u8, 2][..])));
    assert_eq!(raw.client.core.take_owner_slot(), None);
    // An older slot in a later receive is not handed over either.
    let older = raw.snapshot(slot_msg(18, &[3]));
    assert_eq!(raw.step(&[older]).as_ref().unwrap().owner_slots, 0);
    assert_eq!(raw.client.core.take_owner_slot(), None);
}

/// R2 of the REPL-05 review: apps whose frames run at 240 Hz over a 60 Hz tick, so three frames
/// in four have no `Tick`. Every RPC reaches a `Tick` system exactly once, both ways.
#[test]
fn rpcs_reach_each_tick_once_on_a_frame_loop_faster_than_the_tick() {
    use common::rpcs::{rpc_builder, Chat, Hint};
    use euc_kernel::FramePhase;
    use euc_replication::RpcInbox;

    let net = LoopbackNet::new();
    let start = NetClock::Simulated { start: START };
    let (server_world, server_endpoint, server_events) = host_parts(true, &net, SERVER_PORT);
    let server_registry = Arc::new(
        rpc_builder()
            .finish(&mut server_world.lock().unwrap())
            .unwrap(),
    );
    let server_host = ReplicationHost::new(
        Arc::clone(&server_world),
        Arc::clone(&server_endpoint),
        Arc::clone(&server_events),
        server_registry,
    )
    .unwrap();
    let (client_world, client_endpoint, client_events) = host_parts(false, &net, 41_000);
    client_endpoint
        .lock()
        .unwrap()
        .connect(START, token_for(1))
        .unwrap();
    let client_registry = Arc::new(
        rpc_builder()
            .finish(&mut client_world.lock().unwrap())
            .unwrap(),
    );
    let client_host = ReplicationHost::new(
        Arc::clone(&client_world),
        Arc::clone(&client_endpoint),
        Arc::clone(&client_events),
        client_registry,
    )
    .unwrap();
    let desc = AppDesc {
        tick_rate: 60,
        ..AppDesc::default()
    };

    let mut server_app = App::new(desc).unwrap();
    server_app
        .add_plugin(&TransportPlugin::new(
            Arc::clone(&server_endpoint),
            server_events,
            start,
        ))
        .unwrap();
    let server_plugin = ReplicationPlugin::new(NetRole::DedicatedServer, server_host).unwrap();
    server_app.add_plugin(&server_plugin).unwrap();
    let mut client_app = App::new(desc).unwrap();
    client_app
        .add_plugin(&TransportPlugin::new(client_endpoint, client_events, start))
        .unwrap();
    let client_plugin = ReplicationPlugin::new(NetRole::Client, client_host).unwrap();
    client_app.add_plugin(&client_plugin).unwrap();

    // Gameplay: a `Tick` system on each side that reads its inbox.
    let chats = Arc::new(Mutex::new(Vec::new()));
    let hints = Arc::new(Mutex::new(Vec::new()));
    let (seen, world) = (Arc::clone(&chats), Arc::clone(&server_world));
    server_app
        .frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "test.chats", move |_| {
            if let Some(inbox) = world.lock().unwrap().resource::<RpcInbox<Chat>>() {
                seen.lock()
                    .unwrap()
                    .extend(inbox.received().iter().map(|r| r.rpc.seq));
            }
        });
    let (seen, world) = (Arc::clone(&hints), Arc::clone(&client_world));
    client_app
        .frame_loop_mut()
        .add_phase_callback(FramePhase::Tick, 0, "test.hints", move |_| {
            if let Some(inbox) = world.lock().unwrap().resource::<RpcInbox<Hint>>() {
                seen.lock()
                    .unwrap()
                    .extend(inbox.received().iter().map(|r| r.rpc.id));
            }
        });

    let server = server_plugin.server().unwrap();
    let client = client_plugin.client().unwrap();
    let (mut sent_chats, mut sent_hints) = (Vec::new(), Vec::new());
    for frame in 0..1_200u16 {
        let sending = (60..1_000).contains(&frame);
        if sending && frame % 3 == 0 {
            let seq = frame;
            if client.lock().unwrap().send_rpc(Chat { seq }).is_ok() {
                sent_chats.push(seq);
            }
        }
        if sending && frame % 5 == 0 {
            let conn = server_endpoint
                .lock()
                .unwrap()
                .connections()
                .find(|c| c.is_connected())
                .map(|c| c.id());
            if let Some(conn) = conn
                && server
                    .lock()
                    .unwrap()
                    .send_rpc_to(conn, Hint { id: frame })
                    .is_ok()
            {
                sent_hints.push(frame);
            }
        }
        client_app.step_frames(1, 1.0 / 240.0);
        server_app.step_frames(1, 1.0 / 240.0);
    }
    assert!(sent_chats.len() > 200 && sent_hints.len() > 150);
    assert_eq!(*chats.lock().unwrap(), sent_chats);
    assert_eq!(*hints.lock().unwrap(), sent_hints);
}

/// A file a recording's writer thread fills.
#[derive(Clone, Default)]
struct ReplayFile(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for ReplayFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// REPL-09: the plugin records when `repl.replay.enabled` is on and the host has inserted a
/// `ReplayRequest`, and in no other case. Returns the recording's ticks and the file.
fn plugin_recording(enabled: bool, sink: bool, late: bool) -> (Option<u64>, Vec<u8>) {
    use euc_replication::{ReplayDesc, ReplayRequest, ReplicationConfig, WhenBehind};
    let net = LoopbackNet::new();
    let (world, endpoint, events) = host_parts(true, &net, SERVER_PORT);
    let registry = Arc::new(builder().finish(&mut world.lock().unwrap()).unwrap());
    let class = registry.class("pawn").unwrap();
    let host = ReplicationHost::new(
        Arc::clone(&world),
        Arc::clone(&endpoint),
        Arc::clone(&events),
        registry,
    )
    .unwrap();
    let mut app = App::new(AppDesc {
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    let start = NetClock::Simulated { start: START };
    app.add_plugin(&TransportPlugin::new(endpoint, events, start))
        .unwrap();
    let config = ReplicationConfig::from_settings(|key| {
        (key == "repl.replay.enabled").then_some(euc_reflect::settings::SettingValue::Bool(enabled))
    });
    assert_eq!(config.replay_enabled, enabled);
    let plugin = ReplicationPlugin::new(NetRole::DedicatedServer, host)
        .unwrap()
        .with_config(config);
    app.add_plugin(&plugin).unwrap();
    let file = ReplayFile::default();
    let insert = |world: &Arc<Mutex<World>>| {
        let mut d = ReplayDesc::new(77);
        d.when_behind = WhenBehind::Wait;
        world
            .lock()
            .unwrap()
            .insert_resource(ReplayRequest::new(d, file.clone()));
    };
    if sink && !late {
        insert(&world);
    }
    {
        let mut w = world.lock().unwrap();
        let e = w.spawn();
        let rep = euc_replication::NetReplicate {
            class,
            template: None,
        };
        w.insert(e, rep).unwrap();
        w.insert(e, Position { x: 1.0, y: 2.0 }).unwrap();
    }
    app.step_frames(30, 1.0 / 60.0);
    if sink && late {
        // A sink the host inserts after the first sends is still taken.
        assert!(plugin
            .server()
            .unwrap()
            .lock()
            .unwrap()
            .replay_status()
            .is_none());
        insert(&world);
    }
    app.step_frames(30, 1.0 / 60.0);
    let server = plugin.server().unwrap();
    let ticks = server
        .lock()
        .unwrap()
        .finish_replay()
        .map(|m| m.unwrap().ticks);
    let bytes = file.0.lock().unwrap().clone();
    (ticks, bytes)
}

/// An app with a dedicated server recording a replay to a file of its own, 90 frames in:
/// the app, the plugin, the file and the registry.
fn recording_server_app() -> (
    App,
    ReplicationPlugin,
    ReplayFile,
    Arc<euc_replication::ReplicationRegistry>,
) {
    use euc_replication::{ReplayDesc, ReplayRequest, WhenBehind};
    let net = LoopbackNet::new();
    let (world, endpoint, events) = host_parts(true, &net, SERVER_PORT);
    let registry = Arc::new(builder().finish(&mut world.lock().unwrap()).unwrap());
    let class = registry.class("pawn").unwrap();
    let host = ReplicationHost::new(
        Arc::clone(&world),
        Arc::clone(&endpoint),
        Arc::clone(&events),
        Arc::clone(&registry),
    )
    .unwrap();
    let mut app = App::new(AppDesc {
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    let start = NetClock::Simulated { start: START };
    app.add_plugin(&TransportPlugin::new(endpoint, events, start))
        .unwrap();
    let plugin = ReplicationPlugin::new(NetRole::DedicatedServer, host).unwrap();
    app.add_plugin(&plugin).unwrap();
    let file = ReplayFile::default();
    {
        let mut w = world.lock().unwrap();
        let mut d = ReplayDesc::new(78);
        d.when_behind = WhenBehind::Wait;
        w.insert_resource(ReplayRequest::new(d, file.clone()));
        let e = w.spawn();
        let rep = euc_replication::NetReplicate {
            class,
            template: None,
        };
        w.insert(e, rep).unwrap();
        w.insert(e, Position { x: 1.0, y: 2.0 }).unwrap();
    }
    app.step_frames(90, 1.0 / 60.0);
    assert!(plugin
        .server()
        .unwrap()
        .lock()
        .unwrap()
        .replay_status()
        .is_some());
    (app, plugin, file, registry)
}

/// REPL-30: a session ended by dropping its app (with the plugin that made the server) leaves
/// a file with its last chunk and its index, which opens without being `recovered`.
#[test]
fn a_recording_is_finished_when_the_app_shuts_down() {
    use euc_replication::{ReplayReader, ReplaySource};
    let (app, plugin, file, registry) = recording_server_app();
    // The session ends: nothing calls `finish_replay`.
    drop(app);
    drop(plugin);
    let bytes = file.0.lock().unwrap().clone();
    let reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry).unwrap();
    assert!(!reader.recovered(), "the index was written");
}

/// KERN-27: the plugin's shutdown hook finishes the recording when the app shuts down, while
/// the server is still alive, so its drop is left nothing to do; the drop stays the backstop
/// for an exit that runs no hook.
#[test]
fn a_recording_is_finished_by_the_shutdown_hook_not_the_drop() {
    use euc_replication::{ReplayReader, ReplaySource};
    let (mut app, plugin, file, registry) = recording_server_app();
    let ran = app.shutdown();
    assert!(ran.contains(&REPLICATION_PLUGIN), "{ran:?}");
    let server = plugin.server().unwrap();
    assert!(
        server.lock().unwrap().replay_status().is_none(),
        "the hook ended the recording"
    );
    // The app and the server are still alive: the file is whole already.
    let bytes = file.0.lock().unwrap().clone();
    let reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry).unwrap();
    assert!(!reader.recovered(), "the index was written by the hook");
    drop(app);
}

/// KERN-27: the drop backstop still finishes a recording when no shutdown hook ran, as when
/// a panic unwinds through the app.
#[test]
fn a_recording_left_by_a_panic_is_finished_by_the_drop() {
    use euc_replication::{ReplayReader, ReplaySource};
    let (app, plugin, file, registry) = recording_server_app();
    let server = plugin.server().unwrap();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _app = app;
        let _plugin = plugin;
        panic!("the session failed");
    }));
    assert!(unwound.is_err());
    // The app ran no hook: the server still records until its last owner drops it.
    assert!(server.lock().unwrap().replay_status().is_some());
    drop(server);
    let bytes = file.0.lock().unwrap().clone();
    let reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry).unwrap();
    assert!(!reader.recovered(), "the index was written by the drop");
}

/// A replay file whose writes wait while its gate is shut.
#[derive(Clone, Default)]
struct GatedFile(Arc<(Mutex<bool>, std::sync::Condvar)>);

impl GatedFile {
    fn shut(&self, shut: bool) {
        *self.0 .0.lock().unwrap() = shut;
        self.0 .1.notify_all();
    }
}

impl std::io::Write for GatedFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let (shut, open) = &*self.0;
        let _guard = open.wait_while(shut.lock().unwrap(), |shut| *shut).unwrap();
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// REPL-30: finishing waits for the writer only as long as it is told to. A writer stuck in its
/// sink is reported as an error and left to end on its own.
#[test]
fn a_stuck_replay_writer_is_reported_not_waited_on() {
    use euc_replication::{ReplayDesc, ReplayRequest, ReplicationError, WhenBehind};
    let net = LoopbackNet::new();
    let (world, endpoint, events) = host_parts(true, &net, SERVER_PORT);
    let registry = Arc::new(builder().finish(&mut world.lock().unwrap()).unwrap());
    let host = ReplicationHost::new(
        Arc::clone(&world),
        Arc::clone(&endpoint),
        Arc::clone(&events),
        registry,
    )
    .unwrap();
    let mut app = App::new(AppDesc {
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    let start = NetClock::Simulated { start: START };
    app.add_plugin(&TransportPlugin::new(endpoint, events, start))
        .unwrap();
    let plugin = ReplicationPlugin::new(NetRole::DedicatedServer, host).unwrap();
    app.add_plugin(&plugin).unwrap();
    let file = GatedFile::default();
    let mut d = ReplayDesc::new(79);
    d.when_behind = WhenBehind::Wait;
    world
        .lock()
        .unwrap()
        .insert_resource(ReplayRequest::new(d, file.clone()));
    app.step_frames(30, 1.0 / 60.0);
    file.shut(true);
    let server = plugin.server().unwrap();
    let finished = server
        .lock()
        .unwrap()
        .finish_replay_within(Some(std::time::Duration::from_millis(50)));
    match finished {
        Some(Err(ReplicationError::ReplayIo(why))) => {
            assert!(why.contains("did not finish within 50 ms"), "{why}")
        }
        other => panic!("{other:?}"),
    }
    // The detached writer ends once its sink lets it.
    file.shut(false);
}

#[test]
fn the_plugin_records_only_with_the_setting_on_and_a_sink() {
    let (ticks, bytes) = plugin_recording(true, true, false);
    assert_eq!(ticks, Some(60));
    assert_eq!(&bytes[..4], b"MRPL");
    let (ticks, bytes) = plugin_recording(true, true, true);
    assert_eq!(ticks, Some(30));
    assert_eq!(&bytes[..4], b"MRPL");
    // The setting off: the sink is left alone and nothing is written.
    assert_eq!(plugin_recording(false, true, false), (None, Vec::new()));
    // The setting on and no sink: nothing is recorded, and nothing fails.
    assert_eq!(plugin_recording(true, false, false), (None, Vec::new()));
}

/// Both ends refuse the other for a setting that they have otherwise, and name it; what only one tells of is let be (NETC-59).
#[test]
fn a_setting_that_differs_is_refused_by_name() {
    fn some(_: &World, out: &mut Vec<AgreedSetting>) {
        for (name, value) in [("game.alone", "1"), ("game.rules", "2")] {
            out.push(AgreedSetting {
                name: name.into(),
                value: value.into(),
            });
        }
    }
    let with = |mut hello: Vec<u8>, value: &str| {
        assert_eq!(hello.pop(), Some(0));
        hello.push(1);
        for text in ["game.rules", value] {
            hello.push(text.len() as u8);
            hello.extend_from_slice(text.as_bytes());
        }
        hello
    };
    for (value, is_let_in) in [("2", true), ("3", false)] {
        let mut raw = RawServer::new();
        AgreedSettings::add_to(&mut raw.client.world, some);
        let m = raw.events(with(raw.good_hello(), value));
        let got = raw.step(&[m]);
        assert_eq!(got.is_ok(), is_let_in, "{got:?}");
        if let Err(e) = got {
            let why = "the setting `game.rules` is `2` here and `3` at the other end";
            assert_eq!(e.to_string(), why);
        }
        let named = raw.client.core.setting_mismatch().map(|m| &*m.name);
        assert_eq!(named, (!is_let_in).then_some("game.rules"));

        let mut s = Session::new(0);
        AgreedSettings::add_to(&mut s.server.world, some);
        let r = &s.server.registry;
        let hello = hello(WIRE_VERSION, r.schema_hash(), r.class_table_hash(), 0, 0);
        let mut raw = RawClient::new(&mut s);
        raw.until_connected(&mut s);
        raw.send(s.channels.events, &with(hello, value));
        raw.run(&mut s, 5);
        assert_eq!(raw.connected(), is_let_in, "{value}");
    }
}
