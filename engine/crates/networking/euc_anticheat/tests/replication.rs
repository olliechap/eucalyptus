//! ACHT-04 end to end: a real `ReplicationServer` on loopback, two clients sending raw RPC
//! messages past their own limiters, and the RPC counter fed replication's own connected set,
//! as a host passes it. Replication's test harness is shared from its `tests/common`.

#[path = "../../euc_replication/tests/common/mod.rs"]
#[allow(dead_code)]
mod common;

use common::rpcs::*;
use common::*;
use euc_anticheat::rpc_codes::*;
use euc_anticheat::{
    AntiCheatServer, CaseBook, MatchId, RpcRejectionCounter, RpcThresholds, SubjectId,
    ViolationEvent, ViolationKind,
};
use euc_transport::ConnectionId;

/// Sends `bytes` from client `i`'s endpoint on the events channel, past its replication core.
fn raw_send(s: &mut Session, i: usize, bytes: &[u8]) {
    let channel = s.channels.events;
    let conn = s.clients[i].endpoint.connections_mut().next().unwrap();
    conn.send(channel, bytes).unwrap();
}

/// One server tick, then anti-cheat's, with the connections replication still serves.
fn tick(s: &mut Session, ac: &mut AntiCheatServer) -> Vec<ViolationEvent> {
    s.step();
    let connected: Vec<ConnectionId> = s.server.core.clients().collect();
    ac.tick(&s.server.world, s.tick, &connected);
    ac.take_events()
}

fn of(events: &[ViolationEvent], conn: ConnectionId, code: u16) -> usize {
    events
        .iter()
        .filter(|e| {
            e.kind == ViolationKind::Rpc
                && e.subject == SubjectId::Connection(conn.0)
                && e.detail.code == code
        })
        .count()
}

/// Client 1 floods `Reload` for two seconds, then sends a garbage RPC id, which replication
/// refuses and disconnects it for in the same receive. Client 0 is honest. Anti-cheat files
/// the flood as `RPC_RATE` and the garbage as exactly one `RPC_PROTOCOL`, though client 1 is no
/// longer in the connected set by the time anti-cheat runs; client 0 gets nothing.
#[test]
fn a_flood_and_a_protocol_error_from_a_real_server_are_filed() {
    let mut s = Session::with_builder(2, |_| None, &rpc_builder());
    s.connect_all();
    let mut ac = AntiCheatServer::new(MatchId(7), 60, 1.0, CaseBook::default());
    ac.register_validator(Box::new(RpcRejectionCounter::new(RpcThresholds::default())));
    let (honest, flooder) = (s.server_conn(0).unwrap(), s.server_conn(1).unwrap());
    let reload = s.server.registry.rpc_id::<Reload>().unwrap();
    let message = rpc_message(0, reload, None, |w| w.write_bits(1, 2).unwrap());
    let mut events = Vec::new();
    for _ in 0..120 {
        for _ in 0..12 {
            raw_send(&mut s, 1, &message);
        }
        s.clients[0].core.send_rpc(Chat { seq: 1 }).unwrap();
        events.extend(tick(&mut s, &mut ac));
    }
    assert!(of(&events, flooder, RPC_RATE) >= 1, "{events:?}");
    assert_eq!(of(&events, flooder, RPC_PROTOCOL), 0);
    assert!(
        s.server.core.clients().any(|c| c == flooder),
        "a flood never disconnects"
    );
    // A garbage id: a protocol error, and the client is gone in the same receive.
    raw_send(
        &mut s,
        1,
        &rpc_message(0, 999, None, |w| w.write_bits(0, 16).unwrap()),
    );
    let now = tick(&mut s, &mut ac);
    assert!(
        !s.server.core.clients().any(|c| c == flooder),
        "disconnected"
    );
    assert_eq!(of(&now, flooder, RPC_PROTOCOL), 1, "{now:?}");
    events.extend(now);
    for _ in 0..30 {
        s.clients[0].core.send_rpc(Chat { seq: 2 }).unwrap();
        events.extend(tick(&mut s, &mut ac));
    }
    assert_eq!(of(&events, flooder, RPC_PROTOCOL), 1, "exactly one");
    assert!(events
        .iter()
        .all(|e| e.subject != SubjectId::Connection(honest.0)));
}
