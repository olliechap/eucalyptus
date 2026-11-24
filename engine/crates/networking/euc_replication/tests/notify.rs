//! Change events (REPL-23): `ReplicationClient::notify::<T>()` turns on `NetReplicated<T>` and
//! `NetRemoved` for `T`, sent when a value changes or goes, after the message applies. And the
//! client-side heal from REPL-33's N5: a `Spawn` older than a buffered state the prune dropped
//! asks for full state.

mod common;

use common::raw::*;
use common::*;
use euc_ecs::Component;
use euc_reflect::Reflect;
use euc_replication::{NetRemoved, NetReplicated, Replicated, ReplicationError};
use euc_transport::NetCodec;

/// The change events of the last receive: a schedule run makes them readable.
fn changes(raw: &mut RawServer) -> (Vec<NetReplicated<Position>>, Vec<NetRemoved>) {
    raw.client.world.run_schedule();
    (
        raw.client.world.read_events(),
        raw.client.world.read_events(),
    )
}

#[test]
fn replicated_events_fire_on_change_only() {
    let mut raw = RawServer::ready_with(|c| c.notify::<Position>().unwrap());
    assert!(matches!(
        raw.client.core.notify::<Pose>(),
        Err(ReplicationError::NotifyClosed)
    ));
    let pos = raw.cid::<Position>();
    let id = raw.client.registry.net_id::<Position>().unwrap();
    let a = net(3, 0);
    let s = raw.events(spawn(10, a, position(pos, 1.0)));
    raw.step(&[s]).as_ref().unwrap();
    let p = raw.proxy(a).unwrap();
    assert_eq!(
        changes(&mut raw),
        (vec![NetReplicated::new(p, a, 10)], vec![])
    );

    // The same value again: nothing.
    let same = raw.snapshot(chunk(12, vec![(a, Box::new(position(pos, 1.0)))]));
    assert_eq!(raw.step(&[same]).as_ref().unwrap().full_states, 1);
    assert_eq!(changes(&mut raw), (vec![], vec![]));

    // A new value: one event, at its tick.
    let moved = raw.snapshot(chunk(13, vec![(a, Box::new(position(pos, 2.0)))]));
    raw.step(&[moved]).as_ref().unwrap();
    assert_eq!(
        changes(&mut raw),
        (vec![NetReplicated::new(p, a, 13)], vec![])
    );

    // An older state is not applied, so it sends nothing.
    let late = raw.snapshot(chunk(11, vec![(a, Box::new(position(pos, 5.0)))]));
    assert_eq!(raw.step(&[late]).as_ref().unwrap().dropped_stale, 1);
    assert_eq!(changes(&mut raw), (vec![], vec![]));

    // Removed from a proxy that stays.
    let gone = raw.snapshot(chunk(14, vec![(a, Box::new(none))]));
    raw.step(&[gone]).as_ref().unwrap();
    let removed = NetRemoved {
        entity: p,
        net: a,
        component: id,
        tick: 14,
    };
    assert_eq!(changes(&mut raw), (vec![], vec![removed]));

    // An `events` component value is a change too; a despawn sends `NetDespawned` only.
    let back = raw.snapshot(chunk(15, vec![(a, Box::new(position(pos, 3.0)))]));
    raw.step(&[back]).as_ref().unwrap();
    assert_eq!(changes(&mut raw).0, [NetReplicated::new(p, a, 15)]);
    let d = raw.events(despawn(16, a));
    raw.step(&[d]).as_ref().unwrap();
    assert_eq!(changes(&mut raw), (vec![], vec![]));

    // A client that turned nothing on sends no change event.
    let mut quiet = RawServer::ready();
    let s = quiet.events(spawn(10, a, position(pos, 1.0)));
    let moved = quiet.snapshot(chunk(13, vec![(a, Box::new(position(pos, 2.0)))]));
    quiet.step(&[s, moved]).as_ref().unwrap();
    assert_eq!(changes(&mut quiet), (vec![], vec![]));
}

/// A replicated type this registry does not hold.
#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct Stray {
    #[net(bits = 8)]
    pub n: u8,
}
impl Component for Stray {}

#[test]
fn notify_refuses_a_type_not_registered() {
    let mut s = Session::new(1);
    assert!(matches!(
        s.clients[0].core.notify::<Stray>(),
        Err(ReplicationError::ComponentNotRegistered { .. })
    ));
}

/// REPL-33's N5: a state newer than a `Spawn` was buffered, then dropped by the prune before
/// the `Spawn` came. The client asks for full state in that receive's `SnapshotNack`, rather than
/// hold the `Spawn`'s older state while the server counts the newer one acked.
#[test]
fn a_spawn_older_than_a_pruned_state_asks_for_full_state() {
    let mut raw = RawServer::ready();
    let pos = raw.cid::<Position>();
    let (e, b) = (net(5, 0), net(6, 0));
    let ahead = raw.snapshot(chunk(30, vec![(e, Box::new(position(pos, 4.0)))]));
    assert_eq!(raw.step(&[ahead]).as_ref().unwrap().buffered, 1);
    // A second later, by the newest tick: e's buffered state goes.
    let later = raw.snapshot(chunk(100, vec![(b, Box::new(position(pos, 1.0)))]));
    assert_eq!(raw.step(&[later]).as_ref().unwrap().buffer_dropped, 1);
    let s = raw.events(spawn(20, e, position(pos, 3.0)));
    let r = raw.step(&[s]).as_ref().unwrap().clone();
    assert_eq!((r.spawned, r.pruned_heals, r.nacks_sent), (1, 1, 1));

    // A `Spawn` newer than what the prune dropped needs nothing.
    let f = net(7, 0);
    let ahead = raw.snapshot(chunk(110, vec![(f, Box::new(position(pos, 4.0)))]));
    raw.step(&[ahead]).as_ref().unwrap();
    let later = raw.snapshot(chunk(200, vec![(b, Box::new(position(pos, 1.0)))]));
    assert_eq!(raw.step(&[later]).as_ref().unwrap().buffer_dropped, 1);
    let s = raw.events(spawn(150, f, position(pos, 3.0)));
    let r = raw.step(&[s]).as_ref().unwrap().clone();
    assert_eq!((r.spawned, r.pruned_heals, r.nacks_sent), (1, 0, 0));
}
