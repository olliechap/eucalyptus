//! Ownership and the owner slot end to end (REPL-08): scheduled and direct owner changes, what
//! each client is told and when, owned resend, the slot, full-state requests, and that no client
//! message changes ownership.

mod common;

use common::*;
use euc_ecs::{Entity, Resource, World};
use euc_replication::{
    NetOwnership, NetReplicate, Owner, OwnerChange, ReplicationCommandsExt, ReplicationError,
    SendMode,
};
use euc_transport::{ConnectionId, JitterModel, LinkModel, LossModel, NetConditioner};

fn link(seed: u64, loss: f32, reorder_p: f32) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 30.0,
            jitter: JitterModel::Normal { sigma_ms: 8.0 },
            loss: LossModel::Random { p: loss },
            reorder_p,
            ..LinkModel::default()
        },
        seed,
    )
}

fn clean(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(LinkModel::default(), seed)
}

fn blackout(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            loss: LossModel::Random { p: 1.0 },
            ..LinkModel::default()
        },
        seed,
    )
}

/// A generic prop: a position, owner-only `Ammo` and a `SkipOwner` `Pose`.
fn prop(s: &mut Session) -> Entity {
    let class = s.class("prop");
    let w = &mut s.server.world;
    let e = w.spawn();
    w.insert(
        e,
        NetReplicate {
            class,
            template: None,
        },
    )
    .unwrap();
    w.insert(e, Position { x: 1.0, y: 2.0 }).unwrap();
    w.insert(e, Ammo { rounds: 30 }).unwrap();
    w.insert(e, Pose { lean: 0.5 }).unwrap();
    e
}

fn with_position(s: &mut Session, x: f32) -> Entity {
    let e = s.spawn();
    s.server.world.insert(e, Position { x, y: 0.0 }).unwrap();
    e
}

/// Client `i`'s id for its own server connection: the `Owner` replication gives its proxies.
fn own_id(s: &Session, i: usize) -> ConnectionId {
    s.clients[i]
        .endpoint
        .connections()
        .find(|c| c.is_connected())
        .unwrap()
        .id()
}

fn client_owner(s: &Session, i: usize, e: Entity) -> Option<Owner> {
    let p = s.proxy(i, e)?;
    s.clients[i].world.get::<Owner>(p).copied()
}

/// Whether client `i`'s proxy of `e` holds `Ammo` and `Pose`.
fn holds(s: &Session, i: usize, e: Entity) -> (bool, bool) {
    let p = s.proxy(i, e).unwrap();
    let w = &s.clients[i].world;
    (w.get::<Ammo>(p).is_some(), w.get::<Pose>(p).is_some())
}

/// Client `i`'s position x of `e`, rounded off its quantisation.
fn x_of(s: &Session, i: usize, e: Entity) -> Option<i32> {
    let p = s.proxy(i, e)?;
    s.clients[i]
        .world
        .get::<Position>(p)
        .map(|p| p.x.round() as i32)
}

fn ownership_events(s: &Session, i: usize) -> Vec<NetOwnership> {
    s.clients[i].world.read_events::<NetOwnership>()
}

/// What a server `Tick` system saw of `e`'s `Owner`, by tick.
#[derive(Default)]
struct Watch(Vec<(u64, Option<Owner>)>);
impl Resource for Watch {}

/// Turns simulation on, with a server `Tick` system recording `e`'s `Owner` every tick.
fn watch(s: &mut Session, e: Entity) {
    s.simulate = true;
    s.server.world.insert_resource(Watch::default());
    s.server
        .world
        .add_system("watch owner", move |w: &mut World| {
            let tick = w.resource::<SessionTick>().unwrap().0;
            let owner = w.get::<Owner>(e).copied();
            w.resource_mut::<Watch>().unwrap().0.push((tick, owner));
        });
}

fn seen(s: &Session, tick: u64) -> Option<Owner> {
    let watch = s.server.world.resource::<Watch>().unwrap();
    watch
        .0
        .iter()
        .find(|(t, _)| *t == tick)
        .unwrap_or_else(|| panic!("no tick {tick} seen"))
        .1
}

#[test]
fn vehicle_entry_transfers_ownership() {
    vehicle_entry_in(SendMode::Delta, false);
}

#[test]
fn vehicle_entry_transfers_ownership_full_state() {
    vehicle_entry_in(SendMode::FullState, false);
}

#[test]
fn vehicle_entry_transfers_ownership_under_loss() {
    vehicle_entry_in(SendMode::Delta, true);
}

#[test]
fn vehicle_entry_transfers_ownership_under_loss_full_state() {
    vehicle_entry_in(SendMode::FullState, true);
}

/// Client 0 drives a pawn and enters a prop at a stamped tick, then leaves it; client 1 watches.
fn vehicle_entry_in(mode: SendMode, lossy: bool) {
    let mut s = if lossy {
        Session::with(2, |i| Some(link(40 + i as u64, 0.1, 0.05)), |_| {})
    } else {
        Session::new(2)
    };
    s.set_mode(mode);
    s.connect_all();
    let pawn = s.spawn();
    s.server
        .world
        .insert(pawn, Position { x: 0.0, y: 0.0 })
        .unwrap();
    s.own(pawn, 0);
    let prop = prop(&mut s);
    watch(&mut s, prop);
    s.run(if lossy { 90 } else { 3 });
    let (c0, me) = (s.server_conn(0).unwrap(), own_id(&s, 0));
    let net = s.server.core.net_entity(prop).unwrap();
    // The pawn's proxy is owned from its `Spawn`, on client 0 only.
    assert_eq!(client_owner(&s, 0, pawn), Some(Owner(me)));
    assert_eq!(client_owner(&s, 1, pawn), None);
    assert_eq!(client_owner(&s, 0, prop), None);
    let lead = if lossy { 40 } else { 5 };

    // Entry.
    let t = s.tick + lead;
    s.server.world.set_owner(prop, Some(c0), Some(t));
    let mut told = None;
    let mut events = 0;
    let mut late = 0;
    let mut watcher_updates = 0;
    while s.tick < t + lead {
        if s.tick == t + 2 {
            s.server.world.insert(prop, Pose { lean: -0.5 }).unwrap();
        }
        s.step();
        let tick = s.tick;
        let r0 = s.clients[0].last.as_ref().unwrap().clone();
        let r1 = s.clients[1].last.as_ref().unwrap().clone();
        late += r0.ownership_late;
        watcher_updates += r1.updated;
        for ev in ownership_events(&s, 0) {
            assert_eq!(
                (ev.net, ev.owned, ev.at_tick),
                (net, true, t),
                "tick {tick}"
            );
            told.get_or_insert(tick);
            events += 1;
        }
        assert!(ownership_events(&s, 1).is_empty(), "tick {tick}");
        let heard = s.clients[0].core.server_tick().unwrap();
        let owner = client_owner(&s, 0, prop);
        let (ammo, pose) = holds(&s, 0, prop);
        // Never ahead of the server's stream.
        if owner.is_some() || ammo {
            assert!(heard >= t, "tick {tick}: heard {heard}");
        }
        assert!(owner.is_none_or(|o| o == Owner(me)));
        // The watcher never gets owner-only data, and keeps the `SkipOwner` pose.
        assert_eq!(holds(&s, 1, prop), (false, true), "tick {tick}");
        assert_eq!(client_owner(&s, 1, prop), None);
        if !lossy {
            assert_eq!(owner.is_some(), tick >= t, "tick {tick}");
            // Snapshot `t` is the first with owner-only data, and is full state.
            assert_eq!((ammo, pose), (tick >= t, tick < t), "tick {tick}");
            if tick == t {
                assert!(r0.full_states >= 1, "{r0:?}");
            }
            if mode == SendMode::Delta {
                assert_eq!(r1.full_states, 0, "tick {tick}: {r1:?}");
            }
            s.check_complete().unwrap();
        }
    }
    // The server's simulation switches on exactly `t`.
    assert_eq!(seen(&s, t - 1), None);
    assert_eq!(seen(&s, t), Some(Owner(c0)));
    let told = told.expect("client 0 was told");
    assert_eq!(events, 1, "one `NetOwnership` for the entry");
    if !lossy {
        assert!(told < t, "told at {told}, effective {t}");
        assert_eq!(late, 0);
        // The watcher saw the pose change and nothing else.
        assert_eq!(watcher_updates, 1);
    }

    // Exit.
    let t2 = s.tick + lead;
    s.server.world.set_owner(prop, None, Some(t2));
    let mut told = None;
    let mut events = 0;
    while s.tick < t2 + lead {
        s.step();
        let tick = s.tick;
        for ev in ownership_events(&s, 0) {
            assert_eq!(
                (ev.net, ev.owned, ev.at_tick),
                (net, false, t2),
                "tick {tick}"
            );
            told.get_or_insert(tick);
            events += 1;
        }
        assert!(ownership_events(&s, 1).is_empty(), "tick {tick}");
        if !lossy {
            assert_eq!(
                client_owner(&s, 0, prop).is_some(),
                tick < t2,
                "tick {tick}"
            );
            assert_eq!(holds(&s, 0, prop), (tick < t2, tick >= t2), "tick {tick}");
            s.check_complete().unwrap();
        }
    }
    assert_eq!(seen(&s, t2 - 1), Some(Owner(c0)));
    assert_eq!(seen(&s, t2), None);
    assert!(told.is_some());
    assert_eq!(events, 1, "one `NetOwnership` for the exit");

    if lossy {
        for (i, c) in s.clients.iter_mut().enumerate() {
            assert!(c.endpoint.set_conditioner(&clean(60 + i as u64)));
        }
        s.run(60);
    }
    s.check_complete().unwrap();
    assert_eq!(client_owner(&s, 0, prop), None);
    assert_eq!(holds(&s, 0, prop), (false, true));
    assert_eq!(client_owner(&s, 0, pawn), Some(Owner(me)));
    let state = s.clients[0].core.ownership(net).unwrap();
    assert!(!state.owned);
}

#[test]
fn late_scheduled_change_applies_next_tick() {
    let mut s = Session::new(1);
    s.connect_all();
    let prop = prop(&mut s);
    watch(&mut s, prop);
    s.run(3);
    let (c0, me) = (s.server_conn(0).unwrap(), own_id(&s, 0));
    let net = s.server.core.net_entity(prop).unwrap();
    // A tick already past: it takes effect on the next tick the server runs.
    s.server.world.set_owner(prop, Some(c0), Some(s.tick - 2));
    s.step();
    let t = s.tick;
    assert_eq!(seen(&s, t - 1), None);
    assert_eq!(seen(&s, t), Some(Owner(c0)));
    let events = ownership_events(&s, 0);
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].net, events[0].owned, events[0].at_tick),
        (net, true, t)
    );
    let r = s.clients[0].last.as_ref().unwrap();
    assert_eq!((r.ownership, r.ownership_late), (1, 0));
    assert_eq!(client_owner(&s, 0, prop), Some(Owner(me)));
    assert!(s.server.world.get::<OwnerChange>(prop).is_none());
    s.check_complete().unwrap();
}

#[test]
fn scheduled_owner_can_be_replaced_and_cancelled() {
    let mut s = Session::new(2);
    s.connect_all();
    let prop = prop(&mut s);
    watch(&mut s, prop);
    s.run(3);
    let (c0, c1) = (s.server_conn(0).unwrap(), s.server_conn(1).unwrap());
    let net = s.server.core.net_entity(prop).unwrap();

    // Scheduled for client 0, then replaced by client 1 before it takes effect.
    let t = s.tick + 8;
    s.server.world.set_owner(prop, Some(c0), Some(t));
    s.run(2);
    let pending = s.clients[0].core.ownership(net).unwrap().pending;
    assert_eq!(pending, Some((true, t)));
    s.server.world.set_owner(prop, Some(c1), Some(t));
    while s.tick < t + 3 {
        s.step();
        assert_eq!(client_owner(&s, 0, prop), None, "tick {}", s.tick);
        assert_eq!(client_owner(&s, 1, prop).is_some(), s.tick >= t);
        s.check_complete().unwrap();
    }
    assert_eq!(seen(&s, t), Some(Owner(c1)));
    assert!(!s.clients[0].core.ownership(net).unwrap().owned);
    assert!(s.clients[1].core.ownership(net).unwrap().owned);

    // Scheduled back to client 0, then cancelled: client 1 keeps it.
    let t3 = s.tick + 8;
    s.server.world.set_owner(prop, Some(c0), Some(t3));
    s.run(2);
    assert_eq!(
        s.clients[0].core.ownership(net).unwrap().pending,
        Some((true, t3))
    );
    s.server.world.remove::<OwnerChange>(prop).unwrap();
    let mut withdrawn = false;
    while s.tick < t3 + 3 {
        s.step();
        withdrawn |= ownership_events(&s, 0).iter().any(|e| !e.owned);
        assert_eq!(client_owner(&s, 0, prop), None, "tick {}", s.tick);
        assert!(client_owner(&s, 1, prop).is_some());
        s.check_complete().unwrap();
    }
    assert!(withdrawn, "client 0 was told the change is off");
    assert_eq!(seen(&s, t3), Some(Owner(c1)));
    assert!(!s.clients[0].core.ownership(net).unwrap().owned);
}

#[test]
fn direct_owner_writes_still_work() {
    let mut s = Session::new(2);
    s.connect_all();
    let prop = prop(&mut s);
    s.simulate = true;
    s.run(3);
    let (c0, c1) = (s.server_conn(0).unwrap(), s.server_conn(1).unwrap());
    let net = s.server.core.net_entity(prop).unwrap();
    s.own(prop, 0);
    s.step();
    let t = s.tick;
    let events = ownership_events(&s, 0);
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].owned, events[0].at_tick), (true, t));
    assert!(client_owner(&s, 0, prop).is_some());
    assert_eq!(holds(&s, 0, prop), (true, false));
    s.check_complete().unwrap();
    // Straight to client 1: both are told, on the same tick.
    s.server.world.insert(prop, Owner(c1)).unwrap();
    s.step();
    assert!(!ownership_events(&s, 0)[0].owned);
    assert!(ownership_events(&s, 1)[0].owned);
    assert!(client_owner(&s, 0, prop).is_none() && client_owner(&s, 1, prop).is_some());
    s.check_complete().unwrap();
    // A direct write cancels a pending change.
    s.server.world.set_owner(prop, Some(c0), Some(s.tick + 5));
    s.step();
    s.server.world.set_owner(prop, None, None);
    let end = s.tick + 8;
    while s.tick < end {
        s.step();
        assert!(client_owner(&s, 0, prop).is_none() && client_owner(&s, 1, prop).is_none());
        s.check_complete().unwrap();
    }
    assert!(s.server.world.get::<Owner>(prop).is_none());
    assert!(!s.clients[0].core.ownership(net).unwrap().owned);
    assert!(!s.clients[1].core.ownership(net).unwrap().owned);
}

#[test]
fn client_owner_writes_are_restored() {
    let mut s = Session::new(1);
    s.connect_all();
    let pawn = with_position(&mut s, 1.0);
    s.own(pawn, 0);
    let prop = prop(&mut s);
    s.run(3);
    let me = own_id(&s, 0);
    let (pp, qp) = (s.proxy(0, pawn).unwrap(), s.proxy(0, prop).unwrap());
    let w = &mut s.clients[0].world;
    w.remove::<Owner>(pp).unwrap();
    w.insert(qp, Owner(me)).unwrap();
    s.step();
    assert_eq!(s.clients[0].last.as_ref().unwrap().owner_restored, 2);
    assert_eq!(client_owner(&s, 0, pawn), Some(Owner(me)));
    assert_eq!(client_owner(&s, 0, prop), None);
    // The server never heard of it.
    assert!(s.server.world.get::<Owner>(prop).is_none());
    s.check_complete().unwrap();
    s.step();
    assert_eq!(s.clients[0].last.as_ref().unwrap().owner_restored, 0);
}

#[test]
fn owned_entities_resend_until_acked() {
    let mut s = Session::with(1, |_| Some(clean(2)), |_| {});
    s.connect_all();
    let owned = with_position(&mut s, 1.0);
    let other = with_position(&mut s, 1.0);
    s.own(owned, 0);
    s.run(5);
    s.check_complete().unwrap();
    assert!(s.clients[0].endpoint.set_conditioner(&blackout(3)));
    for e in [owned, other] {
        s.server
            .world
            .insert(e, Position { x: 9.0, y: 0.0 })
            .unwrap();
    }
    s.step();
    assert!(s.clients[0].endpoint.set_conditioner(&clean(4)));
    // Nothing changes on the server from here.
    s.step();
    assert_eq!(x_of(&s, 0, owned), Some(9), "owned: resent the next tick");
    assert_eq!(
        x_of(&s, 0, other),
        Some(1),
        "unowned: waits for loss detection"
    );
    let mut waited = 1;
    while x_of(&s, 0, other) != Some(9) {
        assert!(waited < 60, "the unowned entity never arrived");
        s.step();
        waited += 1;
    }
    assert!(waited >= 2);
    s.check_complete().unwrap();
}

#[test]
fn owned_resends_are_capped() {
    let mut s = Session::with(1, |_| Some(clean(2)), |_| {});
    s.connect_all();
    let entities: Vec<Entity> = (0..12).map(|_| with_position(&mut s, 1.0)).collect();
    for e in &entities {
        s.own(*e, 0);
    }
    s.run(5);
    let write = |s: &mut Session, x: f32| {
        for e in &entities {
            s.server.world.insert(*e, Position { x, y: 0.0 }).unwrap();
        }
    };
    write(&mut s, 2.0);
    s.step();
    assert_eq!(s.last_send.owned_resends_deferred, 4, "{:?}", s.last_send);
    s.check_complete().unwrap();
    assert!(s.clients[0].endpoint.set_conditioner(&blackout(5)));
    write(&mut s, 9.0);
    s.step();
    assert!(s.clients[0].endpoint.set_conditioner(&clean(6)));
    s.step();
    let arrived = entities
        .iter()
        .filter(|e| x_of(&s, 0, **e) == Some(9))
        .count();
    assert_eq!(arrived, 8, "eight resent at once, four on loss");
    for _ in 0..60 {
        s.step();
        if s.check_all().is_ok() {
            break;
        }
    }
    s.check_complete().unwrap();
}

/// REPL-07 review (PR #385, R1): while changed owned entities fill the cap of 8 a send, the
/// unchanged ones still take turns. Each idle entity is written within 2·I ticks of its last
/// write (I idle entities), and at most one idle entity is written a send.
#[test]
fn idle_owned_entities_take_turns_behind_a_full_cap() {
    let mut s = Session::with(1, |_| Some(clean(2)), |_| {});
    s.connect_all();
    let changing: Vec<Entity> = (0..9).map(|_| with_position(&mut s, 1.0)).collect();
    let idle: Vec<Entity> = (0..3).map(|_| with_position(&mut s, 1.0)).collect();
    for e in changing.iter().chain(&idle) {
        s.own(*e, 0);
    }
    s.run(10);
    let conn = s.server_conn(0).unwrap();
    let idle_nets: Vec<euc_replication::NetEntity> = idle
        .iter()
        .map(|e| s.server.core.net_entity(*e).unwrap())
        .collect();
    let mut last: Vec<Option<u64>> = vec![None; idle.len()];
    let bound = 2 * idle.len() as u64;
    for k in 0..120u64 {
        for e in &changing {
            let x = 2.0 + k as f32;
            s.server.world.insert(*e, Position { x, y: 0.0 }).unwrap();
        }
        s.step();
        let (sent, _) = s.server.core.sent_at(conn, s.tick);
        let written: Vec<usize> = (0..idle.len())
            .filter(|&i| sent.contains(&idle_nets[i]))
            .collect();
        assert!(
            written.len() <= 1,
            "tick {}: {} idle entities written",
            s.tick,
            written.len()
        );
        for i in written {
            last[i] = Some(s.tick);
        }
        if k >= 20 {
            for (i, at) in last.iter().enumerate() {
                let at = at.expect("an idle entity was never written");
                assert!(
                    s.tick - at <= bound,
                    "idle entity {i} last written at {at}, now {}",
                    s.tick
                );
            }
        }
    }
}

#[test]
fn owner_slot_round_trips() {
    let mut s = Session::new(1);
    let slot_for = |tick: u64| -> Vec<u8> {
        tick.to_le_bytes()
            .iter()
            .copied()
            .cycle()
            .take(20)
            .collect()
    };
    // Set from the first tick the connection exists: nothing goes before the `Hello` is acked.
    let mut hello_tick = None;
    for _ in 0..100 {
        if let Some(c) = s.server_conn(0) {
            s.server
                .core
                .set_owner_slot(c, &slot_for(s.tick + 1))
                .unwrap();
        }
        s.step();
        if hello_tick.is_none() {
            hello_tick = s.clients[0].core.server_tick();
        }
        if let Some((tick, bytes)) = s.clients[0].core.take_owner_slot() {
            let hello = hello_tick.expect("a slot before the `Hello`");
            assert!(tick > hello, "slot at {tick}, `Hello` at {hello}");
            assert_eq!(bytes, slot_for(tick).as_slice());
            break;
        }
    }
    s.connect_all();
    let c = s.server_conn(0).unwrap();
    // With nothing replicated, every set slot goes in an empty `SnapshotMsg`, handed over once.
    s.record = true;
    for _ in 0..20 {
        s.server
            .core
            .set_owner_slot(c, &slot_for(s.tick + 1))
            .unwrap();
        s.step();
        let snapshots = s.clients[0].received.last().unwrap().iter();
        assert_eq!(
            snapshots
                .filter(|(ch, _)| *ch == s.channels.snapshot.0)
                .count(),
            1
        );
        assert_eq!(s.clients[0].last.as_ref().unwrap().owner_slots, 1);
        let tick = s.tick;
        let core = &mut s.clients[0].core;
        assert_eq!(
            core.take_owner_slot(),
            Some((tick, slot_for(tick).as_slice()))
        );
        assert_eq!(core.take_owner_slot(), None);
    }
    // Not set: nothing is sent.
    s.step();
    let snapshots = s.clients[0].received.last().unwrap().iter();
    assert_eq!(
        snapshots
            .filter(|(ch, _)| *ch == s.channels.snapshot.0)
            .count(),
        0
    );
    assert_eq!(s.clients[0].core.take_owner_slot(), None);
    // At most 64 bytes.
    s.server.core.set_owner_slot(c, &[7; 64]).unwrap();
    assert!(matches!(
        s.server.core.set_owner_slot(c, &[7; 65]),
        Err(ReplicationError::Protocol { .. })
    ));
}

#[test]
fn owner_slot_survives_reordering() {
    let mut s = Session::with(1, |_| Some(link(9, 0.0, 0.3)), |_| {});
    s.connect_all();
    let c = s.server_conn(0).unwrap();
    let mut last = 0;
    let mut taken = 0;
    for _ in 0..200 {
        let tick = s.tick + 1;
        s.server
            .core
            .set_owner_slot(c, &tick.to_le_bytes())
            .unwrap();
        s.step();
        if let Some((tick, bytes)) = s.clients[0].core.take_owner_slot() {
            assert!(tick > last, "slot {tick} after {last}");
            assert_eq!(bytes, tick.to_le_bytes());
            last = tick;
            taken += 1;
        }
    }
    // Slots overtaken by a newer one are skipped, never handed over late.
    assert!(taken > 80, "{taken}");
}

#[test]
fn request_full_state_sends_full_states() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = with_position(&mut s, 0.0);
    let mut x = 0.0;
    let mut tick = |s: &mut Session| {
        x += 1.0;
        s.server.world.insert(e, Position { x, y: 0.0 }).unwrap();
        s.step();
        s.check_complete().unwrap();
        s.clients[0].last.as_ref().unwrap().clone()
    };
    for _ in 0..5 {
        tick(&mut s);
    }
    let r = tick(&mut s);
    assert_eq!((r.deltas, r.full_states), (1, 0));
    let net = s.server.core.net_entity(e).unwrap();
    // An entity the client does not hold is ignored.
    let unknown = euc_replication::NetEntity::new(900, 0).unwrap();
    s.clients[0].core.request_full_state(&[unknown, net]);
    let r = tick(&mut s);
    assert_eq!(r.nacks_sent, 1);
    let mut full = 0;
    let mut nacks = 0;
    for _ in 0..4 {
        let r = tick(&mut s);
        full += r.full_states;
        nacks += s.last_send.nacks;
    }
    assert_eq!((full, nacks), (1, 1));
}

#[test]
fn client_cannot_claim_ownership() {
    let mut s = Session::new(2);
    s.connect_all();
    let pawn = with_position(&mut s, 0.0);
    s.own(pawn, 0);
    let prop = prop(&mut s);
    s.run(3);
    s.check_complete().unwrap();
    let net = |e| u64::from(s.server.core.net_entity(e).unwrap().to_bits());
    let (pawn_net, prop_net) = (net(pawn), net(prop));
    let tick = s.tick;
    let ammo = u64::from(s.server.registry.net_id::<Ammo>().unwrap().index());
    let events = [
        // `Ownership` of the prop and of client 0's pawn.
        message(|w| {
            w.write_bits(7, 8).unwrap();
            w.write_bits(tick, 64).unwrap();
            w.write_bits(prop_net, 32).unwrap();
            w.write_bool(true).unwrap();
            w.write_bits(tick, 64).unwrap();
        }),
        message(|w| {
            w.write_bits(7, 8).unwrap();
            w.write_bits(tick, 64).unwrap();
            w.write_bits(pawn_net, 32).unwrap();
            w.write_bool(true).unwrap();
            w.write_bits(tick, 64).unwrap();
        }),
        // A `Spawn` of the prop with the owned bit.
        message(|w| {
            w.write_bits(2, 8).unwrap();
            w.write_bits(tick, 64).unwrap();
            w.write_bits(prop_net, 32).unwrap();
            w.write_bits(1, 16).unwrap();
            w.write_bool(false).unwrap();
            w.write_bool(true).unwrap();
            w.write_varuint(0).unwrap();
        }),
        // An `EventState` writing the prop's ammo.
        message(|w| {
            w.write_bits(4, 8).unwrap();
            w.write_bits(tick, 64).unwrap();
            w.write_bits(prop_net, 32).unwrap();
            w.write_varuint(ammo).unwrap();
            w.write_bool(true).unwrap();
            w.write_bits(5, 10).unwrap();
        }),
    ];
    // A `SnapshotMsg` with an owner slot.
    let snapshot = message(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_varuint(3).unwrap();
        for b in [1, 2, 3] {
            w.write_bits(b, 8).unwrap();
        }
        // No groups, no despawn hints.
        w.write_varuint(0).unwrap();
        w.write_varuint(0).unwrap();
    });
    let (ev, sn) = (s.channels.events, s.channels.snapshot);
    let conn = s.clients[1].endpoint.connections_mut().next().unwrap();
    for m in &events {
        conn.send(ev, m).unwrap();
    }
    conn.send(sn, &snapshot).unwrap();
    let mut nacks_dropped = 0;
    for _ in 0..4 {
        s.step();
        nacks_dropped += s.last_send.nacks_dropped;
    }
    // A server kind from a client is a protocol error since REPL-05: the client is
    // disconnected, and nothing it sent changes ownership. The snapshot is not taken for a nack.
    assert!(s.server_conn(1).is_none(), "disconnected");
    assert_eq!(nacks_dropped, 0);
    assert!(s.server.world.get::<Owner>(prop).is_none());
    assert_eq!(
        s.server.world.get::<Owner>(pawn),
        Some(&Owner(s.server_conn(0).unwrap()))
    );
    assert!(s.server_conn(0).is_some(), "the other client stays");
}

#[test]
fn a_pending_change_follows_its_spawn() {
    let mut s = Session::new(1);
    s.connect_all();
    s.simulate = true;
    let c0 = s.server_conn(0).unwrap();
    let prop = prop(&mut s);
    let t = s.tick + 6;
    s.server.world.set_owner(prop, Some(c0), Some(t));
    s.step();
    // The `Spawn` (not owned yet) and the `Ownership` arrive on the same tick, in that order.
    let net = s.server.core.net_entity(prop).unwrap();
    let events = ownership_events(&s, 0);
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].net, events[0].owned, events[0].at_tick),
        (net, true, t)
    );
    let state = s.clients[0].core.ownership(net).unwrap();
    assert!(!state.owned);
    assert_eq!(state.pending, Some((true, t)));
    while s.tick < t + 1 {
        s.step();
        assert_eq!(client_owner(&s, 0, prop).is_some(), s.tick >= t);
        s.check_complete().unwrap();
    }
}
