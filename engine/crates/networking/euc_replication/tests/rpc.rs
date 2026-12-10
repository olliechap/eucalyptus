//! RPCs end to end (REPL-05): delivery on loopback, the client's limiter, the server's checks
//! against a malicious client, and the client's against a bad server.

mod common;

use common::rpcs::*;
use common::*;
use euc_ecs::{Resource, World};
use euc_replication::{
    rpc, NetEntity, ReplicationError, RpcInbox, RpcRejectReason, RpcRejections, MAX_QUEUED_RPCS,
};
use euc_transport::{ChannelId, ConnectionId, DisconnectReason, NetCodec};

/// Builds one case's message: whether it goes reliable, and its bytes.
type MakeMessage = Box<dyn Fn(&Session) -> (bool, Vec<u8>)>;

fn session(clients: usize) -> Session {
    let mut s = Session::with_builder(clients, |_| None, &rpc_builder());
    s.connect_all();
    s
}

fn id_of<R: euc_replication::Rpc>(s: &Session) -> u16 {
    s.server.registry.rpc_id::<R>().unwrap()
}

/// What the server's inbox for `R` holds now: this tick's arrivals.
fn server_inbox<R: euc_replication::Rpc + Clone>(s: &Session) -> Vec<(ConnectionId, R, u64)> {
    s.server
        .world
        .resource::<RpcInbox<R>>()
        .map(|i| {
            i.received()
                .iter()
                .map(|r| (r.from, r.rpc.clone(), r.tick))
                .collect()
        })
        .unwrap_or_default()
}

fn client_inbox<R: euc_replication::Rpc + Clone>(
    s: &Session,
    i: usize,
) -> Vec<(R, u64, Option<NetEntity>)> {
    s.clients[i]
        .world
        .resource::<RpcInbox<R>>()
        .map(|i| {
            i.received()
                .iter()
                .map(|r| (r.rpc.clone(), r.tick, r.about))
                .collect()
        })
        .unwrap_or_default()
}

fn rejections(s: &Session) -> Vec<(ConnectionId, &'static str, RpcRejectReason, bool)> {
    s.server
        .world
        .resource::<RpcRejections>()
        .map(|r| {
            r.rejected()
                .iter()
                .map(|r| (r.from, r.rpc, r.reason, r.disconnected))
                .collect()
        })
        .unwrap_or_default()
}

/// Sends `bytes` from client `i`'s endpoint, past its replication core.
fn raw_send(s: &mut Session, i: usize, channel: ChannelId, bytes: &[u8]) {
    let conn = s.clients[i].endpoint.connections_mut().next().unwrap();
    conn.send(channel, bytes).unwrap();
}

#[derive(Default)]
struct Seen(Vec<(u64, u16, u64)>);
impl Resource for Seen {}

#[test]
fn reliable_rpcs_arrive_once_in_order_and_gameplay_reads_them_on_their_tick() {
    let mut s = session(2);
    s.simulate = true;
    s.server.world.insert_resource(Seen::default());
    // A gameplay system on the server: each `Chat` it sees, with the tick it ran on.
    s.server.world.add_system("read chat", |w: &mut World| {
        let tick = w.resource::<SessionTick>().unwrap().0;
        let got: Vec<(u16, u64)> = w
            .resource::<RpcInbox<Chat>>()
            .map(|i| i.received().iter().map(|r| (r.rpc.seq, r.tick)).collect())
            .unwrap_or_default();
        let seen = w.resource_mut::<Seen>().unwrap();
        for (seq, at) in got {
            seen.0.push((tick, seq, at));
        }
    });
    for seq in 0..10u16 {
        s.clients[0].core.send_rpc(Chat { seq }).unwrap();
        if seq % 3 == 0 {
            s.clients[0]
                .core
                .send_rpc(Chat { seq: 1000 + seq })
                .unwrap();
        }
        s.step();
    }
    s.run(3);
    let seen = &s.server.world.resource::<Seen>().unwrap().0;
    let seqs: Vec<u16> = seen.iter().map(|(_, seq, _)| *seq).collect();
    let mut expected = Vec::new();
    for seq in 0..10u16 {
        expected.push(seq);
        if seq % 3 == 0 {
            expected.push(1000 + seq);
        }
    }
    assert_eq!(seqs, expected, "once each, in order");
    // Received on tick N, read by gameplay on tick N.
    for (ran, _, at) in seen {
        assert_eq!(ran, at);
    }
    // The function form, and who sent it.
    s.clients[1].core.send_rpc(Spray { count: 7 }).unwrap();
    s.step();
    let got = server_inbox::<Spray>(&s);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, s.server_conn(1).unwrap());
    assert_eq!(got[0].1.clone().call(), 7);
    // The next receive empties the inbox.
    s.step();
    assert!(server_inbox::<Spray>(&s).is_empty());
    assert_eq!(s.server.core.rpc_stats().rejected(), 0);
}

#[test]
fn unreliable_rpcs_arrive_under_no_loss() {
    let mut s = session(1);
    let mut got = Vec::new();
    for pitch in [-90i16, -3, 0, 45, 90] {
        s.clients[0].core.send_rpc(Aim { pitch }).unwrap();
        s.step();
        got.extend(server_inbox::<Aim>(&s).into_iter().map(|(_, a, _)| a.pitch));
    }
    assert_eq!(got, [-90, -3, 0, 45, 90]);
}

#[test]
fn to_client_reaches_only_its_client_and_multicast_only_clients_holding_the_entity() {
    let mut s = session(3);
    let e = s.spawn();
    s.run(3);
    let net = s.server.core.net_entity(e).unwrap();
    let to = s.server_conn(1).unwrap();
    s.server.core.send_rpc_to(to, Hint { id: 5 }).unwrap();
    s.server.core.send_rpc_to(to, Ping { n: 9 }).unwrap();
    s.server.core.multicast(net, Wave { id: 1 }).unwrap();
    s.step();
    let tick = s.tick;
    for i in 0..3 {
        let hints = client_inbox::<Hint>(&s, i);
        let pings = client_inbox::<Ping>(&s, i);
        if i == 1 {
            assert_eq!(hints, [(Hint { id: 5 }, tick - 1, None)]);
            assert_eq!(pings, [(Ping { n: 9 }, tick - 1, None)]);
        } else {
            assert!(hints.is_empty() && pings.is_empty(), "client {i}");
        }
        assert_eq!(
            client_inbox::<Wave>(&s, i),
            [(Wave { id: 1 }, tick - 1, Some(net))],
            "client {i} holds the entity"
        );
    }
    // An entity no client holds, and one despawned this tick: no client gets either.
    let gone = s.spawn();
    s.run(3);
    let gone_net = s.server.core.net_entity(gone).unwrap();
    s.server.world.despawn(gone).unwrap();
    s.server.core.multicast(gone_net, Wave { id: 2 }).unwrap();
    s.server
        .core
        .multicast(NetEntity::from_bits(0x3ff_fff0), Wave { id: 3 })
        .unwrap();
    s.run(2);
    for i in 0..3 {
        assert!(s.clients[i]
            .world
            .resource::<RpcInbox<Wave>>()
            .unwrap()
            .is_empty());
    }
    // A client that joins later gets a multicast only once it holds the entity.
    let late = s.add_client_with(None, &rpc_builder());
    s.server.core.multicast(net, Wave { id: 4 }).unwrap();
    s.step();
    assert!(client_inbox::<Wave>(&s, late).is_empty());
    s.connect_all();
    s.run(2);
    s.server.core.multicast(net, Wave { id: 5 }).unwrap();
    s.step();
    assert_eq!(client_inbox::<Wave>(&s, late)[0].0, Wave { id: 5 });
}

/// One malicious message from client 1: the rejection the server records for it, then whether
/// the client is gone, while client 0's RPCs still arrive.
fn attack(
    build: impl FnOnce(&Session) -> (bool, Vec<u8>),
) -> (
    Session,
    Vec<(ConnectionId, &'static str, RpcRejectReason, bool)>,
) {
    let mut s = session(2);
    let (reliable, bytes) = build(&s);
    let channel = if reliable {
        s.channels.events
    } else {
        s.channels.rpc_unreliable
    };
    raw_send(&mut s, 1, channel, &bytes);
    s.step();
    let rejected = rejections(&s);
    // The server goes on, and the honest client's RPCs arrive.
    s.clients[0].core.send_rpc(Chat { seq: 1 }).unwrap();
    s.run(3);
    let mut seen = 0;
    for _ in 0..3 {
        s.clients[0].core.send_rpc(Chat { seq: 2 }).unwrap();
        s.step();
        seen += server_inbox::<Chat>(&s).len();
    }
    assert_eq!(seen, 3, "the honest client's RPCs still arrive");
    assert!(s.server_conn(0).is_some());
    (s, rejected)
}

#[test]
fn protocol_errors_are_rejected_counted_and_disconnect() {
    let chat = |s: &Session| id_of::<Chat>(s);
    let cases: Vec<(&str, MakeMessage, &str, RpcRejectReason)> = vec![
        (
            "an unknown id",
            Box::new(|_| {
                (
                    true,
                    rpc_message(0, 999, None, |w| w.write_bits(0, 16).unwrap()),
                )
            }),
            "unknown",
            RpcRejectReason::UnknownRpc,
        ),
        (
            "a server-only id",
            Box::new(|s| {
                let id = id_of::<Hint>(s);
                (
                    true,
                    rpc_message(0, id, None, |w| w.write_bits(5, 16).unwrap()),
                )
            }),
            "rpc::common::rpcs::Hint",
            RpcRejectReason::WrongDirection,
        ),
        (
            "a multicast id",
            Box::new(|s| {
                let id = id_of::<Wave>(s);
                (
                    true,
                    rpc_message(0, id, None, |w| w.write_bits(5, 8).unwrap()),
                )
            }),
            "rpc::common::rpcs::Wave",
            RpcRejectReason::WrongDirection,
        ),
        (
            "an oversize payload",
            Box::new(move |s| {
                let id = chat(s);
                (
                    true,
                    rpc_message(0, id, None, |w| {
                        for _ in 0..1100 {
                            w.write_bits(0, 8).unwrap();
                        }
                    }),
                )
            }),
            "rpc::common::rpcs::Chat",
            RpcRejectReason::Oversize,
        ),
        (
            "an out-of-range value",
            Box::new(|s| {
                let id = id_of::<Aim>(s);
                // 255 in `pitch`'s 8 bits: past -90..=90.
                (
                    false,
                    rpc_message(0, id, None, |w| w.write_bits(255, 8).unwrap()),
                )
            }),
            "rpc::common::rpcs::Aim",
            RpcRejectReason::Malformed,
        ),
        (
            "trailing garbage",
            Box::new(move |s| {
                let id = chat(s);
                (
                    true,
                    rpc_message(0, id, None, |w| {
                        w.write_bits(1, 16).unwrap();
                        w.write_bits(0xff, 8).unwrap();
                    }),
                )
            }),
            "rpc::common::rpcs::Chat",
            RpcRejectReason::Malformed,
        ),
        (
            "a set padding bit",
            Box::new(|s| {
                let id = id_of::<Reload>(s);
                // `slot` takes 2 bits; the next one is set.
                (
                    true,
                    rpc_message(0, id, None, |w| w.write_bits(0b100, 3).unwrap()),
                )
            }),
            "rpc::common::rpcs::Reload",
            RpcRejectReason::Malformed,
        ),
        (
            "a truncated payload",
            Box::new(move |s| {
                let id = chat(s);
                (
                    true,
                    rpc_message(0, id, None, |w| w.write_bits(1, 8).unwrap()),
                )
            }),
            "rpc::common::rpcs::Chat",
            RpcRejectReason::Malformed,
        ),
        (
            "a reliable RPC on the unreliable channel",
            Box::new(move |s| {
                let id = chat(s);
                (
                    false,
                    rpc_message(0, id, None, |w| w.write_bits(1, 16).unwrap()),
                )
            }),
            "rpc::common::rpcs::Chat",
            RpcRejectReason::Malformed,
        ),
        (
            "a header cut short",
            Box::new(|_| (true, vec![8, 0, 0])),
            "unknown",
            RpcRejectReason::Malformed,
        ),
    ];
    for (what, build, name, reason) in cases {
        let (s, rejected) = attack(build);
        let from = rejected.first().map(|r| r.0);
        assert_eq!(rejected.len(), 1, "{what}: {rejected:?}");
        assert_eq!(rejected[0].1, name, "{what}");
        assert_eq!(rejected[0].2, reason, "{what}");
        assert!(rejected[0].3, "{what}: a protocol error disconnects");
        assert!(from.is_some());
        assert!(s.server_conn(1).is_none(), "{what}: disconnected");
        let totals = s.server.world.resource::<RpcRejections>().unwrap().totals();
        assert!(
            !totals.contains_key(&from.unwrap()),
            "{what}: the client's totals went with it"
        );
        let stats = s.server.core.rpc_stats();
        assert_eq!(stats.disconnects, 1, "{what}");
        assert_eq!(stats.rejected(), 1, "{what}");
        assert_eq!(stats.accepted, 4, "{what}: the honest client's");
    }
}

#[test]
fn a_server_kind_from_a_client_disconnects_it() {
    // Spawn, Despawn, EventState and Ownership, each a well-formed-looking server message.
    for kind in [2u64, 3, 4, 7] {
        let (s, rejected) = attack(|_| {
            (
                true,
                message(|w| {
                    w.write_bits(kind, 8).unwrap();
                    w.write_bits(1, 64).unwrap();
                    w.write_bits(1, 32).unwrap();
                }),
            )
        });
        assert!(rejected.is_empty(), "not an RPC rejection");
        assert!(s.server_conn(1).is_none(), "kind {kind}");
    }
}

/// REPL-42 ruling, condition 3 (`reviews/p4m-repl42-burst-ruling.md`): a client that bypasses
/// its own limiter gets exactly the server's burst through at once, and no more than its rate
/// over time. `Reload` is 4 a second.
#[test]
fn a_flooder_gets_the_burst_once_and_then_the_rate() {
    let r = 4u64;
    let w = u64::from(euc_replication::SERVER_BURST_SECONDS);
    let mut s = session(1);
    let events = s.channels.events;
    let id = id_of::<Reload>(&s);
    let reload = rpc_message(0, id, None, |w| w.write_bits(1, 2).unwrap());
    // 4r in one tick: 3r delivered, r refused.
    for _ in 0..4 * r {
        raw_send(&mut s, 0, events, &reload);
    }
    s.step();
    assert_eq!(server_inbox::<Reload>(&s).len() as u64, w * r);
    let stats = s.server.core.rpc_stats();
    assert_eq!((stats.accepted, stats.rate_limited), (w * r, r));

    // Then 2r a second for 10 s, from a fresh session: at most r × 10 + 3r get through.
    let mut s = session(1);
    let (mut accepted, n) = (0u64, 10u64);
    for tick in 0..60 * n {
        // Two every 15 ticks: 8 a second.
        if tick % 15 == 0 {
            raw_send(&mut s, 0, events, &reload);
            raw_send(&mut s, 0, events, &reload);
        }
        s.step();
        accepted += server_inbox::<Reload>(&s).len() as u64;
    }
    for _ in 0..10 {
        s.step();
        accepted += server_inbox::<Reload>(&s).len() as u64;
    }
    assert!(accepted <= r * n + w * r, "{accepted} accepted");
    assert!(
        accepted >= r * n,
        "{accepted} accepted: the rate itself passes"
    );
    assert!(s.server_conn(0).is_some(), "a flood never disconnects");
}

#[test]
fn a_flood_and_a_validator_refusal_never_disconnect() {
    let mut s = session(2);
    let events = s.channels.events;
    let id = id_of::<Reload>(&s);
    let reload = |slot: u64| rpc_message(0, id, None, move |w| w.write_bits(slot, 2).unwrap());
    // Forty in one tick, past the client's own limiter: the server's burst of twelve passes.
    // Of the 28 refused, the first 16 are recorded and every one is counted.
    for _ in 0..40 {
        raw_send(&mut s, 1, events, &reload(1));
    }
    s.step();
    assert_eq!(server_inbox::<Reload>(&s).len(), 12);
    let rejected = rejections(&s);
    assert_eq!(rejected.len(), euc_replication::MAX_RECORDED_REJECTIONS);
    assert!(rejected
        .iter()
        .all(|r| r.2 == RpcRejectReason::RateLimited && !r.3));
    // The validator's refusal, once the bucket has refilled.
    s.run(30);
    raw_send(&mut s, 1, events, &reload(3));
    s.step();
    assert_eq!(
        rejections(&s),
        [(
            s.server_conn(1).unwrap(),
            "rpc::common::rpcs::Reload",
            RpcRejectReason::Invalid("slot 3 is empty"),
            false
        )]
    );
    s.run(5);
    assert!(s.server_conn(1).is_some(), "still connected");
    let stats = s.server.core.rpc_stats();
    assert_eq!(
        (
            stats.accepted,
            stats.rate_limited,
            stats.invalid,
            stats.disconnects
        ),
        (12, 28, 1, 0)
    );
    let reload_count = stats
        .by_rpc
        .iter()
        .find(|c| c.name.ends_with("::Reload"))
        .unwrap();
    assert_eq!((reload_count.accepted, reload_count.rejected), (12, 29));
    // The per-client totals count every refusal, past the sixteen listed (ACHT-04).
    let conn = s.server_conn(1).unwrap();
    let totals = s.server.world.resource::<RpcRejections>().unwrap().totals()[&conn];
    assert_eq!(
        (totals.protocol, totals.rate_limited, totals.invalid),
        (0, 28, 1)
    );
    // An honest client keeps sending.
    s.clients[1].core.send_rpc(Reload { slot: 0 }).unwrap();
    s.step();
    assert_eq!(server_inbox::<Reload>(&s).len(), 1);
}

#[test]
fn the_client_limiter_refuses_locally_and_the_server_never_drops_an_honest_rpc() {
    let mut s = session(1);
    for _ in 0..4 {
        s.clients[0].core.send_rpc(Reload { slot: 1 }).unwrap();
    }
    assert!(matches!(
        s.clients[0].core.send_rpc(Reload { slot: 1 }),
        Err(ReplicationError::RpcRateLimited { .. })
    ));
    // A client that sends whenever its limiter allows, for four seconds.
    let mut sent = 4;
    let mut received = 0;
    for _ in 0..240 {
        s.step();
        received += server_inbox::<Reload>(&s).len();
        while s.clients[0].core.send_rpc(Reload { slot: 1 }).is_ok() {
            sent += 1;
        }
    }
    s.step();
    received += server_inbox::<Reload>(&s).len();
    assert_eq!(s.server.core.rpc_stats().rate_limited, 0);
    assert_eq!(received, sent);
    // The burst, then four a second.
    assert!((4 + 15..=4 + 17).contains(&sent), "{sent}");
}

/// How many `Reload`s a client sending whenever its limiter allows gets queued over `ticks`, with
/// `extra` more `receive` calls (empty, as in frames with no tick) after each step.
fn sends_at_the_limit(s: &mut Session, ticks: usize, extra: usize) -> (usize, usize) {
    let (mut sent, mut received) = (0, 0);
    for _ in 0..ticks {
        s.step();
        received += server_inbox::<Reload>(s).len();
        for _ in 0..extra {
            let c = &mut s.clients[0];
            c.core
                .receive(
                    &mut c.world,
                    &mut c.endpoint,
                    &euc_transport::TransportEvents::default(),
                )
                .unwrap();
        }
        while s.clients[0].core.send_rpc(Reload { slot: 1 }).is_ok() {
            sent += 1;
        }
    }
    (sent, received)
}

#[test]
fn a_client_receiving_every_frame_sends_no_faster() {
    // Four `receive`s a tick, as a 240 Hz client of a 60 Hz server makes: the same count as
    // one, since the limiter refills by the server's tick.
    let mut once = session(1);
    let mut often = session(1);
    let a = sends_at_the_limit(&mut once, 240, 0).0;
    let b = sends_at_the_limit(&mut often, 240, 3).0;
    assert_eq!(a, b);
    assert!((4 + 15..=4 + 17).contains(&b), "{b}");
    assert_eq!(often.server.core.rpc_stats().rate_limited, 0);
}

fn jittery(seed: u64, loss: f32) -> euc_transport::NetConditioner {
    euc_transport::NetConditioner::symmetric(
        euc_transport::LinkModel {
            latency_ms: 30.0,
            jitter: euc_transport::JitterModel::Normal { sigma_ms: 8.0 },
            loss: euc_transport::LossModel::Random { p: loss },
            ..euc_transport::LinkModel::default()
        },
        seed,
    )
}

#[test]
fn an_honest_client_at_its_limit_is_never_rate_limited_over_a_jittery_lossy_link() {
    for seed in 0..6u64 {
        for loss in [0.0, 0.1] {
            let mut s = Session::with_builder(1, |_| Some(jittery(seed, loss)), &rpc_builder());
            s.connect_all();
            s.run(30);
            let (sent, _) = sends_at_the_limit(&mut s, 600, 0);
            s.run(120);
            assert!(sent > 40, "seed {seed}, loss {loss}: {sent}");
            assert_eq!(
                s.server.core.rpc_stats().rate_limited,
                0,
                "seed {seed}, loss {loss}"
            );
        }
    }
}

#[test]
fn a_reliable_multicast_behind_backpressure_waits_in_order() {
    let mut s = Session::with_builder_tweaked(
        2,
        |_| None,
        |d| d.config.reliable_unacked_cap = 2 * 1024,
        &rpc_builder(),
    );
    s.connect_all();
    let e = s.spawn();
    s.run(5);
    let net = s.server.core.net_entity(e).unwrap();
    let to = s.server_conn(0).unwrap();
    // Three near-1 KB reliable RPCs to client 0 fill its unacked window, then five multicasts.
    for _ in 0..3 {
        s.server.core.send_rpc_to(to, Download(Words(120))).unwrap();
    }
    for id in 1..=5 {
        s.server.core.multicast(net, Wave { id }).unwrap();
    }
    let mut waves = [Vec::new(), Vec::new()];
    let mut downloads = 0;
    for _ in 0..20 {
        s.step();
        assert_eq!(s.last_send.rpcs_dropped, 0);
        downloads += client_inbox::<Download>(&s, 0).len();
        for (i, w) in waves.iter_mut().enumerate() {
            w.extend(client_inbox::<Wave>(&s, i).into_iter().map(|x| x.0.id));
        }
        assert!(
            waves[0].is_empty() || downloads == 3,
            "a multicast overtook a blocked RPC"
        );
    }
    assert_eq!(downloads, 3);
    assert_eq!(waves, [vec![1, 2, 3, 4, 5], vec![1, 2, 3, 4, 5]]);
}

/// VOX-08d: `queued_rpcs` is the client's queue as the next send finds it: `ToClient` RPCs, and
/// the reliable multicast copies backpressure held back; `None` for a connection that is not a
/// client. Reading it changes nothing.
#[test]
fn queued_rpcs_counts_the_queue() {
    let mut s = Session::with_builder_tweaked(
        2,
        |_| None,
        |d| d.config.reliable_unacked_cap = 2 * 1024,
        &rpc_builder(),
    );
    s.connect_all();
    let e = s.spawn();
    s.run(5);
    let net = s.server.core.net_entity(e).unwrap();
    let (to, other) = (s.server_conn(0).unwrap(), s.server_conn(1).unwrap());
    assert_eq!(s.server.core.queued_rpcs(to), Some(0));
    assert_eq!(s.server.core.queued_rpcs(ConnectionId(u32::MAX)), None);
    for n in 1..=3 {
        s.server.core.send_rpc_to(to, Download(Words(120))).unwrap();
        assert_eq!(s.server.core.queued_rpcs(to), Some(n));
    }
    for id in 1..=5 {
        s.server.core.multicast(net, Wave { id }).unwrap();
    }
    // A multicast is in no client's queue until backpressure holds a copy back.
    assert_eq!(s.server.core.queued_rpcs(to), Some(3));
    assert_eq!(s.server.core.queued_rpcs(other), Some(0));
    s.step();
    let held = s.server.core.queued_rpcs(to).unwrap();
    assert!(held > 0, "the unacked window holds some back");
    assert_eq!(s.server.core.queued_rpcs(other), Some(0), "not blocked");
    let mut arrived = client_inbox::<Download>(&s, 0).len() + client_inbox::<Wave>(&s, 0).len();
    assert_eq!(
        arrived + held,
        8,
        "each RPC is sent or queued, none dropped"
    );
    for _ in 0..30 {
        s.step();
        assert!(s.server.core.queued_rpcs(to).unwrap() <= MAX_QUEUED_RPCS);
        arrived += client_inbox::<Download>(&s, 0).len() + client_inbox::<Wave>(&s, 0).len();
    }
    assert_eq!(s.server.core.queued_rpcs(to), Some(0));
    assert_eq!(arrived, 8);
}

#[test]
fn buckets_are_kept_per_rpc_sent_and_freed_on_disconnect() {
    let mut s = session(2);
    assert_eq!(s.server.core.rpc_buckets(), 0);
    s.clients[0].core.send_rpc(Chat { seq: 0 }).unwrap();
    s.clients[0].core.send_rpc(Chat { seq: 1 }).unwrap();
    s.clients[0].core.send_rpc(Aim { pitch: 0 }).unwrap();
    s.clients[1].core.send_rpc(Chat { seq: 0 }).unwrap();
    s.run(2);
    assert_eq!(s.server.core.rpc_buckets(), 3);
    let conn = s.server_conn(0).unwrap();
    s.server.endpoint.disconnect(conn, DisconnectReason::Kicked);
    s.run(3);
    assert_eq!(s.server.core.rpc_buckets(), 1);
}

/// Never registered.
#[rpc(to_client, reliable)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Stray {
    pub v: u8,
}

#[test]
fn sending_refuses_what_cannot_go() {
    let mut s = session(1);
    let conn = s.server_conn(0).unwrap();
    let c = &mut s.clients[0].core;
    assert!(matches!(
        c.send_rpc(Hint { id: 1 }),
        Err(ReplicationError::RpcWrongDirection { .. })
    ));
    assert!(matches!(
        c.send_rpc(Upload(Words(200))),
        Err(ReplicationError::RpcTooLarge { .. })
    ));
    c.send_rpc(Upload(Words(127))).unwrap();
    let srv = &mut s.server.core;
    assert!(matches!(
        srv.send_rpc_to(conn, Stray { v: 1 }),
        Err(ReplicationError::RpcNotRegistered { .. })
    ));
    assert!(matches!(
        srv.send_rpc_to(conn, Wave { id: 1 }),
        Err(ReplicationError::RpcWrongDirection { .. })
    ));
    assert!(matches!(
        srv.multicast(NetEntity::from_bits(1), Hint { id: 1 }),
        Err(ReplicationError::RpcWrongDirection { .. })
    ));
    assert!(matches!(
        srv.send_rpc_to(ConnectionId(9999), Hint { id: 1 }),
        Err(ReplicationError::RpcNotConnected)
    ));
    assert!(matches!(
        srv.send_rpc_to(conn, Download(Words(128))),
        Err(ReplicationError::RpcTooLarge { .. })
    ));
    for i in 0..MAX_QUEUED_RPCS {
        srv.send_rpc_to(conn, Hint { id: i as u16 }).unwrap();
    }
    assert!(matches!(
        srv.send_rpc_to(conn, Hint { id: 0 }),
        Err(ReplicationError::RpcQueueFull)
    ));
    s.step();
    // 127 words plus the count: 1,018 bytes, under the limit.
    let up = server_inbox::<Upload>(&s);
    assert_eq!(up.len(), 1);
    assert_eq!(up[0].1, Upload(Words(127)));
    let hints = client_inbox::<Hint>(&s, 0);
    assert_eq!(hints.len(), MAX_QUEUED_RPCS);
    assert!(hints.iter().enumerate().all(|(i, h)| h.0.id == i as u16));
    // Without a connection.
    let mut lone = Session::with_builder(1, |_| None, &rpc_builder());
    assert!(matches!(
        lone.clients[0].core.send_rpc(Chat { seq: 0 }),
        Err(ReplicationError::RpcNotConnected)
    ));
    lone.connect_all();
    lone.clients[0].core.send_rpc(Chat { seq: 0 }).unwrap();
}

#[test]
fn a_bad_rpc_from_the_server_disconnects_the_client() {
    let cases: Vec<(&str, MakeMessage)> = vec![
        (
            "a client-to-server id",
            Box::new(|s| {
                let id = id_of::<Chat>(s);
                (
                    true,
                    rpc_message(1, id, None, |w| w.write_bits(1, 16).unwrap()),
                )
            }),
        ),
        (
            "an unknown id",
            Box::new(|_| (true, rpc_message(1, 999, None, |_| {}))),
        ),
        (
            "a malformed payload",
            Box::new(|s| {
                let id = id_of::<Hint>(s);
                (
                    true,
                    rpc_message(1, id, None, |w| w.write_bits(1, 8).unwrap()),
                )
            }),
        ),
        (
            "the wrong channel",
            Box::new(|s| {
                let id = id_of::<Ping>(s);
                (
                    true,
                    rpc_message(1, id, None, |w| w.write_bits(1, 32).unwrap()),
                )
            }),
        ),
        (
            "an oversize payload",
            Box::new(|s| {
                let id = id_of::<Download>(s);
                (
                    true,
                    rpc_message(1, id, None, |w| {
                        w.write_bits(130, 16).unwrap();
                        for _ in 0..130 {
                            w.write_bits(0, 64).unwrap();
                        }
                    }),
                )
            }),
        ),
    ];
    for (what, build) in cases {
        let mut s = session(1);
        let (reliable, bytes) = build(&s);
        let channel = if reliable {
            s.channels.events
        } else {
            s.channels.rpc_unreliable
        };
        let conn = s.server_conn(0).unwrap();
        s.server
            .endpoint
            .connection_mut(conn)
            .unwrap()
            .send(channel, &bytes)
            .unwrap();
        s.server.endpoint.flush(s.now).unwrap();
        s.step();
        assert!(
            matches!(s.clients[0].last, Err(ReplicationError::Protocol { .. })),
            "{what}: {:?}",
            s.clients[0].last
        );
        s.run(3);
        assert!(s.server_conn(0).is_none(), "{what}");
    }
}

#[test]
fn the_rpc_messages_are_the_documented_bytes() {
    let mut s = session(1);
    let e = s.spawn();
    s.run(3);
    let net = s.server.core.net_entity(e).unwrap();
    s.record = true;
    s.server.core.multicast(net, Wave { id: 7 }).unwrap();
    s.step();
    let tick = s.tick - 1;
    let id = id_of::<Wave>(&s);
    let want = rpc_message(tick, id, Some(net), |w| w.write_bits(7, 8).unwrap());
    let got: Vec<&Vec<u8>> = s.clients[0]
        .received
        .last()
        .unwrap()
        .iter()
        .filter(|(_, p)| p.first() == Some(&8))
        .map(|(_, p)| p)
        .collect();
    assert_eq!(got, [&want]);
    assert_eq!(want.len(), 1 + 8 + 2 + 4 + 1);
}

/// The smallest server bucket, in seconds of `per_second` (to a sixtieth), that a bucket made
/// full at the first arrival and refilled by tick, as the server's is, accepts every arrival
/// in `arrivals` (server ticks, in order) with (REPL-42).
fn bucket_needed(arrivals: &[u64], per_second: u64, hz: u64) -> f64 {
    let passes = |cap: u64| {
        let Some(&first) = arrivals.first() else {
            return true;
        };
        let (mut units, mut last) = (cap, first);
        arrivals.iter().all(|&t| {
            units = cap.min(units + (t - last) * per_second);
            last = t;
            let ok = units >= hz;
            units = units.saturating_sub(hz);
            ok
        })
    };
    let (mut lo, mut hi) = (hz, hz * per_second * 600);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if passes(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo as f64 / (per_second * hz) as f64
}

/// A client sending `R` whenever its limiter allows, for `ticks`, over `link`: the server tick
/// each one reached the server on, passed or refused as `RateLimited`, and how many were refused
/// (REPL-42). `None` when the session did not connect (REPL-46).
fn arrivals_at_the_limit<R: euc_replication::Rpc + Clone>(
    link: euc_transport::NetConditioner,
    ticks: usize,
    make: impl Fn() -> R,
) -> Option<(Vec<u64>, u64)> {
    let mut s = Session::with_builder(1, |_| Some(link.clone()), &rpc_builder());
    if !s.try_connect_all() {
        return None;
    }
    s.run(30);
    let mut arrivals = Vec::new();
    for k in 0..ticks + 600 {
        s.step();
        let refused = rejections(&s)
            .iter()
            .filter(|r| r.2 == RpcRejectReason::RateLimited)
            .count();
        let passed = server_inbox::<R>(&s).len();
        arrivals.extend(std::iter::repeat_n(s.tick, passed + refused));
        if k < ticks {
            while s.clients[0].core.send_rpc(make()).is_ok() {}
        }
    }
    Some((arrivals, s.server.core.rpc_stats().rate_limited))
}

/// The one-sided 95% upper bound on a rate seen `k` times in `n` runs (Clopper-Pearson): the
/// largest `p` at which `k` or fewer in `n` still has a 5% chance (REPL-46). For `k` = 0 it is
/// `1 - 0.05^(1/n)`, about `3/n`.
fn rate_upper_95(k: u64, n: u64) -> f64 {
    if n == 0 {
        return 1.0;
    }
    if k >= n {
        return 1.0;
    }
    // P(X <= k) for X ~ Binomial(n, p), summed in log space.
    let cdf = |p: f64| {
        let (lp, lq) = (p.ln(), (1.0 - p).ln());
        let mut log_choose = 0.0f64;
        let mut total = 0.0f64;
        for i in 0..=k {
            if i > 0 {
                log_choose += ((n - i + 1) as f64).ln() - (i as f64).ln();
            }
            total += (log_choose + i as f64 * lp + (n - i) as f64 * lq).exp();
        }
        total
    };
    let (mut lo, mut hi) = (k as f64 / n as f64, 1.0f64);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if cdf(mid) > 0.05 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

/// What one link and rate did over its seeds (REPL-46).
struct BurstCase {
    /// The bucket each run needed: worst, median and p90.
    line: String,
    /// Runs that needed more than the limit or were refused, and sessions that did not connect.
    over: Vec<String>,
    /// The worst bucket a run needed.
    worst: f64,
    /// Runs that connected and ran.
    runs: u64,
    /// The seeds of the runs that had anything refused.
    refused: Vec<u64>,
    /// The seeds whose session did not connect.
    unconnected: Vec<u64>,
}

/// REPL-42's measurement: an honest client at its full rate (4 and 60 a second) over each named
/// link but `lan`, and over VOX-08e's bad link (80 ms, 15 ms jitter, 20% random loss), 40 s per
/// seed. A loss holds the reliable stream back and what queued behind it lands at once; the
/// server's bucket must hold it. Each line gives the smallest bucket that would have refused
/// nothing (seconds of the rate) and the longest gap between arrivals.
/// Per link and rate over `seeds`: the bucket a run needed, the runs that need more than `limit`
/// seconds or were refused, and the seeds of refused runs and of sessions that did not connect
/// (REPL-46), each counted rather than a panic.
fn burst_measurement(seeds: u64, limit: f64) -> Vec<BurstCase> {
    let bad = |seed| {
        euc_transport::NetConditioner::symmetric(
            euc_transport::LinkModel {
                latency_ms: 80.0,
                jitter: euc_transport::JitterModel::Normal { sigma_ms: 15.0 },
                loss: euc_transport::LossModel::Random { p: 0.2 },
                ..euc_transport::LinkModel::default()
            },
            seed,
        )
    };
    let named = |name: &str, seed| {
        let mut link = euc_transport::NetConditioner::profile(name).unwrap();
        link.seed = seed;
        link
    };
    let measure = |name: &str, rate: u64| {
        let mut case = BurstCase {
            line: String::new(),
            over: Vec::new(),
            worst: 0.0,
            runs: 0,
            refused: Vec::new(),
            unconnected: Vec::new(),
        };
        let mut all = Vec::new();
        let mut worst = (0.0f64, 0u64, 0u64);
        for seed in 1..=seeds {
            let link = if name == "loss_20" {
                bad(seed)
            } else {
                named(name, seed)
            };
            let run = if rate == 4 {
                arrivals_at_the_limit(link, 2400, || Reload { slot: 1 })
            } else {
                arrivals_at_the_limit(link, 2400, || Chat { seq: 1 })
            };
            let Some((arrivals, refused)) = run else {
                case.unconnected.push(seed);
                case.over
                    .push(format!("{name} {rate}/s seed {seed}: did not connect"));
                continue;
            };
            case.runs += 1;
            let need = bucket_needed(&arrivals, rate, 60);
            let gap = arrivals.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
            if refused > 0 {
                case.refused.push(seed);
            }
            if need > limit || refused > 0 {
                case.over.push(format!(
                    "{name} {rate}/s seed {seed}: needs {need:.3} s, {refused} refused"
                ));
            }
            all.push(need);
            if need > worst.0 {
                worst = (need, seed, gap);
            }
        }
        all.sort_by(f64::total_cmp);
        let at = |q: usize| all.get(all.len() * q / 10).copied().unwrap_or(f64::NAN);
        case.line = format!(
            "{name} {rate}/s: bucket needed (s of the rate) worst {:.3} (seed {}, longest gap {} \
             ticks), median {:.3}, p90 {:.3}",
            worst.0,
            worst.1,
            worst.2,
            at(5),
            at(9)
        );
        case.worst = worst.0;
        case
    };
    let measure = &measure;
    let cases = [
        "good_wifi",
        "cross_continent",
        "mobile_hotspot",
        "terrible",
        "loss_20",
    ]
    .into_iter()
    .flat_map(|name| [(name, 4u64), (name, 60)]);
    // A thread a case: every run is seeded and alone in its session.
    std::thread::scope(|scope| {
        let handles: Vec<_> = cases
            .map(|(name, rate)| scope.spawn(move || measure(name, rate)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

#[test]
fn the_rate_bound_is_clopper_pearson() {
    // k = 0: 1 - 0.05^(1/n).
    for n in [64u64, 256, 4096] {
        let want = 1.0 - 0.05f64.powf(1.0 / n as f64);
        assert!((rate_upper_95(0, n) - want).abs() < 1e-9, "n {n}");
    }
    // One in 4,096: the exact bound is 0.1158%.
    assert!(
        (rate_upper_95(1, 4096) - 0.001158).abs() < 2e-6,
        "{}",
        rate_upper_95(1, 4096)
    );
    assert_eq!(rate_upper_95(5, 5), 1.0);
    assert!(rate_upper_95(2, 4096) > rate_upper_95(1, 4096));
}

/// REPL-42 ruling, conditions 4 and 5 (`reviews/p4m-repl42-burst-ruling.md`): on the fixed 64
/// seeds per link and rate (640 runs), an honest client at its full rate is never refused, and
/// the worst bucket it needed stays at least half a second under `SERVER_BURST_SECONDS`, so a
/// transport change that lengthens stalls fails here. Measured at 2.22 s (20% loss, 4/s).
#[test]
fn an_honest_client_at_its_full_rate_is_never_rate_limited_on_the_supported_links() {
    let limit = f64::from(euc_replication::SERVER_BURST_SECONDS) - 0.5;
    let cases = burst_measurement(64, limit);
    let mut worst = 0.0f64;
    let mut over = Vec::new();
    for case in &cases {
        println!("{}", case.line);
        over.extend(case.over.iter().cloned());
        worst = worst.max(case.worst);
    }
    assert!(over.is_empty(), "{over:#?}");
    assert!(worst <= limit, "worst need {worst:.3} s");
}

/// The refusal rate's measurement (REPL-46, from the REPL-42 burst ruling's Q3), for when the
/// transport or the conditioner changes: `cargo test -p euc_replication --release --test rpc --
/// --ignored --nocapture rpc_burst_measurement`, about two minutes. 4,096 seeds a case; each
/// case prints the bucket its runs needed, its refused runs, its sessions that did not connect
/// (counted, not a panic), and the one-sided 95% upper bound on the rate of the two together,
/// over every seed, which must be under 0.5% (the ruling accepted a refusal rate below about
/// 0.47%).
#[test]
#[ignore = "a measurement harness (REPL-42, REPL-46): run by hand"]
fn rpc_burst_measurement() {
    const SEEDS: u64 = 4096;
    const MAX_RATE: f64 = 0.005;
    let burst = f64::from(euc_replication::SERVER_BURST_SECONDS);
    let cases = burst_measurement(SEEDS, burst);
    let mut worst = 0.0f64;
    let mut failed = Vec::new();
    for case in &cases {
        println!("{}", case.line);
        let refused = case.refused.len() as u64;
        let unconnected = case.unconnected.len() as u64;
        // A session that did not connect counts against the bound with the refused runs, so a
        // change that stops sessions connecting cannot pass by shrinking the runs (#982 C1).
        let (failures, attempts) = (refused + unconnected, case.runs + unconnected);
        let bound = rate_upper_95(failures, attempts);
        let name = case.line.split(':').next().unwrap_or("");
        println!(
            "{name}: {refused} of {} runs refused (seeds {:?}), {unconnected} of {attempts} \
             sessions did not connect (seeds {:?}); {failures} of {attempts} failed, rate \
             {:.4}%, 95% upper bound {:.4}%",
            case.runs,
            case.refused,
            case.unconnected,
            100.0 * failures as f64 / attempts.max(1) as f64,
            100.0 * bound
        );
        if bound >= MAX_RATE {
            failed.push(format!("{name}: 95% bound {:.4}%", 100.0 * bound));
        }
        worst = worst.max(case.worst);
    }
    println!("worst bucket needed: {worst:.3} s of the rate");
    assert!(failed.is_empty(), "{failed:#?}");
}
