//! Netcode sinks end to end (REPL-22): routed values with their ticks, removals with their
//! reasons, presence in the world, ownership routes and the switch, and the event stream.

mod common;

use std::sync::{Arc, Mutex};

use common::raw::*;
use common::*;
use euc_ecs::{Entity, World};
use euc_replication::{
    ComponentNetId, NetReplicate, RegisteredComponent, ReplicationCommandsExt, ReplicationError,
    ReplicationSink, SinkRemoval, SinkValue,
};
use euc_transport::{DisconnectReason, JitterModel, LinkModel, LossModel, NetConditioner};

#[derive(Clone, Debug, PartialEq)]
enum Ev {
    Value {
        entity: Entity,
        tick: u64,
        id: ComponentNetId,
        /// `Position::x` rounded, `Label`, or `Bulk0::a`.
        v: Option<i64>,
        changed: bool,
        owned: bool,
    },
    Removed {
        entity: Entity,
        tick: u64,
        id: ComponentNetId,
        why: SinkRemoval,
    },
}

impl Ev {
    fn tick(&self) -> u64 {
        match self {
            Ev::Value { tick, .. } | Ev::Removed { tick, .. } => *tick,
        }
    }
}

type Log = Arc<Mutex<Vec<Ev>>>;
type Accept = Box<dyn Fn(&RegisteredComponent, bool) -> bool + Send + Sync>;

/// A sink that records what it gets, and can write a marker `Position` into the world.
struct Recorder {
    accept: Accept,
    log: Log,
    write: Arc<Mutex<Option<f32>>>,
}

impl ReplicationSink for Recorder {
    fn accepts(&self, component: &RegisteredComponent, owned: bool) -> bool {
        (self.accept)(component, owned)
    }

    fn receive(&mut self, world: &mut World, entity: Entity, tick: u64, value: SinkValue<'_>) {
        let v = value
            .downcast_ref::<Position>()
            .map(|p| p.x.round() as i64)
            .or_else(|| value.downcast_ref::<Label>().map(|l| i64::from(l.0)))
            .or_else(|| value.downcast_ref::<Bulk0>().map(|b| b.a));
        self.log.lock().unwrap().push(Ev::Value {
            entity,
            tick,
            id: value.component().net_id,
            v,
            changed: value.changed(),
            owned: value.owned(),
        });
        if let Some(x) = *self.write.lock().unwrap()
            && value.downcast_ref::<Position>().is_some()
        {
            world.insert(entity, Position { x, y: 0.0 }).unwrap();
        }
    }

    fn remove(
        &mut self,
        _world: &mut World,
        entity: Entity,
        tick: u64,
        id: ComponentNetId,
        why: SinkRemoval,
    ) {
        self.log.lock().unwrap().push(Ev::Removed {
            entity,
            tick,
            id,
            why,
        });
    }
}

/// Accepts components whose name ends in `::{name}`, for `owned` (both when `None`).
fn named(names: &'static [&'static str], owned: Option<bool>) -> Accept {
    Box::new(move |c, o| {
        names.iter().any(|n| c.name.ends_with(&format!("::{n}"))) && owned.is_none_or(|w| w == o)
    })
}

fn recorder(accept: Accept) -> (Box<Recorder>, Log, Arc<Mutex<Option<f32>>>) {
    let log = Log::default();
    let write = Arc::new(Mutex::new(None));
    let sink = Recorder {
        accept,
        log: Arc::clone(&log),
        write: Arc::clone(&write),
    };
    (Box::new(sink), log, write)
}

fn drain(log: &Log) -> Vec<Ev> {
    std::mem::take(&mut *log.lock().unwrap())
}

fn link(seed: u64, loss: f32) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 30.0,
            jitter: JitterModel::Normal { sigma_ms: 8.0 },
            loss: LossModel::Random { p: loss },
            reorder_p: 0.05,
            duplicate_p: 0.02,
            ..LinkModel::default()
        },
        seed,
    )
}

fn clean(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(LinkModel::default(), seed)
}

fn cid<T: euc_replication::Replicated>(s: &Session) -> ComponentNetId {
    s.server.registry.net_id::<T>().unwrap()
}

fn world_x(s: &Session, p: Entity) -> Option<i64> {
    s.clients[0]
        .world
        .get::<Position>(p)
        .map(|q| q.x.round() as i64)
}

fn set_x(s: &mut Session, e: Entity, x: f32) {
    s.server.world.insert(e, Position { x, y: 0.0 }).unwrap();
}

/// Asserts each sink's ticks never go backwards for one (entity, component).
fn monotonic(events: &[Ev]) {
    let mut last = std::collections::BTreeMap::new();
    for ev in events {
        let key = match ev {
            Ev::Value { entity, id, .. } | Ev::Removed { entity, id, .. } => {
                (entity.to_bits(), *id)
            }
        };
        let at = last.entry(key).or_insert(0);
        assert!(ev.tick() >= *at, "{ev:?} after tick {at}");
        *at = ev.tick();
    }
}

#[test]
fn sinks_receive_routed_components() {
    let mut s = Session::new(1);
    let (sink, log, write) = recorder(named(&["Position"], None));
    s.clients[0].core.add_sink(sink).unwrap();
    s.connect_all();
    let (late, _, _) = recorder(named(&["Pose"], None));
    assert!(matches!(
        s.clients[0].core.add_sink(late),
        Err(ReplicationError::SinksClosed)
    ));
    let pos = cid::<Position>(&s);
    let e = s.spawn();
    set_x(&mut s, e, 1.0);
    s.server.world.insert(e, Pose { lean: 0.5 }).unwrap();
    s.server.world.insert(e, Label(3)).unwrap();
    s.step();
    s.check_complete().unwrap();
    let p = s.proxy(0, e).unwrap();
    // The `Spawn` value, with the component present in the world; the rest in the world.
    let value = |tick, v, changed| Ev::Value {
        entity: p,
        tick,
        id: pos,
        v: Some(v),
        changed,
        owned: false,
    };
    assert_eq!(drain(&log), vec![value(s.tick, 1, true)]);
    assert_eq!(world_x(&s, p), Some(1));
    let w = &s.clients[0].world;
    assert!(w.get::<Pose>(p).is_some() && w.get::<Label>(p) == Some(&Label(3)));
    // Every applied state hands the routed component, unchanged too.
    for k in 0..3 {
        s.server
            .world
            .insert(
                e,
                Pose {
                    lean: k as f32 * 0.1,
                },
            )
            .unwrap();
        s.step();
        s.check_complete().unwrap();
        assert_eq!(drain(&log), vec![value(s.tick, 1, false)]);
        assert_eq!(s.clients[0].last.as_ref().unwrap().routed, 1);
    }
    set_x(&mut s, e, 5.0);
    s.step();
    assert_eq!(drain(&log), vec![value(s.tick, 5, true)]);
    // The sink owns the value: what it writes survives later states, and the oracle still
    // compares the server's value.
    *write.lock().unwrap() = Some(77.0);
    set_x(&mut s, e, 6.0);
    s.step();
    *write.lock().unwrap() = None;
    assert_eq!(drain(&log), vec![value(s.tick, 6, true)]);
    for k in 0..3 {
        s.server
            .world
            .insert(
                e,
                Pose {
                    lean: -(k as f32) * 0.1,
                },
            )
            .unwrap();
        s.step();
        s.check_complete().unwrap();
        assert_eq!(world_x(&s, p), Some(77));
        drain(&log);
    }
    // The server's removal: the sink first, then the world.
    s.server.world.remove::<Position>(e).unwrap();
    s.step();
    s.check_complete().unwrap();
    let tick = s.tick;
    assert_eq!(
        drain(&log),
        vec![Ev::Removed {
            entity: p,
            tick,
            id: pos,
            why: SinkRemoval::Server
        }]
    );
    assert_eq!(world_x(&s, p), None);
    assert_eq!(s.clients[0].last.as_ref().unwrap().routed_removed, 1);
    // Back again: present in the world with the server's value.
    set_x(&mut s, e, 2.0);
    s.step();
    s.check_complete().unwrap();
    assert_eq!(drain(&log), vec![value(s.tick, 2, true)]);
    assert_eq!(world_x(&s, p), Some(2));
    // The server's `Despawn`.
    s.server.world.despawn(e).unwrap();
    s.step();
    s.check_complete().unwrap();
    let removed = drain(&log);
    assert_eq!(removed.len(), 1);
    assert!(matches!(
        removed[0],
        Ev::Removed {
            entity,
            id,
            why: SinkRemoval::Despawned,
            ..
        } if entity == p && id == pos
    ));
    // A lost connection.
    let e2 = s.spawn();
    set_x(&mut s, e2, 3.0);
    s.step();
    let p2 = s.proxy(0, e2).unwrap();
    drain(&log);
    let conn = s.clients[0].endpoint.connections().next().unwrap().id();
    s.clients[0]
        .endpoint
        .disconnect(conn, DisconnectReason::Closed);
    s.step();
    let removed = drain(&log);
    assert!(
        removed.iter().any(|ev| matches!(
            ev,
            Ev::Removed { entity, why: SinkRemoval::Despawned, .. } if *entity == p2
        )),
        "{removed:?}"
    );
}

#[test]
fn routes_follow_ownership() {
    routes_follow_ownership_in(false);
}

#[test]
fn routes_follow_ownership_under_loss() {
    routes_follow_ownership_in(true);
}

fn routes_follow_ownership_in(lossy: bool) {
    let mut s = if lossy {
        Session::with(1, |i| Some(link(70 + i as u64, 0.1)), |_| {})
    } else {
        Session::new(1)
    };
    let (a, alog, _) = recorder(named(&["Position"], Some(true)));
    let (b, blog, _) = recorder(named(&["Position"], Some(false)));
    s.clients[0].core.add_sink(a).unwrap();
    s.clients[0].core.add_sink(b).unwrap();
    s.connect_all();
    let class = s.class("prop");
    let prop = s.server.world.spawn();
    s.server
        .world
        .insert(
            prop,
            NetReplicate {
                class,
                template: None,
            },
        )
        .unwrap();
    set_x(&mut s, prop, 1.0);
    s.run(if lossy { 90 } else { 3 });
    let c0 = s.server_conn(0).unwrap();
    let lead = if lossy { 40 } else { 5 };
    let (mut a_all, mut b_all) = (drain(&alog), drain(&blog));
    assert!(a_all.is_empty() && !b_all.is_empty());

    // Entry, moving every tick.
    let t = s.tick + lead;
    s.server.world.set_owner(prop, Some(c0), Some(t));
    while s.tick < t + lead {
        let x = (s.tick % 100) as f32;
        set_x(&mut s, prop, x);
        s.step();
        if !lossy {
            s.check_complete().unwrap();
        }
    }
    let (a_in, b_in) = (drain(&alog), drain(&blog));
    for ev in &b_in {
        if let Ev::Value { tick, owned, .. } = ev {
            assert!(*tick < t && !owned, "unowned sink after the switch: {ev:?}");
        }
    }
    assert!(
        b_in.iter().any(|ev| matches!(
            ev,
            Ev::Removed {
                why: SinkRemoval::Rerouted,
                ..
            }
        )),
        "{b_in:?}"
    );
    assert!(a_in
        .iter()
        .all(|ev| matches!(ev, Ev::Value { owned: true, .. })));
    if !lossy {
        // The owned sink's first value is the state at `t`, and nothing before it.
        assert_eq!(a_in.first().map(Ev::tick), Some(t));
        assert!(b_in.contains(&Ev::Removed {
            entity: s.proxy(0, prop).unwrap(),
            tick: t,
            id: cid::<Position>(&s),
            why: SinkRemoval::Rerouted
        }));
    }
    a_all.extend(a_in);
    b_all.extend(b_in);

    // Exit, still: nothing moves from here.
    let t2 = s.tick + lead;
    s.server.world.set_owner(prop, None, Some(t2));
    let still = s.tick;
    while s.tick < t2 + lead {
        s.step();
        if !lossy {
            s.check_complete().unwrap();
        }
    }
    let (a_out, b_out) = (drain(&alog), drain(&blog));
    for ev in &a_out {
        if let Ev::Value { tick, .. } = ev {
            assert!(*tick < t2, "owned sink after the exit: {ev:?}");
        }
    }
    assert!(a_out.iter().any(|ev| matches!(
        ev,
        Ev::Removed {
            why: SinkRemoval::Rerouted,
            ..
        }
    )));
    // The unowned sink gets the newest value, at its tick, which may be before the switch.
    let first = b_out
        .iter()
        .find(|ev| matches!(ev, Ev::Value { .. }))
        .expect("the unowned sink gets a value at the exit");
    assert!(
        matches!(first, Ev::Value { changed: true, owned: false, v: Some(v), .. }
        if *v == ((still - 1) % 100) as i64),
        "{first:?}"
    );
    a_all.extend(a_out);
    b_all.extend(b_out);
    if lossy {
        for (i, c) in s.clients.iter_mut().enumerate() {
            assert!(c.endpoint.set_conditioner(&clean(90 + i as u64)));
        }
        s.run(60);
    }
    s.check_complete().unwrap();
    monotonic(&a_all);
    monotonic(&b_all);
}

#[test]
fn late_ownership_hands_over_at_switch() {
    let (a, alog, _) = recorder(named(&["Position"], Some(true)));
    let (b, blog, _) = recorder(named(&["Position"], Some(false)));
    let mut raw = RawServer::ready_with(|core| {
        core.add_sink(a).unwrap();
        core.add_sink(b).unwrap();
    });
    let pos = raw.cid::<Position>();
    let n = net(0, 0);
    let m = raw.events(spawn(11, n, position(pos, 1.0)));
    raw.step(&[m]).as_ref().unwrap();
    let p = raw.proxy(n).unwrap();
    for (tick, x) in [(12, 2.0), (13, 3.0)] {
        let m = raw.snapshot(chunk(tick, vec![(n, Box::new(position(pos, x)))]));
        raw.step(&[m]).as_ref().unwrap();
    }
    assert!(drain(&alog).is_empty());
    assert_eq!(drain(&blog).len(), 3);
    // Owned from 12, heard after 13 was handed to the unowned sink.
    let m = raw.events(ownership(12, n, true, 12));
    let r = raw.step(&[m]).as_ref().unwrap().clone();
    assert_eq!(r.ownership_late, 1);
    let id = raw.client.registry.net_id::<Position>().unwrap();
    assert_eq!(
        drain(&blog),
        vec![Ev::Removed {
            entity: p,
            tick: 12,
            id,
            why: SinkRemoval::Rerouted
        }]
    );
    assert_eq!(
        drain(&alog),
        vec![Ev::Value {
            entity: p,
            tick: 13,
            id,
            v: Some(3),
            changed: true,
            owned: true
        }]
    );
}

#[test]
fn sink_ticks_never_go_backwards() {
    let (a, alog, _) = recorder(named(&["Position"], Some(true)));
    let (b, blog, _) = recorder(named(&["Position"], Some(false)));
    let mut raw = RawServer::ready_with(|core| {
        core.add_sink(a).unwrap();
        core.add_sink(b).unwrap();
    });
    let pos = raw.cid::<Position>();
    let n = net(0, 0);
    let m = raw.events(spawn(11, n, position(pos, 1.0)));
    raw.step(&[m]).as_ref().unwrap();
    // Reordered in one receive: 15 is handed, 14 is not.
    let (newer, older) = (
        raw.snapshot(chunk(15, vec![(n, Box::new(position(pos, 5.0)))])),
        raw.snapshot(chunk(14, vec![(n, Box::new(position(pos, 4.0)))])),
    );
    raw.step(&[newer, older]).as_ref().unwrap();
    // A switch at 16, then a late state from before it.
    let m = raw.events(ownership(15, n, true, 16));
    raw.step(&[m]).as_ref().unwrap();
    let m = raw.snapshot(chunk(16, vec![(n, Box::new(position(pos, 6.0)))]));
    raw.step(&[m]).as_ref().unwrap();
    let late = raw.snapshot(chunk(15, vec![(n, Box::new(position(pos, 9.0)))]));
    let r = raw.step(&[late]).as_ref().unwrap().clone();
    assert_eq!(r.routed, 0);
    let (a_all, b_all) = (drain(&alog), drain(&blog));
    let ticks = |evs: &[Ev]| evs.iter().map(Ev::tick).collect::<Vec<_>>();
    assert_eq!(ticks(&b_all), vec![11, 15, 16]);
    assert_eq!(ticks(&a_all), vec![16]);
    monotonic(&a_all);
    monotonic(&b_all);
}

#[test]
fn routed_world_switch() {
    // Routed only when owned: unowned, the world takes it.
    let (a, alog, write) = recorder(named(&["Position"], Some(true)));
    let mut raw = RawServer::ready_with(|core| {
        core.add_sink(a).unwrap();
    });
    let pos = raw.cid::<Position>();
    let n = net(0, 0);
    let m = raw.events(spawn_owned(11, n, true, position(pos, 1.0)));
    *write.lock().unwrap() = Some(77.0);
    raw.step(&[m]).as_ref().unwrap();
    let p = raw.proxy(n).unwrap();
    let m = raw.snapshot(chunk(12, vec![(n, Box::new(position(pos, 4.0)))]));
    raw.step(&[m]).as_ref().unwrap();
    let x = |raw: &RawServer| {
        raw.client
            .world
            .get::<Position>(p)
            .map(|q| q.x.round() as i64)
    };
    assert_eq!(x(&raw), Some(77));
    assert_eq!(drain(&alog).len(), 2);
    // Unowned from 14, and no state after it: another entity's `Spawn` carries tick 14.
    let m = raw.events(ownership(13, n, false, 14));
    raw.step(&[m]).as_ref().unwrap();
    assert_eq!(x(&raw), Some(77));
    let m = raw.events(spawn(14, net(1, 0), none));
    raw.step(&[m]).as_ref().unwrap();
    let id = raw.client.registry.net_id::<Position>().unwrap();
    assert_eq!(
        drain(&alog),
        vec![Ev::Removed {
            entity: p,
            tick: 14,
            id,
            why: SinkRemoval::Rerouted
        }]
    );
    // The world has the newest server value again.
    assert_eq!(x(&raw), Some(4));
}

#[test]
fn event_stream_components_route() {
    let mut s = Session::new(1);
    let (sink, log, _) = recorder(named(&["Label", "Bulk0"], None));
    s.clients[0].core.add_sink(sink).unwrap();
    s.connect_all();
    let (label, bulk) = (cid::<Label>(&s), cid::<Bulk0>(&s));
    let e = s.spawn();
    s.server.world.insert(e, Label(3)).unwrap();
    s.step();
    s.check_complete().unwrap();
    let p = s.proxy(0, e).unwrap();
    let mut seen = drain(&log);
    assert_eq!(
        seen,
        vec![Ev::Value {
            entity: p,
            tick: s.tick,
            id: label,
            v: Some(3),
            changed: true,
            owned: false
        }]
    );
    s.server.world.insert(e, Label(4)).unwrap();
    s.step();
    seen = drain(&log);
    assert!(
        matches!(
            seen[..],
            [Ev::Value {
                v: Some(4),
                changed: true,
                ..
            }]
        ),
        "{seen:?}"
    );
    s.server.world.remove::<Label>(e).unwrap();
    s.step();
    s.check_complete().unwrap();
    seen = drain(&log);
    assert!(
        matches!(
            seen[..],
            [Ev::Removed {
                why: SinkRemoval::Server,
                ..
            }]
        ),
        "{seen:?}"
    );
    assert!(s.clients[0].world.get::<Label>(p).is_none());
    // Ten full `Bulk`s pass one message: the entity's snapshot-stream components go on
    // `events`, and the routed one still reaches the sink.
    let big = s.spawn();
    insert_bulk(&mut s.server.world, big, 10, 42);
    s.run(3);
    s.check_complete().unwrap();
    let q = s.proxy(0, big).unwrap();
    seen = drain(&log);
    assert!(
        seen.iter().any(|ev| matches!(
            ev,
            Ev::Value { entity, id, v: Some(42), .. } if *entity == q && *id == bulk
        )),
        "{seen:?}"
    );
    insert_bulk(&mut s.server.world, big, 10, 43);
    s.run(3);
    s.check_complete().unwrap();
    seen = drain(&log);
    assert!(seen.iter().any(|ev| matches!(
        ev,
        Ev::Value { id, v: Some(43), changed: true, .. } if *id == bulk
    )));
    assert!(s.clients[0].world.get::<Bulk0>(q).is_some());
    monotonic(&seen);
}

/// Despawns every proxy it is handed: a sink's bug, which must not fail the receive.
struct Despawner;

impl ReplicationSink for Despawner {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        component.name.ends_with("::Position")
    }

    fn receive(&mut self, world: &mut World, entity: Entity, _: u64, _: SinkValue<'_>) {
        let _ = world.despawn(entity);
    }

    fn remove(&mut self, _: &mut World, _: Entity, _: u64, _: ComponentNetId, _: SinkRemoval) {}
}

#[test]
fn a_sink_that_despawns_its_proxy_cannot_fail_the_receive() {
    let mut s = Session::new(1);
    s.clients[0].core.add_sink(Box::new(Despawner)).unwrap();
    s.connect_all();
    let e = s.spawn();
    set_x(&mut s, e, 1.0);
    s.server.world.insert(e, Pose { lean: 0.5 }).unwrap();
    s.step();
    s.clients[0].last.as_ref().unwrap();
    let net = s.server.core.net_entity(e).unwrap();
    // Unmapped on the next receive, like any proxy client code despawned.
    set_x(&mut s, e, 2.0);
    s.step();
    let r = s.clients[0].last.as_ref().unwrap();
    assert_eq!(r.despawned, 1);
    assert!(s.clients[0].core.map().entity(net).is_none());
}

fn two_routes() -> (RawServer, Log, Log) {
    let (a, alog, _) = recorder(named(&["Position", "Label"], Some(true)));
    let (b, blog, _) = recorder(named(&["Position", "Label"], Some(false)));
    let raw = RawServer::ready_with(|core| {
        core.add_sink(a).unwrap();
        core.add_sink(b).unwrap();
    });
    (raw, alog, blog)
}

#[test]
fn event_states_route_by_ownership_at_their_tick() {
    let (mut raw, alog, blog) = two_routes();
    let label = raw.cid::<Label>();
    let n = net(0, 0);
    let m = raw.events(spawn(11, n, none));
    raw.step(&[m]).as_ref().unwrap();
    // Owned from 15, announced ahead.
    let m = raw.events(ownership(12, n, true, 15));
    raw.step(&[m]).as_ref().unwrap();
    // Before the switch tick, and at it: in one receive, while the change is still pending
    // when each applies.
    let (before, at) = (
        raw.events(event_state(13, n, label, Some(&Label(1)))),
        raw.events(event_state(15, n, label, Some(&Label(2)))),
    );
    raw.step(&[before, at]).as_ref().unwrap();
    let values = |log: &Log| {
        drain(log)
            .into_iter()
            .filter_map(|ev| match ev {
                Ev::Value { tick, v, .. } => Some((tick, v)),
                Ev::Removed { .. } => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(values(&blog), vec![(13, Some(1))]);
    assert_eq!(values(&alog), vec![(15, Some(2))]);
}

#[test]
fn rerouted_is_stamped_with_the_switch_tick() {
    let (mut raw, alog, blog) = two_routes();
    let pos = raw.cid::<Position>();
    let id = raw.client.registry.net_id::<Position>().unwrap();
    let n = net(0, 0);
    let m = raw.events(spawn(11, n, position(pos, 1.0)));
    raw.step(&[m]).as_ref().unwrap();
    let p = raw.proxy(n).unwrap();
    let m = raw.events(ownership(12, n, true, 14));
    raw.step(&[m]).as_ref().unwrap();
    drain(&blog);
    // The state at 14 is lost; 15 is the first on the owned route.
    let m = raw.snapshot(chunk(15, vec![(n, Box::new(position(pos, 5.0)))]));
    raw.step(&[m]).as_ref().unwrap();
    assert_eq!(
        drain(&blog),
        vec![Ev::Removed {
            entity: p,
            tick: 14,
            id,
            why: SinkRemoval::Rerouted
        }]
    );
    let a = drain(&alog);
    assert!(
        matches!(
            a[..],
            [Ev::Value {
                tick: 15,
                owned: true,
                ..
            }]
        ),
        "{a:?}"
    );
}

#[test]
fn a_proxy_client_code_despawns_is_despawned_for_its_sink() {
    let mut s = Session::new(1);
    let (sink, log, _) = recorder(named(&["Position"], None));
    s.clients[0].core.add_sink(sink).unwrap();
    s.connect_all();
    let e = s.spawn();
    set_x(&mut s, e, 1.0);
    s.step();
    let p = s.proxy(0, e).unwrap();
    drain(&log);
    s.clients[0].world.despawn(p).unwrap();
    s.step();
    let removed = drain(&log);
    assert!(
        matches!(
            removed[..],
            [Ev::Removed { entity, why: SinkRemoval::Despawned, .. }] if entity == p
        ),
        "{removed:?}"
    );
}

#[test]
fn the_first_sink_that_accepts_wins_and_sinks_are_capped() {
    let mut s = Session::new(1);
    let (first, flog, _) = recorder(named(&["Position"], None));
    let (second, slog, _) = recorder(named(&["Position"], None));
    s.clients[0].core.add_sink(first).unwrap();
    s.clients[0].core.add_sink(second).unwrap();
    s.connect_all();
    let e = s.spawn();
    set_x(&mut s, e, 1.0);
    s.step();
    assert_eq!(drain(&flog).len(), 1);
    assert!(drain(&slog).is_empty());
    // At most 255 sinks on one client.
    let mut raw_client = Session::new(1);
    let core = &mut raw_client.clients[0].core;
    for i in 0..255 {
        let (sink, _, _) = recorder(named(&["Position"], None));
        let id = core.add_sink(sink).unwrap();
        assert_eq!(usize::from(id.index()), i);
    }
    let (sink, _, _) = recorder(named(&["Position"], None));
    assert!(matches!(
        core.add_sink(sink),
        Err(ReplicationError::SinksClosed)
    ));
}

#[test]
fn a_sink_despawn_before_an_event_state_cannot_fail_the_receive() {
    let mut raw = RawServer::ready_with(|core| {
        core.add_sink(Box::new(Despawner)).unwrap();
    });
    let (pos, label) = (raw.cid::<Position>(), raw.cid::<Label>());
    let n = net(0, 0);
    // The sink despawns the proxy on its `Spawn`; an untracked `EventState` follows.
    let (spawned, state) = (
        raw.events(spawn(11, n, position(pos, 1.0))),
        raw.events(event_state(12, n, label, Some(&Label(4)))),
    );
    raw.step(&[spawned, state]).as_ref().unwrap();
    assert!(raw.conn().is_some(), "still connected");
    let r = raw.step(&[]).as_ref().unwrap().clone();
    assert_eq!(r.despawned, 1);
    assert!(raw.proxy(n).is_none());
}

/// REPL-24: an unchanged owned entity reaches its owner's sink every tick, as an empty delta
/// entry; the other client gets no entry for it.
#[test]
fn owned_entities_are_in_every_snapshot() {
    let mut s = Session::new(2);
    let (sink, log, _) = recorder(named(&["Position"], None));
    s.clients[0].core.add_sink(sink).unwrap();
    let (other_sink, other_log, _) = recorder(named(&["Position"], None));
    s.clients[1].core.add_sink(other_sink).unwrap();
    s.connect_all();
    let e = s.spawn();
    set_x(&mut s, e, 4.0);
    s.own(e, 0);
    s.run(30);
    s.check_complete().unwrap();
    drain(&log);
    drain(&other_log);
    for _ in 0..20 {
        s.step();
        let got = drain(&log);
        assert!(
            matches!(
                got.as_slice(),
                [Ev::Value { tick, v: Some(4), changed: false, owned: true, .. }] if *tick == s.tick
            ),
            "{got:?}"
        );
        assert!(drain(&other_log).is_empty());
        let other = s.clients[1].last.as_ref().unwrap();
        assert_eq!(other.deltas + other.full_states, 0, "{other:?}");
    }
    s.check_complete().unwrap();
}

/// REPL-24: past the owned cap of 8 a tick, a client's unchanged owned entities take turns, so
/// each reaches its sink every couple of ticks.
#[test]
fn owned_entities_beyond_the_cap_take_turns() {
    let mut s = Session::new(1);
    let (sink, log, _) = recorder(named(&["Position"], None));
    s.clients[0].core.add_sink(sink).unwrap();
    s.connect_all();
    let owned: Vec<Entity> = (0..12)
        .map(|k| {
            let e = s.spawn();
            set_x(&mut s, e, k as f32);
            s.own(e, 0);
            e
        })
        .collect();
    s.run(40);
    s.check_complete().unwrap();
    drain(&log);
    let mut seen = std::collections::BTreeMap::new();
    for _ in 0..6 {
        s.step();
        let got = drain(&log);
        assert_eq!(got.len(), 8, "{got:?}");
        assert!(s.last_send.owned_resends_deferred >= 4, "{:?}", s.last_send);
        for ev in got {
            if let Ev::Value { entity, .. } = ev {
                *seen.entry(entity.to_bits()).or_insert(0) += 1;
            }
        }
    }
    // 48 entries over 12 entities: each one at least twice.
    assert_eq!(seen.len(), owned.len());
    assert!(seen.values().all(|&n| n >= 2), "{seen:?}");
}
