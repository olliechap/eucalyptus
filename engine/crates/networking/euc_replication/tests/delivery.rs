//! REPL-33: a snapshot counts as held only once the client has been given the entity's `Spawn`.
//! A client applies an `events` message only after every earlier one, so a `Spawn` can be
//! acked and still not applied while an older message is missing; the snapshots it buffered
//! meanwhile can be pruned. Here an older `EventState` larger than the path's datagram limit
//! holds `events` up (an MTU black hole), while small snapshots and the `Spawn` behind it pass.

mod common;

use common::*;
use euc_ecs::{Component, Entity};
use euc_reflect::Reflect;
use euc_replication::faults;
use euc_replication::{Owner, Replicated, SendMode};
use euc_transport::{LinkModel, NetCodec, NetConditioner};

/// About 216 bytes on the wire: larger than [`HELD_DATAGRAM`] allows.
#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event)]
pub struct BigNote {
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
impl Component for BigNote {}

impl BigNote {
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

/// The largest datagram the path carries while `events` is held: the big `EventState` is
/// dropped at every resend, while snapshots of a few entities and a `Spawn` pass.
const HELD_DATAGRAM: u16 = 200;

fn link(max_datagram: Option<u16>) -> NetConditioner {
    NetConditioner {
        upstream: LinkModel {
            latency_ms: 20.0,
            ..LinkModel::default()
        },
        downstream: LinkModel {
            latency_ms: 20.0,
            max_datagram,
            ..LinkModel::default()
        },
        seed: 1,
    }
}

fn session(mode: SendMode) -> Session {
    let mut b = common::rpcs::rpc_builder();
    b.register::<BigNote>().unwrap();
    let mut s = Session::with_builder(1, |_| Some(link(None)), &b);
    s.set_mode(mode);
    s.connect_all();
    s
}

/// An entity whose `EventState` will hold `events` up.
fn blocker(s: &mut Session) -> Entity {
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 0.0, y: 0.0 })
        .unwrap();
    s.run(30);
    e
}

/// Holds `events`: the blocker's big `EventState` goes into a path that drops it.
fn hold(s: &mut Session, blocker: Entity) {
    s.clients[0]
        .endpoint
        .set_conditioner(&link(Some(HELD_DATAGRAM)));
    s.server
        .world
        .insert(blocker, BigNote::filled(i64::MAX / 3))
        .unwrap();
    s.step();
}

fn release(s: &mut Session) {
    s.clients[0].endpoint.set_conditioner(&link(None));
}

/// Whether the client's `x` is the server's, to the component's 0.01 precision.
fn same(client: Option<f32>, server: f32) -> bool {
    client.is_some_and(|c| (c - server).abs() < 0.01)
}

fn x_on_client(s: &Session, e: Entity) -> Option<f32> {
    let p = s.proxy(0, e)?;
    s.clients[0].world.get::<Position>(p).map(|p| p.x)
}

/// A new entity spawned behind the held message moves for `moving` ticks, then is quiet;
/// `events` is released after `held` ticks. Returns the client's last `x`, the server's, and
/// the session's check that every client state existed on the server.
///
/// The client's heal (REPL-23) is off, so only the server's rule (REPL-33) can correct the
/// client, and a run where the heal acted (`pruned_heals` above 0) cannot pass as the rule's.
fn head_of_line(
    rule: bool,
    mode: SendMode,
    moving: u64,
    held: u64,
) -> (Option<f32>, f32, Result<(), String>) {
    let (client, server, check, heals) = head_of_line_with(rule, false, mode, moving, held);
    if rule {
        assert_eq!(heals, 0, "with the rule on, the heal never acted");
    }
    (client, server, check)
}

/// [`head_of_line`] with the server's rule (REPL-33) and the client's heal (REPL-23) each on or
/// off. The fourth value is the client's `pruned_heals` over the run: the times the heal asked
/// for full state.
fn head_of_line_with(
    rule: bool,
    heal: bool,
    mode: SendMode,
    moving: u64,
    held: u64,
) -> (Option<f32>, f32, Result<(), String>, u32) {
    faults::set_delivery_rule_off(!rule);
    faults::set_pruned_heal_off(!heal);
    let mut s = session(mode);
    let a = blocker(&mut s);
    hold(&mut s, a);
    let b = s.spawn();
    s.server
        .world
        .insert(b, Position { x: 1.0, y: 1.0 })
        .unwrap();
    let mut x = 1.0;
    let mut bytes = 0;
    let mut heals = 0;
    for t in 0..held {
        // The blocker keeps moving, so snapshots keep reaching the client and its buffer ages.
        let ax = t as f32 * 0.5;
        s.server
            .world
            .insert(a, Position { x: ax, y: 0.0 })
            .unwrap();
        if t < moving {
            x = 2.0 + t as f32 * 0.25;
            s.server.world.insert(b, Position { x, y: 1.0 }).unwrap();
        }
        s.step();
        bytes += s.last_send.bytes;
        heals += pruned_heals(&s);
    }
    assert!(
        s.proxy(0, b).is_none(),
        "the `Spawn` was held behind the big message"
    );
    release(&mut s);
    for _ in 0..180 {
        s.step();
        bytes += s.last_send.bytes;
        heals += pruned_heals(&s);
    }
    println!(
        "rule {rule}, heal {heal}, moving {moving}, held {held}: {bytes} bytes to the client, \
         {heals} pruned heals"
    );
    faults::set_delivery_rule_off(false);
    faults::set_pruned_heal_off(false);
    (x_on_client(&s, b), x, s.check_all(), heals)
}

/// The client's `pruned_heals` in its last receive.
fn pruned_heals(s: &Session) -> u32 {
    s.clients[0].last.as_ref().map_or(0, |r| r.pruned_heals)
}

#[test]
fn a_spawn_acked_behind_a_held_message_is_corrected() {
    // Moving for a third of a second, held for 1.5 s: the client prunes what it buffered before the
    // `Spawn` applies.
    let (client, server, check) = head_of_line(true, SendMode::Delta, 20, 90);
    check.unwrap();
    assert!(same(client, server), "{client:?} against {server}");
}

/// The transport as REPL-33 found it: no round-trip seed from the handshake (TRAN-24) and no
/// allowance for the peer's ack delay (TRAN-26).
fn transport_before_tran_24(off: bool) {
    euc_transport::faults::set_handshake_seed_off(off);
    euc_transport::faults::set_ack_delay_allowance_off(off);
}

/// REPL-23's client heal (REPL-33's N5) is a defence of its own: with the server's rule off,
/// the `Spawn` that applies behind the pruned state asks for full state, and the client
/// catches up.
#[test]
fn the_client_heal_corrects_a_held_spawn_without_the_rule() {
    let (client, server, check, heals) = head_of_line_with(false, true, SendMode::Delta, 20, 120);
    check.unwrap();
    assert!(same(client, server), "{client:?} against {server}");
    assert!(heals > 0, "the heal corrected it");
}

#[test]
fn without_the_rule_a_held_spawn_leaves_the_client_behind() {
    // The case above fails without REPL-33's rule: what it shows is real. On the current
    // transport the big message is held for 2 s (120 ticks): a link that seeds its round trip
    // from the handshake resends sooner, so 1.5 s no longer leaves the client behind.
    let (client, server, _) = head_of_line(false, SendMode::Delta, 20, 120);
    // Stuck on an older state than the server's, which counts the newer one as held.
    assert!(
        client.is_some_and(|c| c < server - 1.0),
        "{client:?}; the server is at {server}"
    );
    // With the rule the same case is corrected.
    let (fixed, at, check) = head_of_line(true, SendMode::Delta, 20, 120);
    check.unwrap();
    assert!(same(fixed, at), "{fixed:?} against {at}");
    // The record: on the transport REPL-33 was written against, 1.5 s was enough.
    transport_before_tran_24(true);
    let (client, server, _) = head_of_line(false, SendMode::Delta, 20, 90);
    transport_before_tran_24(false);
    assert!(
        client.is_some_and(|c| c < server - 1.0),
        "{client:?}; the server is at {server}"
    );
}

#[test]
fn a_spawn_held_at_the_front_of_events_is_corrected() {
    // The `Spawn` itself is what is held: its `BigNote` makes it too large for the path, and
    // nothing is ahead of it on `events`, so it is the channel's oldest undelivered message.
    // The client's heal is off: the server's rule alone corrects it.
    faults::set_pruned_heal_off(true);
    let mut heals = 0;
    let mut s = session(SendMode::Delta);
    let a = blocker(&mut s);
    s.clients[0]
        .endpoint
        .set_conditioner(&link(Some(HELD_DATAGRAM)));
    let b = s.spawn();
    s.server
        .world
        .insert(b, Position { x: 1.0, y: 1.0 })
        .unwrap();
    s.server
        .world
        .insert(b, BigNote::filled(i64::MAX / 3))
        .unwrap();
    let mut x = 1.0;
    for t in 0..90 {
        // `a` keeps moving, so snapshots keep reaching the client and its buffer ages.
        let ax = t as f32 * 0.5;
        s.server
            .world
            .insert(a, Position { x: ax, y: 0.0 })
            .unwrap();
        // `b` moves for a third of a second, then is quiet.
        if t < 20 {
            x = 2.0 + t as f32 * 0.25;
            s.server.world.insert(b, Position { x, y: 1.0 }).unwrap();
        }
        s.step();
        heals += pruned_heals(&s);
    }
    assert!(s.proxy(0, b).is_none(), "the `Spawn` itself was held");
    let ax = x_on_client(&s, a);
    assert!(
        ax.is_some_and(|x| x > 30.0),
        "snapshots of `a` kept arriving: {ax:?}"
    );
    release(&mut s);
    for _ in 0..180 {
        s.step();
        heals += pruned_heals(&s);
    }
    faults::set_pruned_heal_off(false);
    s.check_all().unwrap_or_else(|e| panic!("{e}"));
    let client = x_on_client(&s, b);
    assert!(same(client, x), "{client:?} against {x}");
    assert_eq!(heals, 0, "the heal never acted");
}

#[test]
fn a_held_spawn_three_seconds_long_is_corrected() {
    let (client, server, check) = head_of_line(true, SendMode::Delta, 60, 180);
    check.unwrap();
    assert!(same(client, server), "{client:?} against {server}");
}

#[test]
fn full_state_mode_is_unchanged_by_the_rule() {
    // `send_full_states` sends every spawned entity every tick and heals itself: the rule
    // must not touch it.
    let run = |rule: bool| {
        faults::set_delivery_rule_off(!rule);
        let mut s = session(SendMode::FullState);
        s.record = true;
        let a = blocker(&mut s);
        hold(&mut s, a);
        let b = s.spawn();
        for t in 0..90 {
            let x = 2.0 + t as f32 * 0.25;
            s.server.world.insert(b, Position { x, y: 1.0 }).unwrap();
            s.step();
        }
        release(&mut s);
        s.run(60);
        faults::set_delivery_rule_off(false);
        s.check_all().unwrap_or_else(|e| panic!("{e}"));
        s.clients[0].received.clone()
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn a_quiet_entity_gets_one_full_state_once_its_spawn_is_delivered() {
    // The client's heal is off: the server's one full state is what corrects it.
    faults::set_pruned_heal_off(true);
    let mut heals = 0;
    let mut s = session(SendMode::Delta);
    let a = blocker(&mut s);
    hold(&mut s, a);
    let b = s.spawn();
    s.server
        .world
        .insert(b, Position { x: 3.0, y: 1.0 })
        .unwrap();
    // Its `Spawn` and first full state go at once; nothing more while it is quiet and held.
    s.step();
    assert_eq!(s.last_send.full_states, 1);
    let mut sent = 0;
    for t in 0..90 {
        // An event-stream change queues the entity, but is no snapshot change: still no
        // record in the window.
        if t == 30 {
            s.server.world.insert(b, Label(7)).unwrap();
        }
        s.step();
        sent += s.last_send.full_states + s.last_send.deltas;
        assert_eq!(
            s.last_send.unsettled_records, 0,
            "no forced send in the window"
        );
    }
    assert_eq!(
        sent, 0,
        "nothing for a quiet entity while its `Spawn` is held"
    );
    release(&mut s);
    let (mut full, mut unsettled) = (0, 0);
    for _ in 0..60 {
        s.step();
        full += s.last_send.full_states;
        unsettled += s.last_send.unsettled_records;
        heals += pruned_heals(&s);
    }
    faults::set_pruned_heal_off(false);
    assert_eq!(
        (full, unsettled),
        (1, 1),
        "exactly one full state after delivery"
    );
    assert!(same(x_on_client(&s, b), 3.0));
    s.check_all().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(heals, 0, "the heal never acted");
}

#[test]
fn a_mass_enter_during_a_stall_stays_within_the_budget() {
    let mut s = session(SendMode::Delta);
    // A small budget, so most of the enter is held back.
    s.server.core.set_budget_kbps(8, 16);
    let a = blocker(&mut s);
    hold(&mut s, a);
    let mut quiet = Vec::new();
    for i in 0..200 {
        let e = s.spawn();
        s.server
            .world
            .insert(
                e,
                Position {
                    x: i as f32,
                    y: 2.0,
                },
            )
            .unwrap();
        quiet.push(e);
    }
    let conn = s.server_conn(0).unwrap();
    let (mut unsettled, mut bytes) = (0u32, 0u64);
    for t in 0..180 {
        // A few changes while the budget holds most of them back, so the held-back list is
        // judged again after a later send covered an entity: still no forced record.
        if t % 20 == 10 {
            for (i, &e) in quiet.iter().enumerate().take(100) {
                let x = i as f32 + t as f32;
                s.server.world.insert(e, Position { x, y: 2.0 }).unwrap();
            }
        }
        s.step();
        assert_eq!(
            s.last_send.unsettled_records, 0,
            "no record only because unsettled in the window"
        );
        bytes += s.last_send.bytes;
    }
    // A mass enter (REPL-31): what fit half the budget went as `Spawn`s on `events`, stuck
    // behind the stall, and the rest was paced through the catch-up path.
    let join = s.server.core.join_status(conn).unwrap();
    let undelivered = s.server.core.undelivered_spawns(conn);
    assert!(
        undelivered > 0 && join.rounds == 1,
        "{undelivered} {join:?}"
    );
    assert_eq!(
        undelivered as u32 + join.entries + join.queued,
        200,
        "{join:?}"
    );
    release(&mut s);
    for _ in 0..300 {
        s.step();
        unsettled += s.last_send.unsettled_records;
        bytes += s.last_send.bytes;
    }
    // At most one record per entity only because it was unsettled.
    assert!(
        unsettled <= 200,
        "{unsettled} unsettled records for 200 entities"
    );
    // Within the budget: the default average rate over the 8 s run, plus one second of peak
    // (the debt floor and the first spawn burst).
    let allowed = 8 * 1024 * 8 + 16 * 1024;
    assert!(bytes <= allowed, "{bytes} bytes against {allowed}");
    let stats = s.server.core.client_stats(conn).unwrap();
    assert!(stats.budget_saturation <= 1.0);
    for e in quiet {
        assert!(s.proxy(0, e).is_some());
    }
    assert_eq!(s.server.core.undelivered_spawns(conn), 0);
    s.check_all().unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn an_ownership_change_in_the_window_converges() {
    let mut s = session(SendMode::Delta);
    let a = blocker(&mut s);
    hold(&mut s, a);
    let b = s.spawn();
    s.server
        .world
        .insert(b, Position { x: 1.0, y: 1.0 })
        .unwrap();
    s.server.world.insert(b, Ammo { rounds: 5 }).unwrap();
    s.step();
    s.own(b, 0);
    for t in 0..30 {
        s.server.world.insert(b, Ammo { rounds: 6 + t }).unwrap();
        s.step();
    }
    s.server.world.remove::<Owner>(b).unwrap();
    s.run(60);
    release(&mut s);
    s.run(120);
    s.check_all().unwrap_or_else(|e| panic!("{e}"));
    let p = s.proxy(0, b).unwrap();
    assert!(
        s.clients[0].world.get::<Ammo>(p).is_none(),
        "owner-only, and no longer owned"
    );
}

#[test]
fn events_held_past_the_timeout_ends_the_connection() {
    let mut s = session(SendMode::Delta);
    let a = blocker(&mut s);
    hold(&mut s, a);
    // Three seconds: an honest connection that recovers stays.
    s.run(180);
    assert_eq!(s.last_send.reliable_stalls, 0);
    assert_eq!(s.server.core.clients().count(), 1);
    // Past ten seconds from the held message: ended, once, with `Timeout`.
    let mut stalls = 0;
    for _ in 0..(8 * 60) {
        s.step();
        stalls += s.last_send.reliable_stalls;
    }
    assert_eq!(stalls, 1);
    assert_eq!(s.server.core.clients().count(), 0);
}

#[test]
fn events_held_three_seconds_then_released_keeps_the_connection() {
    let mut s = session(SendMode::Delta);
    let a = blocker(&mut s);
    hold(&mut s, a);
    s.run(180);
    release(&mut s);
    let mut stalls = 0;
    for _ in 0..(12 * 60) {
        s.step();
        stalls += s.last_send.reliable_stalls;
    }
    assert_eq!(stalls, 0);
    assert_eq!(s.server.core.clients().count(), 1);
    s.check_all().unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_spawn_whose_state_left_transport_s_ring_is_delivered_once_events_recovers() {
    // 64 unreliable `Ping`s a tick while `events` is held push the `Spawn`'s message out of
    // transport's 16,384-message ring (280 ticks, 17,920 messages, 4.7 s). Delivery is read from
    // `events` itself, not the ring: never early, and once the hold is released the `Spawn` is
    // delivered, the entity settles and the connection stays (the review's F1).
    let mut s = session(SendMode::Delta);
    let a = blocker(&mut s);
    hold(&mut s, a);
    let b = s.spawn();
    s.server
        .world
        .insert(b, Position { x: 1.0, y: 1.0 })
        .unwrap();
    s.step();
    let conn = s.server_conn(0).unwrap();
    let mut delivered = 0;
    for _ in 0..280 {
        for n in 0..64 {
            s.server
                .core
                .send_rpc_to(conn, common::rpcs::Ping { n })
                .unwrap();
        }
        s.step();
        delivered += s.last_send.spawns_delivered;
    }
    assert_eq!(delivered, 0, "a held `Spawn` was taken as delivered");
    assert_eq!(s.server.core.undelivered_spawns(conn), 1);
    release(&mut s);
    let mut stalls = 0;
    for _ in 0..(12 * 60) {
        s.step();
        delivered += s.last_send.spawns_delivered;
        stalls += s.last_send.reliable_stalls;
    }
    assert_eq!(delivered, 1);
    assert_eq!(stalls, 0, "a recovered connection was ended");
    assert_eq!(s.server.core.clients().count(), 1);
    assert_eq!(s.server.core.undelivered_spawns(conn), 0);
    s.check_all().unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_message_held_behind_a_delivered_probe_still_ends_the_connection() {
    // The review's F2: the probe (a small reliable `Hint`) is delivered while a later `events` message
    // (the blocker's big `EventState`) is held, and nothing more goes on `events`. The last
    // message sent becomes the probe, so the connection ends within twice the timeout of it.
    let mut s = session(SendMode::Delta);
    let a = blocker(&mut s);
    let conn = s.server_conn(0).unwrap();
    s.server
        .core
        .send_rpc_to(conn, common::rpcs::Hint { id: 1 })
        .unwrap();
    s.step();
    assert_eq!(
        s.last_send.rpcs, 1,
        "the probe goes out before the held message"
    );
    hold(&mut s, a);
    let held_at = 0;
    let mut ended_at = None;
    for t in 1..=(25 * 60) {
        s.step();
        if s.last_send.reliable_stalls > 0 {
            ended_at = Some(t);
            break;
        }
    }
    let ended_at = ended_at.expect("a held message on a quiet server never ended the connection");
    assert!(
        ended_at - held_at > 10 * 60 && ended_at - held_at <= 20 * 60,
        "ended {ended_at} ticks after the held message"
    );
    assert_eq!(s.server.core.clients().count(), 0);
}

#[test]
fn a_despawn_while_the_spawn_is_held_frees_its_entry() {
    // A5: the list holds only spawned entities whose `Spawn` is undelivered.
    let mut s = session(SendMode::Delta);
    let a = blocker(&mut s);
    hold(&mut s, a);
    let conn = s.server_conn(0).unwrap();
    let b = s.spawn();
    s.server
        .world
        .insert(b, Position { x: 1.0, y: 1.0 })
        .unwrap();
    s.run(3);
    assert_eq!(s.server.core.undelivered_spawns(conn), 1);
    s.server.world.despawn(b).unwrap();
    s.run(3);
    assert_eq!(s.server.core.undelivered_spawns(conn), 0);
    release(&mut s);
    s.run(120);
    s.check_complete().unwrap();
}
