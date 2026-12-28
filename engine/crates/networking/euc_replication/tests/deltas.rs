//! Baselines and deltas end to end over loopback (REPL-04): convergence under loss, the
//! baseline rules, nack recovery, owner filtering through the serialise-once cache, resyncs and
//! `snapshot()`.

mod common;

use std::collections::BTreeMap;

use common::*;
use euc_ecs::{Entity, WorldDesc};
use euc_replication::{
    ApplyReport, NetEntity, Owner, Replicated, ReplicatedState, ReplicationConfig, StreamKind,
};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

fn link(seed: u64, loss: f32, latency_ms: f32) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms,
            jitter: JitterModel::Normal { sigma_ms: 8.0 },
            loss: LossModel::Random { p: loss },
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

fn blackout(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            loss: LossModel::Random { p: 1.0 },
            ..LinkModel::default()
        },
        seed,
    )
}

/// Adds every client's last report into `into`.
fn add_reports(s: &Session, into: &mut [ApplyReport]) {
    for (c, total) in s.clients.iter().zip(into.iter_mut()) {
        let r = c.last.as_ref().unwrap();
        total.missing_baseline += r.missing_baseline;
        total.nacks_sent += r.nacks_sent;
        total.deltas += r.deltas;
        total.full_states += r.full_states;
        total.buffered += r.buffered;
    }
}

/// Seeded churn: spawns, writes, removals and re-adds, owner moves, oversize transitions and
/// despawns (which free indices for reuse).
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
        if self.live.len() < 20 && self.rng.chance(40) {
            let e = s.spawn();
            let x = self.rng.unit() * 500.0;
            s.server.world.insert(e, Position { x, y: -x }).unwrap();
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
            let v = self.rng.next_u64();
            let w = &mut s.server.world;
            match self.rng.below(12) {
                0 | 1 => w
                    .insert(
                        e,
                        Position {
                            x: self.rng.unit() * 500.0,
                            y: self.rng.unit(),
                        },
                    )
                    .unwrap(),
                2 => w
                    .insert(
                        e,
                        Ammo {
                            rounds: (v % 1000) as u16,
                        },
                    )
                    .unwrap(),
                3 => w.remove::<Ammo>(e).unwrap(),
                4 => w
                    .insert(
                        e,
                        Pose {
                            lean: self.rng.unit(),
                        },
                    )
                    .unwrap(),
                5 => w.remove::<Pose>(e).unwrap(),
                6 => w.insert(e, Label(v as u32)).unwrap(),
                7 => w.insert(e, Secret { code: v as u32 }).unwrap(),
                8 => match conn {
                    Some(conn) => w.insert(e, Owner(conn)).unwrap(),
                    None => w.remove::<Owner>(e).unwrap(),
                },
                9 => w.remove::<Position>(e).unwrap(),
                // Oversize and back.
                10 => insert_bulk(w, e, if v.is_multiple_of(3) { 10 } else { 1 }, v as i64),
                _ => insert_bulk(w, e, 0, 0),
            }
        }
        if n > 4 && self.rng.chance(6) {
            let at = self.rng.below(n as u64) as usize;
            let e = self.live.swap_remove(at);
            s.server.world.despawn(e).unwrap();
        }
    }
}

/// Each client's view per tick, kept for the last 600 ticks.
#[derive(Default)]
struct Views {
    by_tick: BTreeMap<u64, Vec<Option<ReplicatedState>>>,
}

impl Views {
    fn record(&mut self, s: &Session) {
        let views = (0..s.clients.len())
            .map(|i| {
                s.server_conn(i)
                    .and_then(|c| s.server.core.view(&s.server.world, c))
            })
            .collect();
        self.by_tick.insert(s.tick, views);
        while self.by_tick.len() > 600 {
            self.by_tick.pop_first();
        }
    }

    /// Each entity's snapshot-stream state on each client equals that client's view at the
    /// entity's state tick.
    fn check(&self, s: &Session) {
        for (i, c) in s.clients.iter().enumerate() {
            let state = c.core.state(&c.world);
            for (net, components) in state.iter() {
                let Some(at) = c.core.map().state_tick(net) else {
                    continue;
                };
                let Some(Some(view)) = self.by_tick.get(&at).map(|v| &v[i]) else {
                    continue;
                };
                let Some((_, held)) = view.iter().find(|(n, _)| *n == net) else {
                    panic!("client {i}: {net:?} at tick {at} was not in the view");
                };
                let snapshot = |list: &[(euc_replication::ComponentNetId, Vec<u8>)]| {
                    list.iter()
                        .filter(|(id, _)| {
                            c.registry.component(*id).unwrap().desc.stream == StreamKind::Snapshot
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                };
                let (got, want) = (snapshot(components), snapshot(held));
                // An oversize entity's state comes as one `EventState` per component, which
                // REPL-03's path applies as each arrives: skipped until REPL-20.
                let bulk1 = c.registry.net_id::<Bulk1>().unwrap();
                if got.iter().chain(&want).any(|(id, _)| *id == bulk1) {
                    continue;
                }
                if got != want {
                    let ids = |l: &[(euc_replication::ComponentNetId, Vec<u8>)]| {
                        l.iter()
                            .map(|(id, b)| (id.index(), b.iter().map(|x| *x as u64).sum::<u64>()))
                            .collect::<Vec<_>>()
                    };
                    let around: Vec<_> = (at.saturating_sub(3)..=at + 3)
                        .filter_map(|t| {
                            let v = self.by_tick.get(&t)?[i].as_ref()?;
                            let (_, h) = v.iter().find(|(n, _)| *n == net)?;
                            Some((t, ids(&snapshot(h))))
                        })
                        .collect();
                    panic!(
                        "client {i}: {net:?} at state tick {at}, now {}: held {:?}, view {:?}, around {around:?}",
                        s.tick,
                        ids(&got),
                        ids(&want)
                    );
                }
            }
        }
    }
}

/// One seeded run: churn on a lossy link, then a clean second. Returns the clients' totals.
fn lossy_run(seed: u64, loss: f32) -> Vec<ApplyReport> {
    let mut s = Session::with(2, |i| Some(link(seed * 10 + i as u64, loss, 30.0)), |_| {});
    let mut churn = Churn::new(seed);
    let mut views = Views::default();
    let mut totals = vec![ApplyReport::default(); 2];
    for _ in 0..150 {
        churn.tick(&mut s);
        s.step();
        add_reports(&s, &mut totals);
        views.record(&s);
        views.check(&s);
    }
    for (i, c) in s.clients.iter_mut().enumerate() {
        assert!(c.endpoint.set_conditioner(&clean(seed * 10 + 5 + i as u64)));
    }
    for _ in 0..60 {
        s.step();
        add_reports(&s, &mut totals);
        views.record(&s);
        views.check(&s);
    }
    s.check_all()
        .unwrap_or_else(|e| panic!("seed {seed}, loss {loss}: {e}"));
    totals
}

/// Seeds of each loss rate in `convergence_under_loss`. 32 did not reach REPL-32's two cases;
/// 160 reaches the first, and both are pinned by name below.
const LOSS_SEEDS: u64 = 160;

#[test]
fn convergence_under_loss() {
    // 320 seeded cases (160 at 10% loss, 160 at 30%), which also check
    // `client_states_existed_on_the_server` every tick.
    let only: Option<u64> = std::env::var("SEED").ok().map(|v| v.parse().unwrap());
    let cases: Vec<(u64, f32)> = (0..LOSS_SEEDS)
        .flat_map(|seed| [(seed, 0.1), (1000 + seed, 0.3)])
        .collect();
    // `SEED=n` runs one case, in the set or not: under 1000 at 10% loss, from 1000 at 30%.
    let cases = only.map_or(cases, |o| vec![(o, if o < 1000 { 0.1 } else { 0.3 })]);
    std::thread::scope(|scope| {
        for chunk in cases.chunks(8) {
            scope.spawn(move || {
                for &(seed, loss) in chunk {
                    for total in lossy_run(seed, loss) {
                        assert_eq!(total.missing_baseline, 0, "seed {seed}");
                    }
                }
            });
        }
    });
}

#[test]
fn reordering_keeps_baselines() {
    let reorder = |seed| {
        NetConditioner::symmetric(
            LinkModel {
                latency_ms: 20.0,
                jitter: JitterModel::Normal { sigma_ms: 15.0 },
                reorder_p: 0.3,
                ..LinkModel::default()
            },
            seed,
        )
    };
    let mut s = Session::with(2, |i| Some(reorder(70 + i as u64)), |_| {});
    let mut churn = Churn::new(3);
    let mut totals = vec![ApplyReport::default(); 2];
    for _ in 0..200 {
        churn.tick(&mut s);
        s.step();
        add_reports(&s, &mut totals);
    }
    s.run(60);
    s.check_complete().unwrap();
    for t in totals {
        assert_eq!((t.missing_baseline, t.nacks_sent), (0, 0));
        assert!(t.deltas > 0);
    }
}

#[test]
fn missing_baseline_recovers_by_nack() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = s.spawn();
    let f = s.spawn();
    for k in 0..10 {
        s.server
            .world
            .insert(
                e,
                Position {
                    x: k as f32,
                    y: 0.0,
                },
            )
            .unwrap();
        s.server
            .world
            .insert(
                f,
                Position {
                    x: -k as f32,
                    y: 0.0,
                },
            )
            .unwrap();
        s.step();
    }
    s.run(5);
    s.check_complete().unwrap();
    let net = s.server.core.net_entity(e).unwrap();
    s.clients[0].core.forget_history(net);
    s.server
        .world
        .insert(e, Position { x: 50.0, y: 1.0 })
        .unwrap();
    s.server
        .world
        .insert(f, Position { x: 51.0, y: 1.0 })
        .unwrap();
    s.step();
    let r = s.clients[0].last.as_ref().unwrap().clone();
    // The delta for `e` is skipped and nacked; `f`'s in the same message applies.
    assert_eq!((r.missing_baseline, r.nacks_sent, r.deltas), (1, 1, 1));
    let pf = s.proxy(0, f).unwrap();
    assert!((s.clients[0].world.get::<Position>(pf).unwrap().x - 51.0).abs() < 0.01);
    // Loopback's RTT is a tick or two: converged within 2 RTT plus a tick.
    let mut ticks = 0;
    while s.check_all().is_err() {
        s.step();
        ticks += 1;
        assert!(ticks <= 5, "not converged after {ticks} ticks");
    }
    assert!(s.server.core.mode() == euc_replication::SendMode::Delta);
}

/// REPL-32: transport's `lost` is a guess. An entity changes and is sent twice, both sends are
/// reported lost, and by the next send its state equals the acked one again, so the delta is
/// empty; the second "lost" datagram then arrives. The server has to send the empty delta, or
/// the client keeps the late state for good. Seed 1138 at 30% loss is that sequence.
#[test]
fn a_state_reported_lost_that_arrives_late_is_corrected() {
    lossy_run(1138, 0.3);
}

/// REPL-32: an owner's states are in flight with `covered` left at `acked`, and ownership moves
/// while the state every other client sees equals the acked one. The former owner has to get
/// that state again, or it keeps what only an owner sees. Seed 1317 at 30% loss is that
/// sequence.
#[test]
fn an_owner_s_states_in_flight_when_ownership_moves_are_corrected() {
    lossy_run(1317, 0.3);
}

/// REPL-32, case 2 with no loss at all: a client owns an entity for a few ticks on a slow link,
/// so the states it got as the owner (with `Ammo`, which only an owner sees) are still in
/// flight when ownership moves away, and what a non-owner sees equals what it acked before.
/// It must get that state again, as one record, and then nothing more.
#[test]
fn an_ownership_move_at_no_loss_takes_back_what_the_owner_saw() {
    for held in 1..=6 {
        // 100 ms each way and nothing else: an ack is a dozen ticks behind its send.
        let slow = |i: usize| {
            Some(NetConditioner::symmetric(
                LinkModel {
                    latency_ms: 100.0,
                    ..LinkModel::default()
                },
                50 + i as u64,
            ))
        };
        let mut s = Session::with(2, slow, |_| {});
        s.connect_all();
        let e = s.spawn();
        let w = &mut s.server.world;
        w.insert(e, Position { x: 1.0, y: 2.0 }).unwrap();
        w.insert(e, Ammo { rounds: 7 }).unwrap();
        s.run(60);
        s.check_complete().unwrap();
        let proxy = s.proxy(0, e).unwrap();
        assert!(s.clients[0].world.get::<Ammo>(proxy).is_none());

        s.own(e, 0);
        s.run(held);
        s.server.world.remove::<Owner>(e).unwrap();
        let mut added = 0;
        let mut seen = false;
        for _ in 0..90 {
            s.step();
            added += s.last_send.unsettled_records;
            seen |= s.clients[0].world.get::<Ammo>(proxy).is_some();
        }
        assert!(seen, "held {held}: the owner's state never arrived");
        s.check_complete()
            .unwrap_or_else(|e| panic!("held {held}: {e}"));
        assert!(s.clients[0].world.get::<Ammo>(proxy).is_none());
        // Settled: nothing is unsettled, and a quiet tick sends no record.
        s.run(30);
        s.step();
        let last = &s.last_send;
        assert_eq!(last.deltas + last.full_states, 0, "held {held}: {last:?}");
        assert_eq!(last.unsettled_candidates, 0, "held {held}");
        println!("held {held}: {added} unsettled records");
        assert!(added <= 1, "held {held}: {added} unsettled records");
    }
}

/// REPL-32: a nack drops an entity's baselines, so its next state is a full one. When the
/// entity has no snapshot-stream component left that full state is empty, and it still has to
/// go: the client holds whatever it applied last.
#[test]
fn a_nacked_entity_left_with_nothing_still_gets_its_state() {
    let mut s = Session::with(1, |_| Some(clean(3)), |_| {});
    s.connect_all();
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 1.0, y: 2.0 })
        .unwrap();
    s.run(10);
    s.check_complete().unwrap();
    let net = s.server.core.net_entity(e).unwrap();
    let proxy = s.proxy(0, e).unwrap();
    // The client loses what it held, so the next delta is nacked; by the time the nack
    // arrives the entity has nothing.
    s.clients[0].core.forget_history(net);
    s.server
        .world
        .insert(e, Position { x: 5.0, y: 2.0 })
        .unwrap();
    s.step();
    s.server.world.remove::<Position>(e).unwrap();
    let mut nacks = 0;
    for _ in 0..30 {
        s.step();
        nacks += s.last_send.nacks;
    }
    assert!(nacks > 0, "the delta was not nacked");
    s.check_complete().unwrap();
    assert!(s.clients[0].world.get::<Position>(proxy).is_none());
}

/// REPL-32, case 2 with nothing changed: a client owns an entity for a few ticks and gets the
/// owner-only `Ammo`, but its acks are lost, so the server never counts those states acked.
/// Ownership moves away, and to every client but the owner the entity is as it was acked: no
/// change, the same facts. It is unsettled, so it is a candidate anyway (`judge`) and its state
/// goes, and the former owner drops `Ammo`.
#[test]
fn an_unchanged_entity_whose_owner_acks_were_lost_is_corrected() {
    let mut caught = 0;
    for held in [2, 4, 8] {
        for dark in [30, 60, 120] {
            let mut s = Session::with(1, |_| Some(clean(4)), |_| {});
            s.connect_all();
            let e = s.spawn();
            let w = &mut s.server.world;
            w.insert(e, Position { x: 1.0, y: 2.0 }).unwrap();
            w.insert(e, Ammo { rounds: 7 }).unwrap();
            s.run(30);
            s.check_complete().unwrap();
            let proxy = s.proxy(0, e).unwrap();
            // The client's acks stop; what the server sends still arrives.
            let mut acks_lost = clean(5);
            acks_lost.upstream.loss = LossModel::Random { p: 1.0 };
            assert!(s.clients[0].endpoint.set_conditioner(&acks_lost));
            let ammo = s.clients[0].registry.net_id::<Ammo>().unwrap();
            let holds_ammo = |s: &Session| {
                let c = &s.clients[0];
                c.core
                    .state(&c.world)
                    .iter()
                    .any(|(_, l)| l.iter().any(|(id, _)| *id == ammo))
            };
            s.own(e, 0);
            let mut seen = false;
            for _ in 0..held {
                s.step();
                seen |= holds_ammo(&s);
            }
            s.server.world.remove::<Owner>(e).unwrap();
            for _ in 0..dark {
                s.step();
                seen |= holds_ammo(&s);
            }
            assert!(s.clients[0].endpoint.set_conditioner(&clean(6)));
            s.run(60);
            if s.server_conn(0).is_none() {
                continue;
            }
            caught += u32::from(seen);
            s.check_complete()
                .unwrap_or_else(|err| panic!("held {held}, dark {dark}: {err}"));
            assert!(s.clients[0].world.get::<Ammo>(proxy).is_none());
        }
    }
    assert!(caught > 0, "no case delivered the owner's state");
}

#[test]
fn late_loss_notice_converges() {
    // 150 ms each way: `lost` arrives several sends after the loss.
    let mut s = Session::with(2, |i| Some(link(40 + i as u64, 0.15, 150.0)), |_| {});
    let mut churn = Churn::new(21);
    let mut views = Views::default();
    for _ in 0..200 {
        churn.tick(&mut s);
        s.step();
        views.record(&s);
        views.check(&s);
    }
    for (i, c) in s.clients.iter_mut().enumerate() {
        assert!(c.endpoint.set_conditioner(&clean(90 + i as u64)));
    }
    s.run(90);
    s.check_complete().unwrap();
    // TRAN-21: on this route the server's connections are acked and the estimate follows it.
    for c in s.server.endpoint.connections() {
        let t = c.stats();
        println!(
            "late loss notice: srtt {:.1} ms, {} acked, {} declared lost, {} spurious, loss {:.3}",
            t.srtt_ms, t.packets_acked, t.packets_lost, t.spurious_losses, t.loss_ratio
        );
    }
    // Once converged and quiet, nothing is resent but each owned entity's entry to its owner
    // (REPL-24).
    s.run(30);
    s.step();
    assert_eq!(
        s.last_send.deltas + s.last_send.full_states,
        owned_entries(&s)
    );
}

/// Snapshot entries the owners get each tick (REPL-24): each client's owned entities that fit a
/// snapshot, at most the owned cap of 8.
fn owned_entries(s: &Session) -> u32 {
    (0..s.clients.len())
        .map(|k| {
            let conn = s.server_conn(k).unwrap();
            let n = s
                .server
                .world
                .entities()
                .filter(|e| s.server.world.get::<Owner>(*e).is_some_and(|o| o.0 == conn))
                .filter(|e| s.server.core.net_entity(*e).is_some())
                // Oversize entities (ten bulk components) go as `EventState`s instead.
                .filter(|e| s.server.world.get::<Bulk9>(*e).is_none())
                .count() as u32;
            n.min(8)
        })
        .sum()
}

#[test]
fn static_entities_are_sent_once() {
    let mut s = Session::with(1, |_| Some(clean(1)), |_| {});
    s.connect_all();
    s.run(5);
    let n = 12;
    for k in 0..n {
        let e = s.spawn();
        s.server
            .world
            .insert(
                e,
                Position {
                    x: k as f32,
                    y: 0.0,
                },
            )
            .unwrap();
    }
    let mut sent = 0;
    for _ in 0..60 {
        s.step();
        sent += s.last_send.deltas + s.last_send.full_states;
    }
    s.check_complete().unwrap();
    // REPL-33: once with its `Spawn`, and once after the `Spawn` is delivered, since the first
    // was sent before the client could hold it.
    assert_eq!(sent, 2 * n);
    // One blackout tick while new statics go: each is sent once more, after its `Spawn` is
    // delivered, which also makes up for its loss.
    for k in 0..n {
        let e = s.spawn();
        s.server
            .world
            .insert(
                e,
                Position {
                    x: k as f32,
                    y: 9.0,
                },
            )
            .unwrap();
    }
    assert!(s.clients[0].endpoint.set_conditioner(&blackout(1)));
    s.step();
    let mut sent = s.last_send.deltas + s.last_send.full_states;
    assert!(s.clients[0].endpoint.set_conditioner(&clean(2)));
    for _ in 0..120 {
        s.step();
        sent += s.last_send.deltas + s.last_send.full_states;
    }
    s.check_complete().unwrap();
    // The first is lost; the one after delivery is the resend (REPL-33 adds nothing here).
    assert_eq!(sent, 2 * n);
}

#[test]
fn a_quiet_tick_encodes_nothing() {
    let mut s = Session::new(2);
    s.connect_all();
    let mut churn = Churn::new(5);
    for _ in 0..40 {
        churn.tick(&mut s);
        s.step();
    }
    s.run(30);
    s.check_complete().unwrap();
    s.step();
    let r = &s.last_send;
    // Only the owned entities' entries to their owners go (REPL-24).
    let owned = owned_entries(&s);
    assert!(owned > 0);
    assert_eq!((r.encoded, r.deltas + r.full_states), (0, owned), "{r:?}");
}

#[test]
fn owner_change_across_a_baseline() {
    let mut s = Session::new(3);
    s.connect_all();
    let e = s.spawn();
    s.server.world.insert(e, Ammo { rounds: 5 }).unwrap();
    s.server.world.insert(e, Pose { lean: 0.5 }).unwrap();
    s.own(e, 0);
    let never_owner = |s: &Session| {
        if let Some(p) = s.proxy(2, e) {
            assert!(s.clients[2].world.get::<Ammo>(p).is_none());
        }
    };
    for k in 0..20 {
        s.server.world.insert(e, Ammo { rounds: k }).unwrap();
        s.step();
        never_owner(&s);
    }
    s.check_complete().unwrap();
    // Move ownership while every client's baseline predates it, changing nothing else.
    s.own(e, 1);
    for _ in 0..10 {
        s.step();
        never_owner(&s);
    }
    s.check_complete().unwrap();
    let (p0, p1) = (s.proxy(0, e).unwrap(), s.proxy(1, e).unwrap());
    assert!(s.clients[0].world.get::<Ammo>(p0).is_none());
    assert!(s.clients[0].world.get::<Pose>(p0).is_some());
    assert_eq!(
        s.clients[1].world.get::<Ammo>(p1),
        Some(&Ammo { rounds: 19 })
    );
    assert!(s.clients[1].world.get::<Pose>(p1).is_none());
    for k in 0..10 {
        s.server.world.insert(e, Ammo { rounds: 100 + k }).unwrap();
        s.step();
        never_owner(&s);
    }
    s.check_complete().unwrap();
}

#[test]
fn serialise_once_never_crosses_owners() {
    let mut s = Session::new(2);
    s.connect_all();
    let owned = s.spawn();
    s.server.world.insert(owned, Ammo { rounds: 1 }).unwrap();
    s.own(owned, 0);
    s.run(10);
    s.check_complete().unwrap();
    // Only the owned entity changes: the two clients' facts differ, so nothing is shared.
    let mut hits = 0;
    for k in 0..10 {
        s.server
            .world
            .insert(owned, Ammo { rounds: 10 + k })
            .unwrap();
        s.server
            .world
            .insert(
                owned,
                Position {
                    x: k as f32,
                    y: 0.0,
                },
            )
            .unwrap();
        s.step();
        hits += s.last_send.cache_hits;
        s.check_complete().unwrap();
    }
    assert_eq!(hits, 0);
    // An unowned entity changing: both clients hold one baseline tick, so one encode serves both.
    let shared = s.spawn();
    s.run(10);
    let mut hits = 0;
    for k in 0..10 {
        s.server
            .world
            .insert(
                shared,
                Position {
                    x: k as f32,
                    y: 1.0,
                },
            )
            .unwrap();
        s.step();
        hits += s.last_send.cache_hits;
    }
    assert!(hits >= 5, "{hits}");
    s.check_complete().unwrap();
    let p1 = s.proxy(1, owned).unwrap();
    assert!(s.clients[1].world.get::<Ammo>(p1).is_none());
}

#[test]
fn baseline_older_than_the_ring_sends_full_state() {
    let mut config = ReplicationConfig::default();
    config.ring_ticks = 32;
    let mut s = Session::configured(1, |_| Some(clean(1)), WorldDesc::default(), &config);
    s.connect_all();
    let e = s.spawn();
    s.run(10);
    s.check_complete().unwrap();
    // The client hears nothing for longer than the ring while the entity changes.
    assert!(s.clients[0].endpoint.set_conditioner(&blackout(3)));
    for k in 0..40 {
        s.server
            .world
            .insert(
                e,
                Position {
                    x: k as f32,
                    y: 2.0,
                },
            )
            .unwrap();
        s.step();
    }
    assert!(s.clients[0].endpoint.set_conditioner(&clean(4)));
    let mut full = 0;
    for _ in 0..60 {
        s.step();
        full += s.last_send.full_states;
    }
    assert!(full >= 1);
    s.check_complete().unwrap();
}

#[test]
fn removal_burst_resyncs() {
    let desc = WorldDesc {
        removal_log_capacity: 64,
        ..WorldDesc::default()
    };
    let mut s = Session::configured(2, |_| None, desc, &ReplicationConfig::default());
    s.connect_all();
    let entities: Vec<Entity> = (0..40)
        .map(|k| {
            let e = s.spawn();
            s.server
                .world
                .insert(
                    e,
                    Position {
                        x: k as f32,
                        y: 0.0,
                    },
                )
                .unwrap();
            s.server.world.insert(e, Pose { lean: 0.1 }).unwrap();
            e
        })
        .collect();
    s.run(10);
    s.check_complete().unwrap();
    let mut resyncs = 0;
    // 80 removals in one tick overflow the 64-entry log.
    for e in &entities {
        s.server.world.remove::<Position>(*e).unwrap();
        s.server.world.remove::<Pose>(*e).unwrap();
    }
    s.step();
    resyncs += s.last_send.resyncs;
    for (k, e) in entities.iter().enumerate().take(10) {
        s.server
            .world
            .insert(
                *e,
                Position {
                    x: k as f32,
                    y: 5.0,
                },
            )
            .unwrap();
    }
    for _ in 0..20 {
        s.step();
        resyncs += s.last_send.resyncs;
        for c in &s.clients {
            assert_eq!(c.last.as_ref().unwrap().missing_baseline, 0);
        }
    }
    assert!(resyncs >= 1);
    s.check_complete().unwrap();
}

#[test]
fn a_write_after_a_send_is_caught() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = s.spawn();
    s.run(5);
    // Written after this tick's gather, before the next.
    s.step();
    s.server
        .world
        .insert(e, Position { x: 7.0, y: 7.0 })
        .unwrap();
    s.run(5);
    s.check_complete().unwrap();
    let p = s.proxy(0, e).unwrap();
    assert!((s.clients[0].world.get::<Position>(p).unwrap().x - 7.0).abs() < 0.01);
}

#[test]
fn snapshot_view_matches_the_gather() {
    let mut s = Session::new(1);
    s.connect_all();
    let mut churn = Churn::new(8);
    for _ in 0..60 {
        churn.tick(&mut s);
        s.step();
    }
    let snapshot = s.server.core.snapshot().unwrap();
    assert_eq!(snapshot.tick(), s.tick);
    let registry = &s.server.registry;
    let mut count = 0;
    for net in snapshot.entities() {
        let entity = s
            .server
            .world
            .entities()
            .find(|e| s.server.core.net_entity(*e) == Some(net))
            .unwrap();
        // The full gather: every snapshot-stream component's encoding, unfiltered.
        let mut want = Vec::new();
        for c in registry.components() {
            if c.desc.stream != StreamKind::Snapshot {
                continue;
            }
            if let Some(bytes) = encode_component(&s, entity, c.net_id) {
                want.push((c.net_id, bytes));
            }
        }
        let got: Vec<_> = snapshot
            .components(net)
            .map(|c| (c.id, c.bytes.to_vec()))
            .collect();
        assert_eq!(got, want, "{net:?}");
        count += 1;
    }
    assert!(count > 3);
}

/// A component's encoding on a server entity, through its codec.
fn encode_component(
    s: &Session,
    e: Entity,
    id: euc_replication::ComponentNetId,
) -> Option<Vec<u8>> {
    fn enc<T: Replicated>(s: &Session, e: Entity) -> Option<Vec<u8>> {
        let v = s.server.world.get::<T>(e)?;
        let mut buf = vec![0u8; (T::MAX_BITS as usize).div_ceil(8) + 1];
        let mut w = euc_transport::BitWriter::new(&mut buf);
        v.encode(&mut w).unwrap();
        let n = w.finish();
        buf.truncate(n);
        Some(buf)
    }
    let r = &s.server.registry;
    macro_rules! by_id {
        ($($t:ty),*) => {$(
            if r.net_id::<$t>() == Some(id) {
                return enc::<$t>(s, e);
            }
        )*};
    }
    by_id!(
        Position, Ammo, Pose, Plan, Bulk0, Bulk1, Bulk2, Bulk3, Bulk4, Bulk5, Bulk6, Bulk7, Bulk8,
        Bulk9
    );
    None
}

#[test]
fn net_entities_in_a_snapshot_are_held() {
    // Every NetEntity `snapshot()` lists is one the server table holds.
    let mut s = Session::new(1);
    s.connect_all();
    let mut churn = Churn::new(13);
    for _ in 0..80 {
        churn.tick(&mut s);
        s.step();
        let nets: Vec<NetEntity> = s.server.core.snapshot().unwrap().entities().collect();
        for net in nets {
            assert!(s
                .server
                .world
                .entities()
                .any(|e| s.server.core.net_entity(e) == Some(net)));
        }
    }
}

#[test]
fn oversize_drops_a_full_state_in_flight() {
    // 50 ms each way, so a full state is still in flight when its entity grows oversize.
    let slow = LinkModel {
        latency_ms: 50.0,
        ..LinkModel::default()
    };
    let mut s = Session::with(
        1,
        |_| Some(NetConditioner::symmetric(slow.clone(), 21)),
        |_| {},
    );
    s.connect_all();
    s.run(30);
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 1.0, y: 1.0 })
        .unwrap();
    let mut sent = false;
    for _ in 0..10 {
        s.step();
        if s.last_send.full_states > 0 {
            sent = true;
            break;
        }
    }
    assert!(sent);
    // Oversize before that full state is acked: its components go as `EventState`s and move
    // the client past it.
    insert_bulk(&mut s.server.world, e, 10, i64::MIN);
    // Inside the ring, so the full state stays a usable baseline.
    s.run(20);
    s.check_complete().unwrap();
    let p = s.proxy(0, e).unwrap();
    assert!(s.clients[0].world.get::<Bulk9>(p).is_some());
    // It fits again with the in-flight full state's values, and the first message after is
    // lost. Had that full state become the baseline, the delta against it would be empty, the
    // entity covered after the loss, and the bulk components left on the client.
    insert_bulk(&mut s.server.world, e, 0, 0);
    assert!(s.clients[0].endpoint.set_conditioner(&blackout(22)));
    s.step();
    assert!(s.clients[0]
        .endpoint
        .set_conditioner(&NetConditioner::symmetric(slow, 23)));
    s.run(60);
    s.check_complete().unwrap();
    assert!(s.clients[0].world.get::<Bulk0>(p).is_none());
}

#[test]
fn a_refused_event_write_is_resent() {
    // A 2 KiB unacked cap: one tick's labels pass it.
    let mut s = Session::with(1, |_| None, |d| d.config.reliable_unacked_cap = 2 * 1024);
    s.connect_all();
    let entities: Vec<Entity> = (0..200)
        .map(|k| {
            let e = s.spawn();
            s.server.world.insert(e, Label(k)).unwrap();
            e
        })
        .collect();
    for _ in 0..300 {
        s.step();
        if s.check_all().is_ok() && s.clients[0].core.map().len() == entities.len() {
            break;
        }
    }
    s.check_complete().unwrap();
    // Every label changes once; the writes past the cap are refused, and nothing changes after.
    for (k, e) in entities.iter().enumerate() {
        s.server.world.insert(*e, Label(1000 + k as u32)).unwrap();
    }
    s.step();
    assert!(s.last_send.blocked > 0, "{:?}", s.last_send);
    s.run(120);
    s.check_complete().unwrap();
}

/// REPL-21: a despawned index reused with a new generation starts with no baseline on every
/// client, although the new entity's state equals the old one's and the old baseline is still
/// inside the ring.
#[test]
fn reused_index_never_reads_the_old_record() {
    let clients = 3;
    let mut s = Session::with(clients, |k| Some(clean(40 + k as u64)), |_| {});
    s.connect_all();
    s.run(5);
    let at = Position { x: 1.0, y: 2.0 };
    let old = s.spawn();
    s.server.world.insert(old, at.clone()).unwrap();
    s.run(20);
    s.check_complete().unwrap();
    let old_net = s.server.core.net_entity(old).unwrap();
    s.server.world.despawn(old).unwrap();
    // Until every view dropped it and the index is free.
    s.run(10);
    let new = s.spawn();
    s.server.world.insert(new, at).unwrap();
    let mut full = 0;
    let mut deltas = 0;
    for _ in 0..10 {
        s.step();
        full += s.last_send.full_states;
        deltas += s.last_send.deltas;
    }
    let new_net = s.server.core.net_entity(new).unwrap();
    assert_eq!(new_net.index(), old_net.index());
    assert_ne!(new_net.generation(), old_net.generation());
    // Full, never a delta against the old record; twice a client, the second after the new
    // `Spawn` is delivered (REPL-33).
    assert_eq!((full, deltas), (2 * clients as u32, 0));
    s.check_complete().unwrap();
}

/// FNV-1a over every payload each client received, step by step, with the step, the client and
/// the channel.
fn payload_digest(s: &Session) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for (k, c) in s.clients.iter().enumerate() {
        for (step, msgs) in c.received.iter().enumerate() {
            for (channel, payload) in msgs {
                eat(&(step as u64).to_le_bytes());
                eat(&(k as u64).to_le_bytes());
                eat(&[*channel]);
                eat(&(payload.len() as u64).to_le_bytes());
                eat(payload);
            }
        }
    }
    h
}

/// What the server sent over a run: messages, snapshot records, payload bytes, and the records
/// and candidates REPL-32 adds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Sent {
    messages: u64,
    records: u64,
    bytes: u64,
    unsettled_records: u64,
    unsettled_candidates: u64,
    spawns_delivered: u64,
    spurious_losses: u64,
}

impl Sent {
    fn add(&mut self, r: &euc_replication::SendReport) {
        self.messages += u64::from(r.messages);
        self.records += u64::from(r.deltas + r.full_states);
        self.bytes += r.bytes;
        self.unsettled_records += u64::from(r.unsettled_records);
        self.unsettled_candidates += u64::from(r.unsettled_candidates);
        self.spawns_delivered += u64::from(r.spawns_delivered);
    }
}

/// The pinned session: three clients, the seeded churn for 400 ticks over `loss`.
fn churn_run(mode: euc_replication::SendMode, seed: u64, loss: f32) -> (u64, Sent) {
    let mut s = Session::with(3, |k| Some(link(seed + k as u64, loss, 30.0)), |_| {});
    s.set_mode(mode);
    s.record = true;
    s.connect_all();
    let mut churn = Churn::new(seed);
    let mut sent = Sent::default();
    for _ in 0..400 {
        churn.tick(&mut s);
        s.step();
        sent.add(&s.last_send);
    }
    // TRAN-21: verdicts taken back when a late ack arrived, over the three connections.
    sent.spurious_losses = s
        .server
        .endpoint
        .connections()
        .map(|c| c.stats().spurious_losses)
        .sum();
    (payload_digest(&s), sent)
}

fn pinned_run(mode: euc_replication::SendMode, seed: u64) -> u64 {
    let (digest, sent) = churn_run(mode, seed, 0.1);
    println!("pinned run {mode:?} seed {seed}: {sent:?}");
    digest
}

/// REPL-32's cost: the records it adds are a small share of what a churning session sends at
/// any loss rate, and the table of bytes a client the build spec quotes. An entity is unsettled
/// after a loss guess or a move away from its owner, and costs a record only when its state
/// then equals the acked one, so at 0% loss the only added records follow ownership moves.
/// REPL-33 adds up to one record a spawn, once its `Spawn` is delivered.
#[test]
fn unsettled_records_are_a_small_share() {
    for loss in [0.0, 0.01, 0.3] {
        for seed in [21, 7] {
            let (_, sent) = churn_run(euc_replication::SendMode::Delta, seed, loss);
            println!(
                "loss {loss}, seed {seed}: {sent:?}; {} bytes a client",
                sent.bytes / 3
            );
            // REPL-33 adds at most one record a spawn, once it is delivered.
            assert!(
                sent.unsettled_records * 50 <= sent.records + sent.spawns_delivered * 50,
                "loss {loss}, seed {seed}: {sent:?}"
            );
        }
    }
}

/// REPL-21: every byte sent is pinned, in both modes, under loss, with spawns, despawns, index
/// reuse, ownership and oversize entities. The digests were generated on `main` at cbcacbc3 (see
/// `PINNED` for the deliberate REPL-24 change),
/// before REPL-21; a rewrite of the send path that changes no behaviour keeps them (REPL-20 and
/// REPL-07 reuse this pin, and a deliberate change updates it with a note why).
///
/// It is also the only guard of two REPL-33 rules no behavioural test can tell apart: a
/// member's dropped flag is decided at send, not at ack (A3, mutation R5), and no entity is
/// forced to be a candidate while its `Spawn` is undelivered (A2, mutation R6; the held-back
/// list reaches it in this churn). Any future re-pin re-runs those two mutations.
#[test]
fn every_payload_sent_is_pinned() {
    let got = [
        pinned_run(euc_replication::SendMode::Delta, 21),
        pinned_run(euc_replication::SendMode::FullState, 21),
        pinned_run(euc_replication::SendMode::Delta, 7),
    ];
    println!("payload digests: {got:#018x?}");
    assert_eq!(got, PINNED);
}

/// REPL-33's pin proof: with its rule turned off (the `test-faults` hook), every digest was the
/// one `main` had before it. TRAN-21 and REPL-10 moved them since; with late acks ignored and
/// REPL-10's burst hook (`EUC_REPL10_BURST_JOIN=1`) they are `BEFORE_REPL_33` again
/// (`ci-logs/repl10-pins.log`).
#[test]
fn with_the_delivery_rule_off_the_payloads_are_as_before_it() {
    euc_replication::faults::set_delivery_rule_off(true);
    let got = [
        pinned_run(euc_replication::SendMode::Delta, 21),
        pinned_run(euc_replication::SendMode::FullState, 21),
        pinned_run(euc_replication::SendMode::Delta, 7),
    ];
    euc_replication::faults::set_delivery_rule_off(false);
    println!("payload digests with the rule off: {got:#018x?}");
    assert_eq!(got, RULE_OFF);
}

/// REPL-31's pin proof: its pacing moves no pinned run. With it off (the `test-faults` switch),
/// every `Spawn` on `events` as before, the pinned runs, the runs with REPL-33's rule off and the
/// by-value runs are still `PINNED` and `RULE_OFF`; only its wire version moved them.
#[test]
fn with_mass_enter_off_the_payloads_are_as_before_repl_31() {
    let (pinned, rule_off, by_value) = pins_with(&[]);
    println!("before REPL-31: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
    assert_eq!(pinned, PINNED);
    assert_eq!(rule_off, RULE_OFF);
    assert_eq!(by_value, [PINNED[0], PINNED[2]]);
}

/// TRAN-21's pin proof: with late acks ignored again (the transport's `test-faults` switch), every
/// digest is the one this build had before it: the pinned runs, the runs with REPL-33's rule off,
/// and the by-value runs. REPL-10 merged after TRAN-21, so "before" here is REPL-10's digests as
/// first pinned on a tree without TRAN-21; with REPL-10's burst hook as well
/// (`EUC_REPL10_BURST_JOIN=1`) they are `main`'s before both (`ci-logs/repl10-pins.log`).
#[test]
fn with_late_acks_ignored_the_payloads_are_as_before_tran_21() {
    // TRAN-24, TRAN-26, TRAN-25, TRAN-31 and TRAN-33 came after: their switches are off too, so the run
    // is the transport TRAN-21 changed. REPL-31's pacing came after too.
    euc_replication::faults::set_mass_enter_off(true);
    euc_transport::faults::set_handshake_seed_off(true);
    euc_transport::faults::set_ack_delay_allowance_off(true);
    euc_transport::faults::set_route_rule_off(true);
    euc_transport::faults::set_connected_ack_off(true);
    euc_transport::faults::set_probe_gate_off(true);
    euc_transport::faults::set_response_ack_off(true);
    euc_transport::faults::set_late_ack_off(true);
    let pinned = [
        pinned_run(euc_replication::SendMode::Delta, 21),
        pinned_run(euc_replication::SendMode::FullState, 21),
        pinned_run(euc_replication::SendMode::Delta, 7),
    ];
    euc_replication::faults::set_delivery_rule_off(true);
    let rule_off = [
        pinned_run(euc_replication::SendMode::Delta, 21),
        pinned_run(euc_replication::SendMode::FullState, 21),
        pinned_run(euc_replication::SendMode::Delta, 7),
    ];
    euc_replication::faults::set_delivery_rule_off(false);
    let by_value = {
        let _by_value = ByValue::on();
        [
            pinned_run(euc_replication::SendMode::Delta, 21),
            pinned_run(euc_replication::SendMode::Delta, 7),
        ]
    };
    euc_transport::faults::set_late_ack_off(false);
    euc_transport::faults::set_handshake_seed_off(false);
    euc_transport::faults::set_ack_delay_allowance_off(false);
    euc_transport::faults::set_route_rule_off(false);
    euc_transport::faults::set_connected_ack_off(false);
    euc_transport::faults::set_probe_gate_off(false);
    euc_transport::faults::set_response_ack_off(false);
    euc_replication::faults::set_mass_enter_off(false);
    println!("before TRAN-21: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
    assert_eq!(pinned, BEFORE_TRAN_21);
    assert_eq!(rule_off, RULE_OFF_BEFORE_TRAN_21);
    assert_eq!(by_value, [BEFORE_TRAN_21[0], BEFORE_TRAN_21[2]]);
}

/// A fault switch: `faults::set_*_off`.
type Switch = fn(bool);

/// The pinned runs, the runs with REPL-33's rule off and the by-value runs, with `off` set on
/// this thread's transport switches for the whole of them.
fn pins_with(off: &[Switch]) -> ([u64; 3], [u64; 3], [u64; 2]) {
    // REPL-31 came after every change these pins prove: its pacing is off for all of them.
    euc_replication::faults::set_mass_enter_off(true);
    for set in off {
        set(true);
    }
    let pinned = [
        pinned_run(euc_replication::SendMode::Delta, 21),
        pinned_run(euc_replication::SendMode::FullState, 21),
        pinned_run(euc_replication::SendMode::Delta, 7),
    ];
    euc_replication::faults::set_delivery_rule_off(true);
    let rule_off = [
        pinned_run(euc_replication::SendMode::Delta, 21),
        pinned_run(euc_replication::SendMode::FullState, 21),
        pinned_run(euc_replication::SendMode::Delta, 7),
    ];
    euc_replication::faults::set_delivery_rule_off(false);
    let by_value = {
        let _by_value = ByValue::on();
        [
            pinned_run(euc_replication::SendMode::Delta, 21),
            pinned_run(euc_replication::SendMode::Delta, 7),
        ]
    };
    for set in off {
        set(false);
    }
    euc_replication::faults::set_mass_enter_off(false);
    (pinned, rule_off, by_value)
}

/// TRAN-31's pin proof (R8, R15): with `Connected` unnamed and the probe gate off (and TRAN-33,
/// which came after, off too), every digest
/// is the one before it. Each switch alone is printed, to show which moved them.
#[test]
fn with_tran31_off_the_payloads_are_as_before_tran_31() {
    let (named_off, _, _) = pins_with(&[
        euc_transport::faults::set_response_ack_off,
        euc_transport::faults::set_connected_ack_off,
    ]);
    let (gate_off, _, _) = pins_with(&[
        euc_transport::faults::set_response_ack_off,
        euc_transport::faults::set_probe_gate_off,
    ]);
    println!(
        "TRAN-31 with only S1 and S2 off: {named_off:#018x?}; only the gate off: {gate_off:#018x?}"
    );
    let (pinned, rule_off, by_value) = pins_with(&[
        euc_transport::faults::set_response_ack_off,
        euc_transport::faults::set_connected_ack_off,
        euc_transport::faults::set_probe_gate_off,
    ]);
    println!("before TRAN-31: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
    assert_eq!(pinned, BEFORE_TRAN_31);
    assert_eq!(rule_off, RULE_OFF_BEFORE_TRAN_31);
    assert_eq!(by_value, [BEFORE_TRAN_31[0], BEFORE_TRAN_31[2]]);
}

/// TRAN-33's pin proof (D9): with the server's ack of the response off, every digest is the
/// one before it. All eight on/off combinations of TRAN-33's switch and TRAN-31's two are
/// printed; all three off is `BEFORE_TRAN_31`, as the TRAN-31 proof shows.
#[test]
fn with_tran33_off_the_payloads_are_as_before_tran_33() {
    let switches: [(&str, Switch); 3] = [
        ("response ack", euc_transport::faults::set_response_ack_off),
        (
            "connected ack",
            euc_transport::faults::set_connected_ack_off,
        ),
        ("probe gate", euc_transport::faults::set_probe_gate_off),
    ];
    for mask in 0..8u32 {
        let off: Vec<Switch> = (0..3)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| switches[i].1)
            .collect();
        let names: Vec<&str> = (0..3)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| switches[i].0)
            .collect();
        let (pinned, rule_off, by_value) = pins_with(&off);
        println!("off {names:?}: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
        match mask {
            0 => assert_eq!((pinned, rule_off), (PINNED, RULE_OFF)),
            1 => assert_eq!(
                (pinned, rule_off),
                (BEFORE_TRAN_33, RULE_OFF_BEFORE_TRAN_33)
            ),
            7 => assert_eq!(
                (pinned, rule_off),
                (BEFORE_TRAN_31, RULE_OFF_BEFORE_TRAN_31)
            ),
            _ => {}
        }
    }
    let (pinned, rule_off, by_value) = pins_with(&[euc_transport::faults::set_response_ack_off]);
    assert_eq!(pinned, BEFORE_TRAN_33);
    assert_eq!(rule_off, RULE_OFF_BEFORE_TRAN_33);
    assert_eq!(by_value, [BEFORE_TRAN_33[0], BEFORE_TRAN_33[2]]);
    // The delivery rule is still told apart.
    assert_ne!(PINNED, RULE_OFF);
}

/// TRAN-25 moved no digest: with its route rule off they are all the same. Its rule and its
/// one-cut-per-round-trip spacing do change the transport TRAN-26 replaced, so the earlier
/// proofs turn it off too.
#[test]
fn with_the_route_rule_off_the_payloads_are_as_before_tran_25() {
    let (pinned, rule_off, by_value) = pins_with(&[euc_transport::faults::set_route_rule_off]);
    println!("before TRAN-25: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
    assert_eq!(pinned, PINNED);
    assert_eq!(rule_off, RULE_OFF);
    assert_eq!(by_value, [PINNED[0], PINNED[2]]);
}

/// J10's pin proof: with the cap on a seed in doubt off (and TRAN-25's route rule), every
/// digest is J9's.
#[test]
fn with_the_seed_cap_off_the_payloads_are_as_before_j10() {
    let (pinned, rule_off, by_value) = pins_with(&[
        euc_transport::faults::set_response_ack_off,
        euc_transport::faults::set_connected_ack_off,
        euc_transport::faults::set_probe_gate_off,
        euc_transport::faults::set_seed_cap_off,
        euc_transport::faults::set_route_rule_off,
    ]);
    println!("before J10: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
    assert_eq!(pinned, BEFORE_J10);
    assert_eq!(rule_off, RULE_OFF_BEFORE_J10);
    assert_eq!(by_value, [BEFORE_J10[0], BEFORE_J10[2]]);
}

/// J9's pin proof: with the seed's doubt off (and TRAN-25's route rule), every digest is the
/// one before it.
#[test]
fn with_the_seed_doubt_off_the_payloads_are_as_before_j9() {
    let (pinned, rule_off, by_value) = pins_with(&[
        euc_transport::faults::set_response_ack_off,
        euc_transport::faults::set_connected_ack_off,
        euc_transport::faults::set_probe_gate_off,
        euc_transport::faults::set_seed_doubt_off,
        euc_transport::faults::set_route_rule_off,
    ]);
    println!("before J9: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
    assert_eq!(pinned, BEFORE_J9);
    assert_eq!(rule_off, RULE_OFF_BEFORE_J9);
    assert_eq!(by_value, [BEFORE_J9[0], BEFORE_J9[2]]);
}

/// TRAN-26's pin proof: with the ack-delay allowance off (and J9's seed doubt and TRAN-25's
/// route rule, which came after), every digest is TRAN-24's.
#[test]
fn with_the_ack_delay_allowance_off_the_payloads_are_as_before_tran_26() {
    let (pinned, rule_off, by_value) = pins_with(&[
        euc_transport::faults::set_response_ack_off,
        euc_transport::faults::set_connected_ack_off,
        euc_transport::faults::set_probe_gate_off,
        euc_transport::faults::set_ack_delay_allowance_off,
        euc_transport::faults::set_seed_doubt_off,
        euc_transport::faults::set_route_rule_off,
    ]);
    println!("before TRAN-26: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
    assert_eq!(pinned, BEFORE_TRAN_26);
    assert_eq!(rule_off, RULE_OFF_BEFORE_TRAN_26);
    assert_eq!(by_value, [BEFORE_TRAN_26[0], BEFORE_TRAN_26[2]]);
}

/// TRAN-24's pin proof: with the handshake seed off (and TRAN-26's allowance and TRAN-25's
/// route rule, which came after), every digest is the one this build had before it.
#[test]
fn with_the_handshake_seed_off_the_payloads_are_as_before_tran_24() {
    let (pinned, rule_off, by_value) = pins_with(&[
        euc_transport::faults::set_response_ack_off,
        euc_transport::faults::set_connected_ack_off,
        euc_transport::faults::set_probe_gate_off,
        euc_transport::faults::set_handshake_seed_off,
        euc_transport::faults::set_ack_delay_allowance_off,
        euc_transport::faults::set_route_rule_off,
    ]);
    println!("before TRAN-24: {pinned:#018x?} {rule_off:#018x?} {by_value:#018x?}");
    assert_eq!(pinned, BEFORE_TRAN_24);
    assert_eq!(rule_off, RULE_OFF_BEFORE_TRAN_24);
    assert_eq!(by_value, [BEFORE_TRAN_24[0], BEFORE_TRAN_24[2]]);
}

/// Generated on `main` at cbcacbc3 (before REPL-21, which kept them). REPL-24 changed the two
/// delta-mode digests on purpose: owned entities now go to their owner every tick. REPL-05
/// changed all three on purpose and only through the server's `Hello`: wire version 4 and the
/// encoding-version-2 schema and class table hashes. No RPC is sent in these runs.
/// REPL-07 changed the two delta-mode digests on purpose: selection by priority, owned then due
/// then by weight × age, replaces the round robin, so which message carries which entity
/// changes, and the byte budget held back 47 candidates in the spawn waves of these runs. The
/// full-state digest is unchanged.
/// REPL-32 changed the two delta-mode digests on purpose: an entity that is unsettled (a state
/// newer than the acked one was sent to it as the owner, or was reported lost) gets its state
/// as a record where the send used to count it covered with none. That is 4 records of 5,186
/// in the first run and 6 of 4,232 in the third (`SendReport::unsettled_records`); the runs
/// are over a lossy link, so every later byte differs too. The full-state digest is unchanged.
/// REPL-33 changed the two delta-mode digests on purpose: a snapshot sent before the client was
/// given the entity's `Spawn` makes no baseline, and the entity gets one record after its
/// `Spawn` is delivered. Records 5,186 → 5,306 and 4,232 → 4,341 (119 and 126 spawns
/// delivered); `with_the_delivery_rule_off_the_payloads_are_as_before_it` reproduces the old
/// digests with the rule off. The full-state digest is unchanged.
/// REPL-10 changed all three on purpose, through the join path and the `Hello`'s version byte
/// only: the scene's entities exist before the first send, so they reach the client as
/// `SpawnBatch`es on `blob` instead of `Spawn`s on `events`, and every later byte differs. With
/// the burst hook (`EUC_REPL10_BURST_JOIN=1`: the catch-up set as one burst on `events`, version
/// 4 in the `Hello`) the digests before it reproduce (`ci-logs/repl10-pins.log`).
///
/// TRAN-21 (merged before REPL-10) changed the two delta-mode digests on purpose: a packet
/// declared lost whose ack then arrives is taken back as a spurious loss. Snapshots are
/// unreliable and keep `Lost`, so REPL-32's unsettled path runs much as before. The digests move
/// through the reliable units on `events` the late ack settles (REPL-33's delivered point and
/// fewer `events` resends), and through the new round-trip samples, which change the resend
/// timeout and congestion control's available bandwidth. The runs report `spurious_losses` > 0
/// (see `Sent`); `with_late_acks_ignored_the_payloads_are_as_before_tran_21` reproduces the
/// digests before it with late acks ignored.
///
/// TRAN-24 changed all three on purpose, through transport's timing only: the handshake seeds
/// each end's round trip, so no packet is declared lost or resent before the first sample, and
/// the resend timeout and congestion control's available bandwidth differ from the first tick.
/// No replication code changed. `with_the_handshake_seed_off_the_payloads_are_as_before_tran_24`
/// reproduces the digests before it with the seed off; REPL-33's mutations R5 and R6 were re-run
/// against the new pins (`ci-logs/p4m/tran24-pins.log`).
///
/// TRAN-26 changed all three on purpose, through transport's timing only: the peer's claimed
/// ack delay is clamped to 100 ms where it is subtracted from a sample, and the unit resend
/// timeout and the loss limit allow for it, so fewer units are resent before their ack.
/// `with_the_ack_delay_allowance_off_the_payloads_are_as_before_tran_26` reproduces the digests
/// before it; R5 and R6 were re-run against the new pins (`ci-logs/p4m/tran26-pins.log`).
///
/// TRAN-25 moved none. J9 (the review ruling on TRAN-24's seed after a resend) changed all
/// three on purpose, through transport's timing only: a handshake answered after a resend seeds
/// `rttvar` from the gap between the first and last sends, not half the bound, so the RTO
/// before the first data sample is shorter and units resend sooner.
/// `with_the_seed_doubt_off_the_payloads_are_as_before_j9` reproduces the digests before it; R5
/// and R6 were re-run against the new pins (`ci-logs/p4m/tran25-pins.log`).
///
/// J10 and J13 changed all three on purpose, through transport's timing only: while the seed is
/// in doubt the unit RTO is at most `max(3 L, 200 ms)`, and the first data sample replaces the
/// seed, so units lost early resend sooner. TRAN-25's spacing on the newest sample (J11) moved
/// none. `with_the_seed_cap_off_the_payloads_are_as_before_j10` reproduces J9's digests; R5 and
/// R6 were re-run against the new pins (`ci-logs/p4m/tran25-pins.log`).
///
/// TRAN-31 changed all three on purpose, through transport's timing only: neither end sends a
/// path MTU probe before its first data sample, so the first ack names a data packet and the
/// first sample is exact, and the server names a `Connected` copy from its ring when that is
/// the newest packet acked. `with_tran31_off_the_payloads_are_as_before_tran_31` reproduces
/// the digests before it with both switches.
///
/// TRAN-33 changed the third run's digest (delta mode, seed 7) on purpose, through
/// transport's timing only: the server acks the `ChallengeResponse` it accepts, and a client
/// that sent several responses holds its round trip open until the server's first packet
/// names one, so the client's seed is exact where it was the bound, and its unit RTO and
/// congestion control's available bandwidth differ from the first tick. The first two runs'
/// digests are main's: in them the named response's sample was longer than the bound (an
/// ack delay cut by the clamp), and such a sample seeds the bound, as before. No replication
/// code changed. `with_tran33_off_the_payloads_are_as_before_tran_33` reproduces the digests
/// before it with `set_response_ack_off`, and prints all eight combinations with TRAN-31's
/// two switches.
///
/// REPL-25 changed every digest on purpose, and only through the wire: version 6 in the
/// `Hello`, the schema and class table hashes of encoding version 3, and one exact flag before
/// every full body (unset in these runs, which have no `owner_exact` component). The switch
/// proofs below are re-pinned under the new wire with the same switches; each constant's value
/// before REPL-25 is in the comment above it, and the equalities between them are as before.
///
/// REPL-31 moved every digest again, only through the wire: version 7 in the `Hello`. Its
/// mass-enter pacing moves none of these runs (`with_mass_enter_off_the_payloads_are_as_before_repl_31`),
/// and the switch proofs run with it off. Each constant's value before REPL-31 is in the comment
/// above it.
///
/// NETC-59 moved every digest once more, only through the `Hello`: version 8 and the byte that says it has no settings. With
/// the old `Hello` in this build all of them were as before. Each constant's value before is in the comment above it.
// Before REPL-25: [0xea54_8fdc_c877_0d8f, 0x7372_6369_1f70_e7ba, 0x4c82_effb_ee01_d820].
// Before REPL-31: [0x6fe1_b5e8_b448_9369, 0x7f0d_4e55_5ff1_c9fa, 0xcbfe_61d1_c8a6_aec4].
// Before NETC-59: [0x3185_bb35_b703_3956, 0x5b9e_2a66_26cd_7665, 0x13a0_a7bd_7dc4_9581].
const PINNED: [u64; 3] = [
    0x6eaf_6e3e_d439_65bc,
    0x90da_7e51_9124_9271,
    0xfdd8_b91f_a3aa_d5ed,
];
/// The digests with REPL-33's rule off.
// Before REPL-25: [0xfa23_4f92_80a6_5b7d, 0x7372_6369_1f70_e7ba, 0x474c_0b4f_24be_6f6a].
// Before REPL-31: [0xba05_19ea_538b_745e, 0x7f0d_4e55_5ff1_c9fa, 0x92f5_d33b_95af_f25c].
// Before NETC-59: [0xbb68_86a6_f7f4_75a9, 0x5b9e_2a66_26cd_7665, 0x6bc9_b46b_cb34_e643].
const RULE_OFF: [u64; 3] = [
    0xe0d3_77c8_31a9_cbdf,
    0x90da_7e51_9124_9271,
    0xf109_be09_7544_fbff,
];
/// `PINNED` and `RULE_OFF` before TRAN-33 (TRAN-31's pins).
// Before REPL-25: [0xea54_8fdc_c877_0d8f, 0x7372_6369_1f70_e7ba, 0xd03c_1f94_94cf_4875].
// Before REPL-31: [0x6fe1_b5e8_b448_9369, 0x7f0d_4e55_5ff1_c9fa, 0xd9c0_c468_def6_ffb6].
// Before NETC-59: [0x3185_bb35_b703_3956, 0x5b9e_2a66_26cd_7665, 0x6f45_e644_5c43_99c1].
const BEFORE_TRAN_33: [u64; 3] = [
    0x6eaf_6e3e_d439_65bc,
    0x90da_7e51_9124_9271,
    0x7168_f72d_5fd6_bdcd,
];
// Before REPL-25: [0xfa23_4f92_80a6_5b7d, 0x7372_6369_1f70_e7ba, 0xb21d_7a5f_09ac_678e].
// Before REPL-31: [0xba05_19ea_538b_745e, 0x7f0d_4e55_5ff1_c9fa, 0xb6c8_1b5f_ea09_c94b].
// Before NETC-59: [0xbb68_86a6_f7f4_75a9, 0x5b9e_2a66_26cd_7665, 0xd137_a3a4_1afd_6e40].
const RULE_OFF_BEFORE_TRAN_33: [u64; 3] = [
    0xe0d3_77c8_31a9_cbdf,
    0x90da_7e51_9124_9271,
    0xc4cf_889d_b47d_9560,
];
/// `PINNED` and `RULE_OFF` before TRAN-31 (J10's pins).
// Before REPL-25: [0xe4f1_51b4_8f32_6acb, 0xd9e0_1dd8_39c5_78f2, 0xc630_9a66_a36c_8fab].
// Before REPL-31: [0x177f_69e3_2b6c_e797, 0xeb16_86eb_34cc_f229, 0x5b62_c4da_f716_e32a].
// Before NETC-59: [0x73dc_cf44_5697_9cee, 0x0a77_77c7_7042_bfd2, 0xb309_14bc_5993_e7b3].
const BEFORE_TRAN_31: [u64; 3] = [
    0x38fa_0414_d336_41ce,
    0xe129_5959_5e77_39e6,
    0x3f3f_f86c_74f7_1833,
];
// Before REPL-25: [0x4a42_fa2c_c997_288b, 0xd9e0_1dd8_39c5_78f2, 0xcf4d_2195_cc03_8c9c].
// Before REPL-31: [0xcbb8_3792_c173_8c2b, 0xeb16_86eb_34cc_f229, 0xf5c4_c6a7_ff22_7f21].
// Before NETC-59: [0x2c22_7820_c1a8_ab62, 0x0a77_77c7_7042_bfd2, 0x4f78_afa7_bee7_8e98].
const RULE_OFF_BEFORE_TRAN_31: [u64; 3] = [
    0x9285_c47b_bd92_7768,
    0xe129_5959_5e77_39e6,
    0x9083_4bf9_7970_ac90,
];
/// `PINNED` and `RULE_OFF` before J10 (J9's pins).
// Before REPL-25: [0x8441_c880_e123_f94f, 0x6852_21d5_49c9_2df3, 0xece2_de37_8400_51a9].
// Before REPL-31: [0x0163_953f_015c_bd73, 0x2eab_1b23_a26e_a60e, 0xcdc0_b72d_e556_8d63].
// Before NETC-59: [0xdc8f_7e4a_e401_011e, 0x118e_9819_e9b5_950d, 0x84c2_dee7_121d_e0a6].
const BEFORE_J10: [u64; 3] = [
    0xcf35_e3eb_ed9f_3036,
    0xd709_de3d_ae87_9dd9,
    0xe672_3ce1_2d22_8b50,
];
// Before REPL-25: [0x788f_e052_3906_0531, 0x6852_21d5_49c9_2df3, 0xa0a9_c12e_e9ef_ac37].
// Before REPL-31: [0x4265_970a_7eec_84cc, 0x2eab_1b23_a26e_a60e, 0x7258_38f1_87ee_829e].
// Before NETC-59: [0xee92_d7f1_35c6_fd21, 0x118e_9819_e9b5_950d, 0x4c18_f66c_182b_5d39].
const RULE_OFF_BEFORE_J10: [u64; 3] = [
    0xbdf1_5fe2_99a7_a65f,
    0xd709_de3d_ae87_9dd9,
    0xb16c_1b7c_98e5_c93b,
];
/// `PINNED` and `RULE_OFF` before J9 (TRAN-26's pins, which TRAN-25 kept).
// Before REPL-25: [0x0699_a52d_4541_74f1, 0x435e_ee40_bd3a_ec59, 0x9883_d80c_0c65_935a].
// Before REPL-31: [0x3118_6222_d5ac_b4a7, 0x3f53_e5ad_120e_3bf2, 0x52b9_1e16_949a_f6fb].
// Before NETC-59: [0x1a40_fc7e_ea5b_d502, 0x36fe_962b_e00f_9bf9, 0x23ae_10f4_b0ad_cf7e].
const BEFORE_J9: [u64; 3] = [
    0x12d7_7e62_b384_c09a,
    0x3206_c63d_318b_2555,
    0x48f5_405b_e302_6f72,
];
// Before REPL-25: [0x55ce_301a_7647_e43b, 0x435e_ee40_bd3a_ec59, 0xaa98_75d4_5e1a_e2f7].
// Before REPL-31: [0x2bf5_e701_a549_a866, 0x3f53_e5ad_120e_3bf2, 0x4000_7402_7d03_42ca].
// Before NETC-59: [0x972b_2e83_575c_3793, 0x36fe_962b_e00f_9bf9, 0x361e_bfd7_30c8_d4b5].
const RULE_OFF_BEFORE_J9: [u64; 3] = [
    0x2dde_3244_f176_df51,
    0x3206_c63d_318b_2555,
    0x9861_81be_fd2c_b811,
];
/// `PINNED` and `RULE_OFF` before TRAN-26 (TRAN-24's pins).
// Before REPL-25: [0x5488_081c_12e7_499a, 0x4787_b3ec_974c_2f64, 0x8a5d_7443_66d5_7320].
// Before REPL-31: [0xe2ae_93f4_50ed_8a0e, 0xe182_589b_dcba_18d6, 0x7042_29be_09e7_fad0].
// Before NETC-59: [0x8c6e_71d7_fdeb_835f, 0x21f6_d0fb_383e_502b, 0xe0db_b34e_cf4f_2f39].
const BEFORE_TRAN_26: [u64; 3] = [
    0x8341_c8f4_08e0_063d,
    0x3fc0_c5de_9cba_964d,
    0x809b_52ae_3d92_f12d,
];
// Before REPL-25: [0xedfb_9ca8_eba4_0d8f, 0x4787_b3ec_974c_2f64, 0x052b_1ecf_60e1_b113].
// Before REPL-31: [0xddc2_5b19_6642_564d, 0xe182_589b_dcba_18d6, 0xfde6_01c4_ba39_f964].
// Before NETC-59: [0x490c_af9e_fa1a_e15a, 0x21f6_d0fb_383e_502b, 0x5a06_d34a_3063_f391].
const RULE_OFF_BEFORE_TRAN_26: [u64; 3] = [
    0x5280_40ba_5e6e_89d2,
    0x3fc0_c5de_9cba_964d,
    0xf64a_4e6d_a809_7b8f,
];
/// `PINNED` and `RULE_OFF` before TRAN-24.
// Before REPL-25: [0xbba7_d785_f270_3014, 0x62df_53be_b4c9_61d6, 0x3be4_0fd1_9c4f_a46d].
// Before REPL-31: [0x62aa_8b60_e350_1233, 0x27f4_eb09_ead9_28dc, 0x78bf_4397_3906_9b96].
// Before NETC-59: [0x3a2d_9c90_f6ec_448c, 0xfe4d_82f6_54ce_84a9, 0xaa5f_aef6_a093_03a7].
const BEFORE_TRAN_24: [u64; 3] = [
    0xfe58_032d_373c_9ba0,
    0xb2cf_3764_b97b_d301,
    0x3128_a4e0_8423_e487,
];
// Before REPL-25: [0xba07_fb47_7ce0_4f3e, 0x62df_53be_b4c9_61d6, 0xcb40_738e_668f_b8d0].
// Before REPL-31: [0xdb19_0a03_87bf_a008, 0x27f4_eb09_ead9_28dc, 0x7773_39ba_0f62_6ec2].
// Before NETC-59: [0x3627_71eb_5712_d7c5, 0xfe4d_82f6_54ce_84a9, 0xd9aa_3731_9b90_6d59].
const RULE_OFF_BEFORE_TRAN_24: [u64; 3] = [
    0xbfb7_a5f6_85b9_f7bf,
    0xb2cf_3764_b97b_d301,
    0xafe6_6bea_c5b4_51b9,
];
/// `PINNED` and `RULE_OFF` before TRAN-21 (REPL-10's first pins).
// Before REPL-25: [0x392b_26a0_f44f_726b, 0x62df_53be_b4c9_61d6, 0xa266_c4da_89e8_8a53].
// Before REPL-31: [0x5472_a700_637e_feeb, 0x27f4_eb09_ead9_28dc, 0x62ef_8fff_6d4a_7961].
// Before NETC-59: [0x3f24_b3f5_8385_85da, 0xfe4d_82f6_54ce_84a9, 0x018c_47e9_1b0c_ac62].
const BEFORE_TRAN_21: [u64; 3] = [
    0x1c3a_af7f_5fee_2324,
    0xb2cf_3764_b97b_d301,
    0x86b6_27c2_f190_ec52,
];
// Before REPL-25: [0xba07_fb47_7ce0_4f3e, 0x62df_53be_b4c9_61d6, 0x7ca2_7327_bc08_afc8].
// Before REPL-31: [0xdb19_0a03_87bf_a008, 0x27f4_eb09_ead9_28dc, 0xfa36_d63f_ffb0_9493].
// Before NETC-59: [0x3627_71eb_5712_d7c5, 0xfe4d_82f6_54ce_84a9, 0x37a0_3e12_7098_9aa0].
const RULE_OFF_BEFORE_TRAN_21: [u64; 3] = [
    0xbfb7_a5f6_85b9_f7bf,
    0xb2cf_3764_b97b_d301,
    0xc9bd_dc19_bcad_1900,
];
// Before REPL-10 (TRAN-21's pins): [0x5841_ff42_7f62_819d, 0x5698_1fa0_6e7b_8098,
// 0x3944_e9a6_be87_9a21]; with the rule off [0xa6a5_9b26_e2b4_9d3d, 0x5698_1fa0_6e7b_8098,
// 0xdc74_7dd7_db5e_5ee6].
// Before TRAN-21 and REPL-10: [0xee00_edb5_49a3_6834, 0x5698_1fa0_6e7b_8098,
// 0x5d32_f2bc_a724_82bb]; with the rule off, `BEFORE_REPL_33`.
// `BEFORE_REPL_33`, `PINNED` before REPL-33: [0xa6a5_9b26_e2b4_9d3d, 0x5698_1fa0_6e7b_8098,
// 0x3d26_6de6_a175_ecb6].
// Before REPL-32: [0x1559_9b5a_6797_c6bd, 0x5698_1fa0_6e7b_8098, 0x666b_780d_9cc0_3c75].
// Before REPL-07: [0x719b_48da_5675_2f0d, 0x5698_1fa0_6e7b_8098, 0x4434_a5ed_e62b_4cba].
// Before REPL-05: [0xb49b_6ccb_fd01_122f, 0x09bc_197a_4a8a_5cc6, 0x5704_5eb6_827f_4d0c].
// Before REPL-24: [0x56a1_d313_b2c0_6bc3, 0x09bc_197a_4a8a_5cc6, 0xb901_efcf_82b2_19c3].

/// Turns the by-value delta path on for this thread until dropped (TRAN-22).
struct ByValue;

impl ByValue {
    fn on() -> Self {
        euc_replication::value_deltas::force(true);
        ByValue
    }
}

impl Drop for ByValue {
    fn drop(&mut self) {
        euc_replication::value_deltas::force(false);
    }
}

/// TRAN-22: the bitwise deltas change no byte of a send. The pinned sessions' components all
/// write their deltas from bits, and the same sessions with every delta written by value (decode
/// both, `encode_delta`) give the same digests: every `write_delta_body` output on the live
/// path, under loss, spawns, despawns, ownership and oversize entities.
#[test]
fn deltas_by_value_send_the_pinned_payloads_too() {
    let s = Session::new(0);
    let fast: Vec<&str> = s
        .server
        .registry
        .components()
        .filter(|c| c.delta_bits)
        .map(|c| c.name)
        .collect();
    for name in ["Position", "Ammo", "Pose", "Plan"] {
        assert!(
            fast.iter().any(|n| n.ends_with(name)),
            "{name} has no bitwise delta: {fast:?}"
        );
    }
    let _by_value = ByValue::on();
    let got = [
        pinned_run(euc_replication::SendMode::Delta, 21),
        pinned_run(euc_replication::SendMode::Delta, 7),
    ];
    assert_eq!(got, [PINNED[0], PINNED[2]]);
}

/// REPL-21: a client's records hold ticks as their low 32 bits. An entity sent at t0 that idles
/// until a jump puts its next change at exactly t0 + 2^32 (or t0 + 2^32 + 5) still reaches every
/// client.
fn change_after_a_jump(jump: u64) {
    let mut s = Session::with(2, |k| Some(clean(60 + k as u64)), |_| {});
    s.connect_all();
    s.run(5);
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 1.0, y: 2.0 })
        .unwrap();
    let sent = s.tick + 1;
    s.run(20);
    s.check_complete().unwrap();
    s.tick = sent + jump - 1;
    s.server
        .world
        .insert(e, Position { x: 3.0, y: 4.0 })
        .unwrap();
    // Without a nack: a stale tick read as recent would send a delta against a baseline the
    // client never had.
    let mut reports = vec![ApplyReport::default(); 2];
    for _ in 0..60 {
        s.step();
        add_reports(&s, &mut reports);
    }
    s.check_complete().unwrap();
    for r in &reports {
        assert_eq!((r.missing_baseline, r.nacks_sent), (0, 0), "{r:?}");
    }
}

#[test]
fn a_change_after_a_2_pow_32_tick_jump_arrives() {
    change_after_a_jump(1 << 32);
}

#[test]
fn a_change_after_a_2_pow_32_plus_5_tick_jump_arrives() {
    change_after_a_jump((1 << 32) + 5);
}
