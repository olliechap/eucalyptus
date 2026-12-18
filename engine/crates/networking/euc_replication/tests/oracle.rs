//! The full-state oracle end to end over loopback: convergence, conditions, the per-client
//! view, ids and determinism (REPL-03), in both send modes (REPL-04).

mod common;

use common::*;
use euc_ecs::Entity;
use euc_replication::{NetEntity, NetId, NetReplicate, Owner, SendMode};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

/// Seeded churn on the server: spawns, writes, removals, owner moves and despawns, over every
/// stream and condition.
struct Churn {
    rng: Rng,
    live: Vec<Entity>,
}

impl Churn {
    fn new(seed: u64) -> Self {
        Self {
            rng: Rng(seed),
            live: Vec::new(),
        }
    }

    fn tick(&mut self, s: &mut Session) {
        let clients = s.clients.len();
        if self.live.len() < 24 && self.rng.chance(40) {
            let e = s.spawn();
            let x = self.rng.unit() * 500.0;
            s.server.world.insert(e, Position { x, y: -x }).unwrap();
            if self.rng.chance(50) {
                s.server
                    .world
                    .insert(e, Label(self.rng.next_u64() as u32))
                    .unwrap();
            }
            self.live.push(e);
        }
        let n = self.live.len();
        for _ in 0..3 {
            if n == 0 {
                break;
            }
            let e = self.live[self.rng.below(n as u64) as usize];
            let owner = self.rng.below(clients as u64 + 1) as usize;
            let conn = if owner < clients {
                s.server_conn(owner)
            } else {
                None
            };
            let w = &mut s.server.world;
            match self.rng.below(12) {
                0 => w
                    .insert(
                        e,
                        Position {
                            x: self.rng.unit() * 500.0,
                            y: self.rng.unit(),
                        },
                    )
                    .unwrap(),
                1 => w
                    .insert(
                        e,
                        Ammo {
                            rounds: self.rng.below(1000) as u16,
                        },
                    )
                    .unwrap(),
                2 => w.remove::<Ammo>(e).unwrap(),
                3 => w
                    .insert(
                        e,
                        Pose {
                            lean: self.rng.unit(),
                        },
                    )
                    .unwrap(),
                4 => w.remove::<Pose>(e).unwrap(),
                5 => w.insert(e, Label(self.rng.next_u64() as u32)).unwrap(),
                6 => w.remove::<Label>(e).unwrap(),
                7 => w
                    .insert(
                        e,
                        Secret {
                            code: self.rng.next_u64() as u32,
                        },
                    )
                    .unwrap(),
                8 => w
                    .insert(
                        e,
                        Emote {
                            id: self.rng.below(16) as u8,
                        },
                    )
                    .unwrap(),
                9 => w.remove::<Emote>(e).unwrap(),
                10 => match conn {
                    Some(conn) => w.insert(e, Owner(conn)).unwrap(),
                    None => w.remove::<Owner>(e).unwrap(),
                },
                _ => w.insert(e, Plan(self.rng.below(200) as u8)).unwrap(),
            }
        }
        if n > 4 && self.rng.chance(8) {
            let at = self.rng.below(n as u64) as usize;
            let e = self.live.swap_remove(at);
            s.server.world.despawn(e).unwrap();
        }
    }
}

fn lossy(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 30.0,
            jitter: JitterModel::Normal { sigma_ms: 8.0 },
            loss: LossModel::Random { p: 0.1 },
            duplicate_p: 0.02,
            reorder_p: 0.05,
            ..LinkModel::default()
        },
        seed,
    )
}

fn clean(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(LinkModel::default(), seed)
}

#[test]
fn four_clients_converge_on_loopback() {
    four_clients_converge_on_loopback_in(SendMode::Delta);
}

#[test]
fn four_clients_converge_on_loopback_full_state() {
    four_clients_converge_on_loopback_in(SendMode::FullState);
}

fn four_clients_converge_on_loopback_in(mode: SendMode) {
    let mut s = Session::new(4);
    s.set_mode(mode);
    let mut churn = Churn::new(7);
    let mut owner_moves = 0;
    for _ in 0..300 {
        let before: Vec<Option<Owner>> = churn
            .live
            .iter()
            .map(|e| s.server.world.get::<Owner>(*e).copied())
            .collect();
        churn.tick(&mut s);
        owner_moves += churn
            .live
            .iter()
            .zip(&before)
            .filter(|(e, b)| s.server.world.get::<Owner>(**e).copied() != **b)
            .count();
        s.step();
        for c in &s.clients {
            c.last.as_ref().unwrap();
        }
        if s.clients.iter().all(|c| c.core.server_tick().is_some()) {
            s.check_all().unwrap();
        }
    }
    assert!(s.clients.iter().all(|c| c.core.server_tick().is_some()));
    assert!(owner_moves > 10, "{owner_moves}");
    s.run(5);
    s.check_complete().unwrap();
    let views: Vec<_> = (0..4)
        .map(|i| {
            s.server
                .core
                .view(&s.server.world, s.server_conn(i).unwrap())
                .unwrap()
        })
        .collect();
    assert!(views[0].len() > 5);
    // Conditions make the views differ between clients.
    assert!(views.windows(2).any(|w| w[0] != w[1]));
}

#[test]
fn converges_under_loss() {
    converges_under_loss_in(SendMode::Delta);
}

#[test]
fn converges_under_loss_full_state() {
    converges_under_loss_in(SendMode::FullState);
}

fn converges_under_loss_in(mode: SendMode) {
    let mut s = Session::with(3, |i| Some(lossy(100 + i as u64)), |_| {});
    s.set_mode(mode);
    let mut churn = Churn::new(11);
    for _ in 0..400 {
        churn.tick(&mut s);
        s.step();
        for c in &s.clients {
            c.last.as_ref().unwrap();
        }
    }
    for (i, c) in s.clients.iter_mut().enumerate() {
        assert!(c.endpoint.set_conditioner(&clean(200 + i as u64)));
    }
    s.run(60);
    s.check_complete().unwrap();
    assert!(
        s.server
            .core
            .view(&s.server.world, s.server_conn(0).unwrap())
            .unwrap()
            .len()
            > 5
    );
}

#[test]
fn late_joiner_gets_everything() {
    late_joiner_gets_everything_in(SendMode::Delta);
}

#[test]
fn late_joiner_gets_everything_full_state() {
    late_joiner_gets_everything_in(SendMode::FullState);
}

fn late_joiner_gets_everything_in(mode: SendMode) {
    let mut s = Session::new(1);
    s.set_mode(mode);
    s.connect_all();
    for i in 0..700 {
        let e = s.spawn();
        insert_bulk(&mut s.server.world, e, 2, i64::MIN + i as i64);
        s.server.world.insert(e, Label(i as u32)).unwrap();
    }
    let joiner = s.add_client();
    let (mut paced, mut blocked) = (0, 0);
    for _ in 0..600 {
        s.step();
        paced += s.last_send.mass_enter_paced;
        blocked += s.last_send.blocked;
        s.clients[joiner].last.as_ref().unwrap();
        if s.check_all().is_ok() && s.clients[joiner].core.map().len() == 700 {
            break;
        }
    }
    // Before REPL-31 the burst to the client already there passed the unacked cap; now all but
    // a share of it takes the catch-up path. A full-state source is not paced.
    match mode {
        SendMode::Delta => assert!(paced > 0, "the spawn burst should be paced as a mass enter"),
        _ => {
            assert_eq!(paced, 0);
            assert!(blocked > 0, "the spawn burst should pass the unacked cap");
        }
    }
    assert_eq!(s.clients[joiner].core.map().len(), 700);
    s.check_complete().unwrap();
}

#[test]
fn a_quiet_tick_visits_no_entity() {
    // REPL-20: once every client has every entity, the reliable path looks only at what
    // changed: nothing on a quiet tick, and only the new entity when one spawns.
    let mut s = Session::new(3);
    s.connect_all();
    for i in 0..200 {
        let e = s.spawn();
        insert_bulk(&mut s.server.world, e, 2, i as i64);
        s.server.world.insert(e, Label(i as u32)).unwrap();
    }
    for _ in 0..600 {
        s.step();
        if s.check_all().is_ok() && s.clients.iter().all(|c| c.core.map().len() == 200) {
            break;
        }
    }
    s.check_complete().unwrap();
    // Settle what the spawns left to look at once.
    for _ in 0..3 {
        s.step();
    }
    s.step();
    assert_eq!(s.last_send.reliable_visits, 0, "{:?}", s.last_send);
    let e = s.spawn();
    s.server.world.insert(e, Label(9_999)).unwrap();
    s.step();
    assert!(
        s.last_send.reliable_visits <= 3 * 2,
        "a spawn is looked at by each client's spawn and EventState steps: {:?}",
        s.last_send
    );
    s.step();
    s.step();
    assert_eq!(s.last_send.reliable_visits, 0, "{:?}", s.last_send);
    s.check_complete().unwrap();
}

#[test]
fn oversize_entity_goes_on_events() {
    let mut s = Session::new(2);
    s.connect_all();
    s.record = true;
    let e = s.spawn();
    let small = s.spawn();
    s.server
        .world
        .insert(small, Position { x: 1.0, y: 2.0 })
        .unwrap();
    s.step();
    let events = s.channels.events.0;
    // Snapshot-stream `EventState`s (kind 4) received by client 0 since the last call.
    let snapshot_event_states = |s: &mut Session| {
        let n = s.clients[0]
            .received
            .iter()
            .flatten()
            .filter(|(ch, p)| *ch == events && p[0] == 4)
            .count();
        s.clients[0].received.clear();
        n
    };
    // Ten full `Bulk`s pass one chunk; two fit.
    for (round, n, oversize) in [
        (1i64, 10usize, true),
        (2, 2, false),
        (3, 10, true),
        (4, 9, true),
        (5, 1, false),
    ] {
        insert_bulk(&mut s.server.world, e, n, i64::MIN + round);
        s.step();
        s.check_complete().unwrap();
        let sent = snapshot_event_states(&mut s);
        assert_eq!(sent > 0, oversize, "round {round}: {sent} `EventState`s");
        s.server
            .world
            .insert(
                small,
                Position {
                    x: round as f32,
                    y: 0.0,
                },
            )
            .unwrap();
        s.run(2);
        s.check_complete().unwrap();
        assert_eq!(s.last_send.too_big, 0);
        snapshot_event_states(&mut s);
    }
}

#[test]
fn tail_entities_are_not_starved() {
    let mut s = Session::new(1);
    s.set_mode(SendMode::FullState);
    s.connect_all();
    let entities: Vec<Entity> = (0..80).map(|_| s.spawn()).collect();
    for (round, _) in (0..30).enumerate() {
        for e in &entities {
            insert_bulk(&mut s.server.world, *e, 1, i64::MIN + round as i64);
        }
        s.step();
    }
    // About ten chunks a tick, against transport's four packets per flush.
    assert!(s.last_send.messages > 8, "{:?}", s.last_send);
    for _ in 0..40 {
        s.step();
        if s.check_all().is_ok() {
            return;
        }
    }
    s.check_complete().unwrap();
}

#[test]
fn owner_change_moves_owner_only_state() {
    owner_change_moves_owner_only_state_in(SendMode::Delta);
}

#[test]
fn owner_change_moves_owner_only_state_full_state() {
    owner_change_moves_owner_only_state_in(SendMode::FullState);
}

fn owner_change_moves_owner_only_state_in(mode: SendMode) {
    let mut s = Session::new(2);
    s.set_mode(mode);
    s.connect_all();
    let e = s.spawn();
    s.server.world.insert(e, Ammo { rounds: 30 }).unwrap();
    s.server.world.insert(e, Secret { code: 77 }).unwrap();
    s.server.world.insert(e, Pose { lean: 0.5 }).unwrap();
    s.server.world.insert(e, Emote { id: 3 }).unwrap();
    s.own(e, 0);
    s.step();
    s.check_complete().unwrap();
    let holds = |s: &Session, i: usize| {
        let p = s.proxy(i, e).unwrap();
        let w = &s.clients[i].world;
        (
            w.get::<Ammo>(p).is_some(),
            w.get::<Secret>(p).is_some(),
            w.get::<Pose>(p).is_some(),
            w.get::<Emote>(p).is_some(),
        )
    };
    assert_eq!(holds(&s, 0), (true, true, false, false));
    assert_eq!(holds(&s, 1), (false, false, true, true));
    s.own(e, 1);
    s.step();
    s.check_complete().unwrap();
    assert_eq!(holds(&s, 0), (false, false, true, true));
    assert_eq!(holds(&s, 1), (true, true, false, false));
    s.server.world.remove::<Owner>(e).unwrap();
    s.step();
    s.check_complete().unwrap();
    assert_eq!(holds(&s, 0), (false, false, true, true));
    assert_eq!(holds(&s, 1), (false, false, true, true));
}

#[test]
fn event_stream_removal_and_condition_change_arrive() {
    event_stream_removal_and_condition_change_arrive_in(SendMode::Delta);
}

#[test]
fn event_stream_removal_and_condition_change_arrive_full_state() {
    event_stream_removal_and_condition_change_arrive_in(SendMode::FullState);
}

fn event_stream_removal_and_condition_change_arrive_in(mode: SendMode) {
    let mut s = Session::new(1);
    s.set_mode(mode);
    s.connect_all();
    let e = s.spawn();
    s.server.world.insert(e, Label(5)).unwrap();
    s.server.world.insert(e, Secret { code: 1 }).unwrap();
    s.step();
    s.check_complete().unwrap();
    let p = s.proxy(0, e).unwrap();
    assert_eq!(s.clients[0].world.get::<Label>(p), Some(&Label(5)));
    assert!(s.clients[0].world.get::<Secret>(p).is_none());
    s.own(e, 0);
    s.step();
    assert_eq!(
        s.clients[0].world.get::<Secret>(p),
        Some(&Secret { code: 1 })
    );
    s.server.world.remove::<Label>(e).unwrap();
    s.step();
    s.check_complete().unwrap();
    assert!(s.clients[0].world.get::<Label>(p).is_none());
    // An equal write is not a change; a new value is.
    s.server.world.insert(e, Secret { code: 1 }).unwrap();
    s.step();
    assert_eq!(s.clients[0].last.as_ref().unwrap().updated, 0);
    s.server.world.insert(e, Secret { code: 2 }).unwrap();
    s.step();
    assert_eq!(s.clients[0].last.as_ref().unwrap().updated, 1);
    s.check_complete().unwrap();
}

#[test]
fn index_reuse_orders_despawn_before_spawn() {
    index_reuse_orders_despawn_before_spawn_in(SendMode::Delta);
}

#[test]
fn index_reuse_orders_despawn_before_spawn_full_state() {
    index_reuse_orders_despawn_before_spawn_in(SendMode::FullState);
}

fn index_reuse_orders_despawn_before_spawn_in(mode: SendMode) {
    // A tiny unacked cap and a lossy link make `WouldBlock` common.
    let mut s = Session::with(
        2,
        |i| Some(lossy(300 + i as u64)),
        |d| d.config.reliable_unacked_cap = 2 * 1024,
    );
    s.set_mode(mode);
    s.connect_all();
    let mut rng = Rng(5);
    let mut live: Vec<Entity> = Vec::new();
    let mut blocked = 0;
    let mut reused = false;
    for _ in 0..400 {
        if live.len() > 10 || (!live.is_empty() && rng.chance(30)) {
            let e = live.swap_remove(rng.below(live.len() as u64) as usize);
            s.server.world.despawn(e).unwrap();
        }
        for _ in 0..rng.below(4) {
            let e = s.spawn();
            s.server
                .world
                .insert(e, Label(rng.next_u64() as u32))
                .unwrap();
            insert_bulk(&mut s.server.world, e, 1, i64::MIN);
            live.push(e);
        }
        s.step();
        blocked += s.last_send.blocked;
        for e in &live {
            if s.server
                .core
                .net_entity(*e)
                .is_some_and(|n| n.generation() > 0)
            {
                reused = true;
            }
        }
        for c in &s.clients {
            // A `Spawn` over a held index would be refused as a protocol error.
            c.last.as_ref().unwrap();
            let mut indices: Vec<u32> = c.core.map().iter().map(|(n, _)| n.index()).collect();
            let all = indices.len();
            indices.dedup();
            assert_eq!(indices.len(), all, "two live proxies share an index");
        }
    }
    assert!(blocked > 0);
    assert!(reused);
    for (i, c) in s.clients.iter_mut().enumerate() {
        c.endpoint.set_conditioner(&clean(400 + i as u64));
    }
    s.run(120);
    s.check_complete().unwrap();
}

#[test]
fn net_id_is_restored() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = s.spawn();
    s.step();
    let net = s.server.core.net_entity(e).unwrap();
    assert_eq!(s.server.world.get::<NetId>(e), Some(&NetId(net)));
    s.server.world.remove::<NetId>(e).unwrap();
    s.step();
    assert_eq!(s.server.world.get::<NetId>(e), Some(&NetId(net)));
    s.server
        .world
        .insert(e, NetId(NetEntity::new(99, 9).unwrap()))
        .unwrap();
    s.step();
    assert_eq!(s.server.world.get::<NetId>(e), Some(&NetId(net)));
    let p = s.proxy(0, e).unwrap();
    assert_eq!(s.clients[0].world.get::<NetId>(p), Some(&NetId(net)));
    s.server.world.remove::<NetReplicate>(e).unwrap();
    s.step();
    assert!(s.server.world.get::<NetId>(e).is_none());
    assert!(s.server.core.net_entity(e).is_none());
    assert!(!s.clients[0].world.is_alive(p));
    s.check_complete().unwrap();
}

#[test]
fn net_id_follows_an_unknown_class() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = s.spawn();
    s.step();
    let p = s.proxy(0, e).unwrap();
    assert!(s.server.world.get::<NetId>(e).is_some());
    // A class from a registry with one more class: unknown to this one.
    let mut more = builder();
    more.register_class(euc_replication::NetClassDesc::new("vehicle", 300.0))
        .unwrap();
    let (_other, other) = world_with(&more);
    let unknown = other.class("vehicle").unwrap();
    assert!(s.server.registry.class_desc(unknown).is_none());
    s.server
        .world
        .insert(
            e,
            NetReplicate {
                class: unknown,
                template: None,
            },
        )
        .unwrap();
    s.step();
    assert!(s.server.core.net_entity(e).is_none());
    assert!(s.server.world.get::<NetId>(e).is_none());
    assert!(!s.clients[0].world.is_alive(p));
    assert!(s.last_send.encode_errors > 0);
    s.check_complete().unwrap();
}

#[test]
fn class_change_respawns() {
    class_change_respawns_in(SendMode::Delta);
}

#[test]
fn class_change_respawns_full_state() {
    class_change_respawns_in(SendMode::FullState);
}

fn class_change_respawns_in(mode: SendMode) {
    let mut s = Session::new(1);
    s.set_mode(mode);
    s.connect_all();
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 3.0, y: 4.0 })
        .unwrap();
    s.step();
    let first = s.server.core.net_entity(e).unwrap();
    let old = s.proxy(0, e).unwrap();
    let prop = s.class("prop");
    s.server
        .world
        .insert(
            e,
            NetReplicate {
                class: prop,
                template: Session::template(42),
            },
        )
        .unwrap();
    s.step();
    let second = s.server.core.net_entity(e).unwrap();
    assert_ne!(first, second);
    assert!(!s.clients[0].world.is_alive(old));
    let new = s.proxy(0, e).unwrap();
    assert_eq!(
        s.clients[0].world.get::<NetReplicate>(new),
        Some(&NetReplicate {
            class: prop,
            template: Session::template(42)
        })
    );
    s.check_complete().unwrap();
}

#[test]
fn net_entity_ids() {
    let mut s = Session::new(1);
    s.connect_all();
    let a: Vec<Entity> = (0..3).map(|_| s.spawn()).collect();
    s.step();
    let ids: Vec<NetEntity> = a
        .iter()
        .map(|e| s.server.core.net_entity(*e).unwrap())
        .collect();
    assert_eq!(
        ids.iter()
            .map(|n| (n.index(), n.generation()))
            .collect::<Vec<_>>(),
        [(0, 0), (1, 0), (2, 0)]
    );
    s.server.world.despawn(a[1]).unwrap();
    s.step();
    // The index is freed once the client's view accepted its `Despawn`, then reused lowest
    // first with the next generation.
    s.step();
    let b = s.spawn();
    s.step();
    let n = s.server.core.net_entity(b).unwrap();
    assert_eq!((n.index(), n.generation()), (1, 1));
    s.check_complete().unwrap();
}

#[test]
fn send_runs_once_per_tick() {
    let mut s = Session::new(1);
    s.set_mode(SendMode::FullState);
    s.connect_all();
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 1.0, y: 1.0 })
        .unwrap();
    s.step();
    let srv = &mut s.server;
    let again = srv
        .core
        .send(&mut srv.world, &mut srv.endpoint, s.tick)
        .unwrap();
    assert_eq!(again.messages, 0);
    assert_eq!(again.bytes, 0);
    let next = srv
        .core
        .send(&mut srv.world, &mut srv.endpoint, s.tick + 1)
        .unwrap();
    assert!(next.messages > 0);
}

#[test]
fn same_seed_same_bytes() {
    same_seed_same_bytes_in(SendMode::Delta);
}

#[test]
fn same_seed_same_bytes_full_state() {
    same_seed_same_bytes_in(SendMode::FullState);
}

fn same_seed_same_bytes_in(mode: SendMode) {
    let run = || {
        let mut s = Session::new(2);
        s.set_mode(mode);
        s.record = true;
        let mut churn = Churn::new(99);
        for _ in 0..150 {
            churn.tick(&mut s);
            s.step();
        }
        s.clients
            .into_iter()
            .map(|c| c.received)
            .collect::<Vec<_>>()
    };
    let (a, b) = (run(), run());
    assert!(a[0].iter().map(Vec::len).sum::<usize>() > 100);
    assert_eq!(a, b);
}

#[test]
fn team_only_never_arrives() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = s.spawn();
    s.server.world.insert(e, Plan(4)).unwrap();
    s.step();
    let p = s.proxy(0, e).unwrap();
    assert!(s.clients[0].world.get::<Plan>(p).is_none());
    s.check_complete().unwrap();
}

#[test]
fn tail_entities_take_turns_in_delta_mode() {
    // Every entity changes every tick, against four messages a tick: the round-robin cursor
    // reaches each, and the client converges once the changes stop.
    let mut s = Session::new(1);
    s.connect_all();
    let entities: Vec<Entity> = (0..80).map(|_| s.spawn()).collect();
    // The `Spawn`s go on `events` first.
    s.step();
    for round in 0..30 {
        for e in &entities {
            insert_bulk(&mut s.server.world, *e, 1, i64::MIN + round);
        }
        s.step();
        assert!(s.last_send.messages <= 4, "{:?}", s.last_send);
    }
    s.run(40);
    s.check_complete().unwrap();
}

#[test]
fn a_quiet_tick_sends_nothing_in_delta_mode() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 1.0, y: 1.0 })
        .unwrap();
    s.run(10);
    s.check_complete().unwrap();
    s.step();
    assert_eq!(s.last_send.messages, 0, "{:?}", s.last_send);
    s.server
        .world
        .insert(e, Position { x: 2.0, y: 1.0 })
        .unwrap();
    s.step();
    assert_eq!((s.last_send.messages, s.last_send.deltas), (1, 1));
    s.check_complete().unwrap();
}

#[test]
fn a_spawn_behind_a_blocked_despawn_still_arrives() {
    a_spawn_behind_a_blocked_despawn_still_arrives_in(SendMode::Delta);
}

#[test]
fn a_spawn_behind_a_blocked_despawn_still_arrives_full_state() {
    a_spawn_behind_a_blocked_despawn_still_arrives_in(SendMode::FullState);
}

fn a_spawn_behind_a_blocked_despawn_still_arrives_in(mode: SendMode) {
    // REPL-20: a `Despawn` the transport refuses holds back the whole reliable write, so
    // this tick's new entity must wait in the view's pending list, not be dropped.
    let mut s = Session::with(
        1,
        |_| Some(clean(6)),
        |d| d.config.reliable_unacked_cap = 2 * 1024,
    );
    s.set_mode(mode);
    s.connect_all();
    let old = s.spawn();
    s.server.world.insert(old, Label(1)).unwrap();
    s.run(10);
    s.check_complete().unwrap();
    assert!(s.proxy(0, old).is_some());

    // Drop everything both ways: no acks come back, so the unacked cap fills.
    let dead = NetConditioner::symmetric(
        LinkModel {
            loss: LossModel::Random { p: 1.0 },
            ..LinkModel::default()
        },
        7,
    );
    assert!(s.clients[0].endpoint.set_conditioner(&dead));
    let mut filler = Vec::new();
    for i in 0..40u32 {
        for j in 0..50 {
            let e = s.spawn();
            s.server.world.insert(e, Label(i * 50 + j)).unwrap();
            filler.push(e);
        }
        s.step();
        if s.last_send.blocked > 0 {
            break;
        }
    }
    assert!(s.last_send.blocked > 0, "{:?}", s.last_send);

    // The `Despawn` goes first and is refused; the new entity spawns in the same tick.
    s.server.world.despawn(old).unwrap();
    let new = s.spawn();
    s.server.world.insert(new, Label(42)).unwrap();
    s.step();
    assert!(s.last_send.blocked > 0, "{:?}", s.last_send);

    assert!(s.clients[0].endpoint.set_conditioner(&clean(8)));
    s.run(240);
    s.check_complete().unwrap();
    assert!(
        s.proxy(0, new).is_some(),
        "the new entity never reached the client"
    );
    for e in filler {
        assert!(s.proxy(0, e).is_some());
    }
    let client = &s.clients[0];
    let label = client.world.get::<Label>(s.proxy(0, new).unwrap()).cloned();
    assert_eq!(label, Some(Label(42)));
}
