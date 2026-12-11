//! The client's decoders on hostile bytes: nothing panics, counts never allocate, and a
//! refused message applies nothing.

use std::sync::Arc;

use euc_ecs::{Component, World, WorldDesc};
use euc_reflect::Reflect;
use euc_transport::{BitWriter, ChannelLayout, NetCodec};

use super::*;
use crate::{replication_channels, NetClassDesc, Replicated};

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = snapshot)]
pub struct Spot {
    #[net(range = -64.0..=64.0, precision = 0.01)]
    pub x: f32,
    pub tag: u8,
}
impl Component for Spot {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event)]
pub enum Mood {
    Calm,
    Angry(#[net(range = 0..=9)] u8),
}
impl Component for Mood {}

fn setup() -> (World, ReplicationClient, ComponentNetId, ComponentNetId) {
    let mut world = World::new(WorldDesc::default());
    let mut b = ReplicationRegistry::builder();
    b.register::<Spot>().unwrap();
    b.register::<Mood>().unwrap();
    b.register_class(NetClassDesc::new("pawn", 10.0)).unwrap();
    let registry = Arc::new(b.finish(&mut world).unwrap());
    let layout = replication_channels(ChannelLayout::builder())
        .build()
        .unwrap();
    let channels = ReplicationChannels::from_layout(&layout).unwrap();
    let spot = registry.net_id::<Spot>().unwrap();
    let mood = registry.net_id::<Mood>().unwrap();
    let mut client = ReplicationClient::new(registry, channels);
    client.hello_ok = true;
    for i in 0..4 {
        let e = world.spawn();
        client.map.insert(NetEntity::new(i, 0).unwrap(), e, 0);
    }
    // A baseline at tick 5 for entity 1, for the delta seed.
    let base = Spot { x: 3.0, tag: 2 };
    let bytes = msg(|w| base.encode(w).unwrap());
    let bits = body_bits(|w| base.encode(w).unwrap());
    client
        .history
        .insert_parts(NetEntity::new(1, 0).unwrap(), 5, &[(spot, bits, &bytes)]);
    (world, client, spot, mood)
}

/// The bits `write` writes.
fn body_bits(write: impl FnOnce(&mut BitWriter<'_>)) -> u32 {
    let mut buf = vec![0u8; 256];
    let mut w = BitWriter::new(&mut buf);
    write(&mut w);
    w.bits_written() as u32
}

/// A `SnapshotMsg` at `tick`: groups of `(offset, [(index, body writer)])`. A full body (offset
/// 0) gets its exact flag (REPL-25), unset, before what the writer writes.
type BodyFn<'a> = Box<dyn Fn(&mut BitWriter<'_>) + 'a>;

/// `body` as the wire carries it at `offset`: a full one after its exact flag, unset.
fn on_wire(offset: u64, body: &BodyFn<'_>, w: &mut BitWriter<'_>) {
    if offset == 0 {
        w.write_bool(false).unwrap();
    }
    body(w);
}
fn snapshot(tick: u64, groups: Vec<(u64, Vec<(u32, BodyFn<'_>)>)>) -> Vec<u8> {
    msg(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_varuint(0).unwrap();
        w.write_varuint(groups.len() as u64).unwrap();
        for (offset, entities) in &groups {
            w.write_varuint(*offset).unwrap();
            w.write_varuint(entities.len() as u64).unwrap();
            let mut prev: Option<u32> = None;
            for (index, body) in entities {
                w.write_varuint(u64::from(prev.map_or(*index, |p| index - p - 1)))
                    .unwrap();
                w.write_bits(0, 10).unwrap();
                w.write_varuint(u64::from(body_bits(|w| on_wire(*offset, body, w))))
                    .unwrap();
                on_wire(*offset, body, w);
                prev = Some(*index);
            }
        }
        w.write_varuint(0).unwrap();
    })
}

/// A `SnapshotMsg` at `tick` of one entity, `index` against `tick − offset`, whose `len` is
/// the body's bits plus `wrong`. When `wrong` is positive, that many zero bits follow the body.
fn snapshot_len(tick: u64, offset: u64, index: u32, body: BodyFn<'_>, wrong: i64) -> Vec<u8> {
    msg(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_varuint(0).unwrap();
        w.write_varuint(1).unwrap();
        w.write_varuint(offset).unwrap();
        w.write_varuint(1).unwrap();
        w.write_varuint(u64::from(index)).unwrap();
        w.write_bits(0, 10).unwrap();
        let len = i64::from(body_bits(|w| on_wire(offset, &body, w))) + wrong;
        w.write_varuint(len as u64).unwrap();
        on_wire(offset, &body, w);
        for _ in 0..wrong.max(0) {
            w.write_bool(false).unwrap();
        }
        w.write_varuint(0).unwrap();
    })
}

fn msg(write: impl FnOnce(&mut BitWriter<'_>)) -> Vec<u8> {
    let mut buf = vec![0u8; 256];
    let mut w = BitWriter::new(&mut buf);
    write(&mut w);
    let n = w.finish();
    buf.truncate(n);
    buf
}

/// Valid messages to mutate: an `Ownership`, a `Spawn`, an `EventState` each way, a `Despawn` and a
/// `SnapshotMsg` with a delta and full states.
fn seeds(spot: ComponentNetId, mood: ComponentNetId) -> Vec<Vec<u8>> {
    assert!(mood < spot);
    let net = |i| u64::from(NetEntity::new(i, 0).unwrap().to_bits());
    vec![
        // `Ownership`: entity 2, owned from tick 9.
        msg(|w| {
            w.write_bits(7, 8).unwrap();
            w.write_bits(6, 64).unwrap();
            w.write_bits(net(2), 32).unwrap();
            w.write_bool(true).unwrap();
            w.write_bits(9, 64).unwrap();
        }),
        msg(|w| {
            w.write_bits(2, 8).unwrap();
            w.write_bits(5, 64).unwrap();
            w.write_bits(net(9), 32).unwrap();
            w.write_bits(0, 16).unwrap();
            w.write_bool(true).unwrap();
            w.write_bits(7, 64).unwrap();
            w.write_bits(8, 64).unwrap();
            // Owned by this client.
            w.write_bool(true).unwrap();
            // Ids are in name order: `Mood` before `Spot`.
            w.write_varuint(2).unwrap();
            w.write_varuint(u64::from(mood.index())).unwrap();
            Mood::Angry(4).encode(w).unwrap();
            w.write_varuint(u64::from(spot.index())).unwrap();
            Spot { x: 1.5, tag: 3 }.encode(w).unwrap();
        }),
        msg(|w| {
            w.write_bits(4, 8).unwrap();
            w.write_bits(5, 64).unwrap();
            w.write_bits(net(1), 32).unwrap();
            w.write_varuint(u64::from(mood.index())).unwrap();
            w.write_bool(true).unwrap();
            Mood::Calm.encode(w).unwrap();
        }),
        msg(|w| {
            w.write_bits(4, 8).unwrap();
            w.write_bits(5, 64).unwrap();
            w.write_bits(net(2), 32).unwrap();
            w.write_varuint(u64::from(spot.index())).unwrap();
            w.write_bool(false).unwrap();
        }),
        msg(|w| {
            w.write_bits(3, 8).unwrap();
            w.write_bits(5, 64).unwrap();
            w.write_bits(net(3), 32).unwrap();
        }),
        snapshot(
            6,
            vec![
                (
                    1,
                    vec![(
                        1,
                        Box::new(move |w: &mut BitWriter<'_>| {
                            w.write_bool(true).unwrap();
                            w.write_bool(true).unwrap();
                            Spot { x: 3.5, tag: 2 }
                                .encode_delta(&Spot { x: 3.0, tag: 2 }, w)
                                .unwrap();
                            w.write_bool(false).unwrap();
                        }) as BodyFn<'_>,
                    )],
                ),
                (
                    0,
                    vec![
                        (
                            0,
                            Box::new(move |w: &mut BitWriter<'_>| {
                                w.write_varuint(1).unwrap();
                                w.write_varuint(u64::from(spot.index())).unwrap();
                                Spot { x: -2.0, tag: 1 }.encode(w).unwrap();
                            }) as BodyFn<'_>,
                        ),
                        (
                            2,
                            Box::new(|w: &mut BitWriter<'_>| {
                                w.write_varuint(0).unwrap();
                            }),
                        ),
                    ],
                ),
            ],
        ),
    ]
}

/// Feeds `bytes` to both decoders, and applies what validates.
fn feed(world: &mut World, client: &mut ReplicationClient, bytes: &[u8]) {
    let mut report = ApplyReport::default();
    if client.validate_event(bytes).is_ok() {
        client.apply_event(world, bytes, &mut report).unwrap();
    }
    if let Ok((tick, staged)) = client.decode(bytes) {
        let mut nacks = Vec::new();
        client
            .apply_snapshot(world, tick, &staged, &mut nacks, &mut report)
            .unwrap();
        assert!(nacks.len() <= MAX_NACK);
    }
}

#[test]
fn the_seeds_are_valid() {
    let (mut world, mut client, spot, mood) = setup();
    for (i, m) in seeds(spot, mood).iter().enumerate() {
        let event = client.validate_event(m);
        let chunk = client.decode(m).map(|_| ());
        assert!(
            event.is_ok() != chunk.is_ok(),
            "seed {i}: {event:?} {chunk:?}"
        );
    }
    let mut report = ApplyReport::default();
    for m in seeds(spot, mood) {
        if client.validate_event(&m).is_ok() {
            client.apply_event(&mut world, &m, &mut report).unwrap();
        } else {
            let (tick, staged) = client.decode(&m).unwrap();
            client
                .apply_snapshot(&mut world, tick, &staged, &mut Vec::new(), &mut report)
                .unwrap();
        }
    }
    assert_eq!(report.spawned, 1);
    assert_eq!(report.despawned, 1);
    assert_eq!((report.deltas, report.full_states), (1, 2));
    assert!(report.updated >= 2);
}

#[test]
fn client_decoders_never_panic() {
    let (mut world, mut client, spot, mood) = setup();
    let seeds = seeds(spot, mood);
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for round in 0..40_000 {
        let bytes: Vec<u8> = if round % 2 == 0 {
            let len = (next() % 80) as usize;
            (0..len).map(|_| next() as u8).collect()
        } else {
            let mut m = seeds[(next() % seeds.len() as u64) as usize].clone();
            for _ in 0..=(next() % 3) {
                if m.is_empty() {
                    break;
                }
                let at = (next() % m.len() as u64) as usize;
                m[at] ^= 1 << (next() % 8);
            }
            if next() % 4 == 0 {
                m.truncate((next() % (m.len() as u64 + 1)) as usize);
            }
            m
        };
        feed(&mut world, &mut client, &bytes);
    }
}

#[test]
fn huge_counts_are_refused_without_allocating() {
    let (_world, client, spot, _) = setup();
    let groups = msg(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_varuint(0).unwrap();
        w.write_varuint(u64::MAX >> 1).unwrap();
    });
    assert!(matches!(
        client.decode(&groups),
        Err(ReplicationError::Protocol { .. })
    ));
    let components = snapshot(
        1,
        vec![(
            0,
            vec![(
                0,
                Box::new(|w: &mut BitWriter<'_>| w.write_varuint(1 << 40).unwrap()) as BodyFn<'_>,
            )],
        )],
    );
    assert!(matches!(
        client.decode(&components),
        Err(ReplicationError::Protocol { .. })
    ));
    let spawn = msg(|w| {
        w.write_bits(2, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_bits(u64::from(NetEntity::new(9, 0).unwrap().to_bits()), 32)
            .unwrap();
        w.write_bits(0, 16).unwrap();
        w.write_bool(false).unwrap();
        w.write_varuint(1 << 40).unwrap();
        w.write_varuint(u64::from(spot.index())).unwrap();
    });
    assert!(matches!(
        client.validate_event(&spawn),
        Err(ReplicationError::Protocol { .. })
    ));
}

#[test]
fn hostile_events_are_protocol_errors() {
    let (_world, client, _spot, mood) = setup();
    let net = |i: u32, g: u16| u64::from(NetEntity::new(i, g).unwrap().to_bits());
    let spawn = |index: u64, class: u64, extra: bool| {
        msg(|w| {
            w.write_bits(2, 8).unwrap();
            w.write_bits(1, 64).unwrap();
            w.write_bits(index, 32).unwrap();
            w.write_bits(class, 16).unwrap();
            w.write_bool(false).unwrap();
            w.write_bool(false).unwrap();
            w.write_varuint(0).unwrap();
            if extra {
                w.write_bits(0xff, 8).unwrap();
            }
        })
    };
    let refused = |m: &[u8]| {
        matches!(
            client.validate_event(m),
            Err(ReplicationError::Protocol { .. })
        )
    };
    assert!(client.validate_event(&spawn(net(9, 0), 0, false)).is_ok());
    assert!(refused(&spawn(net(1 << 21, 0), 0, false)), "index at 2^21");
    assert!(refused(&spawn(net(1, 0), 0, false)), "a mapped entity");
    assert!(refused(&spawn(net(9, 0), 1, false)), "an unknown class");
    assert!(refused(&spawn(net(9, 0), 0, true)), "bytes after the end");
    let mut padded = spawn(net(9, 0), 0, false);
    *padded.last_mut().unwrap() |= 0x80;
    assert!(refused(&padded), "a set padding bit");
    let event_state = |entity: u64, id: u16| {
        msg(|w| {
            w.write_bits(4, 8).unwrap();
            w.write_bits(1, 64).unwrap();
            w.write_bits(entity, 32).unwrap();
            w.write_varuint(u64::from(id)).unwrap();
            w.write_bool(false).unwrap();
        })
    };
    assert!(client
        .validate_event(&event_state(net(1, 0), mood.index()))
        .is_ok());
    assert!(
        refused(&event_state(net(7, 0), mood.index())),
        "an unmapped entity"
    );
    assert!(refused(&event_state(net(1, 0), 9)), "an unknown component");
    assert!(refused(&[0, 1, 0]), "a second `Hello`");
    assert!(
        refused(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        "a retired chunk on `events`"
    );
    assert!(refused(&[9]), "a reserved kind");
    let ownership = |tick: u64, at_tick: u64, extra: bool| {
        msg(|w| {
            w.write_bits(7, 8).unwrap();
            w.write_bits(tick, 64).unwrap();
            w.write_bits(net(1, 0), 32).unwrap();
            w.write_bool(true).unwrap();
            w.write_bits(at_tick, 64).unwrap();
            if extra {
                w.write_bits(0xff, 8).unwrap();
            }
        })
    };
    assert!(client.validate_event(&ownership(5, 5, false)).is_ok());
    assert!(
        refused(&ownership(5, 4, false)),
        "effective before its tick"
    );
    assert!(refused(&ownership(5, 9, true)), "bytes after the end");
    let short = ownership(5, 9, false);
    assert!(
        client.validate_event(&short[..short.len() - 1]).is_err(),
        "cut short"
    );
    let mut padded = ownership(5, 9, false);
    *padded.last_mut().unwrap() |= 0x80;
    assert!(refused(&padded), "a set padding bit");
}

#[test]
fn ownership_for_an_unknown_entity_is_counted() {
    let (mut world, mut client, _spot, _mood) = setup();
    let unknown = msg(|w| {
        w.write_bits(7, 8).unwrap();
        w.write_bits(5, 64).unwrap();
        w.write_bits(u64::from(NetEntity::new(9, 0).unwrap().to_bits()), 32)
            .unwrap();
        w.write_bool(true).unwrap();
        w.write_bits(6, 64).unwrap();
    });
    // Validation leaves it to apply: the entity may have gone between send and receipt.
    client.validate_event(&unknown).unwrap();
    let mut report = ApplyReport::default();
    client
        .apply_event(&mut world, &unknown, &mut report)
        .unwrap();
    assert_eq!((report.dropped_unknown, report.ownership), (1, 0));
    assert!(client.ownership.is_empty() && client.owner_due.is_empty());
}

#[test]
fn hostile_snapshots_are_refused_whole() {
    let (_world, client, spot, mood) = setup();
    let refused = |m: &[u8]| client.decode(m).is_err();
    let full = |id: u16| -> BodyFn<'static> {
        Box::new(move |w: &mut BitWriter<'_>| {
            w.write_varuint(1).unwrap();
            w.write_varuint(u64::from(id)).unwrap();
            if id == 0 {
                Mood::Calm.encode(w).unwrap();
            } else {
                Spot { x: 0.0, tag: 0 }.encode(w).unwrap();
            }
        })
    };
    assert!(mood.index() == 0 && spot.index() == 1);
    assert!(!refused(&snapshot(3, vec![(0, vec![(0, full(1))])])));
    assert!(
        refused(&snapshot(3, vec![(0, vec![(0, full(0))])])),
        "an event-stream component"
    );
    let delta = || -> BodyFn<'static> {
        Box::new(|w: &mut BitWriter<'_>| {
            w.write_bool(false).unwrap();
            w.write_bool(false).unwrap();
        })
    };
    assert!(!refused(&snapshot(6, vec![(1, vec![(1, delta())])])));
    assert!(
        refused(&snapshot(
            6,
            vec![(1, vec![(1, delta())]), (0, vec![(1, full(1))])]
        )),
        "an entity listed twice"
    );
    assert!(
        refused(&snapshot(
            6,
            vec![(0, vec![(0, full(1))]), (0, vec![(1, full(1))])]
        )),
        "groups that repeat an offset"
    );
    assert!(
        refused(&snapshot(
            3,
            vec![(0, vec![(0, full(1))]), (1, vec![(1, full(1))])]
        )),
        "groups out of order"
    );
    assert!(
        refused(&snapshot(50, vec![(40, vec![(1, full(1))])])),
        "a baseline outside the ring"
    );
    assert!(
        refused(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        "a retired chunk"
    );
    // Bytes after the end.
    let mut trailing = snapshot(3, vec![(0, vec![(0, full(1))])]);
    trailing.push(0);
    assert!(refused(&trailing), "bytes after the end");
    // A body must fill its `len` exactly, a full state's and a delta's, baseline held or not.
    let held = || -> BodyFn<'static> {
        Box::new(|w: &mut BitWriter<'_>| {
            w.write_bool(true).unwrap();
            w.write_bool(true).unwrap();
            Spot { x: 4.0, tag: 2 }
                .encode_delta(&Spot { x: 3.0, tag: 2 }, w)
                .unwrap();
            w.write_bool(false).unwrap();
        })
    };
    assert!(!refused(&snapshot_len(3, 0, 0, full(1), 0)));
    assert!(!refused(&snapshot_len(6, 1, 1, held(), 0)));
    for wrong in [-1, 1, 8] {
        assert!(
            refused(&snapshot_len(3, 0, 0, full(1), wrong)),
            "a full state {wrong} bits off its len"
        );
        assert!(
            refused(&snapshot_len(6, 1, 1, held(), wrong)),
            "a delta {wrong} bits off its len"
        );
    }
    // A delta adding a component its baseline holds.
    let add_held = snapshot(
        6,
        vec![(
            1,
            vec![(
                1,
                Box::new(move |w: &mut BitWriter<'_>| {
                    w.write_bool(false).unwrap();
                    w.write_bool(true).unwrap();
                    w.write_varuint(1).unwrap();
                    w.write_varuint(u64::from(spot.index())).unwrap();
                    Spot { x: 0.0, tag: 0 }.encode(w).unwrap();
                }) as BodyFn<'_>,
            )],
        )],
    );
    assert!(refused(&add_held), "an addition the baseline holds");
}

/// A full state of one `Spot`.
fn spot_body(spot: ComponentNetId, x: f32) -> BodyFn<'static> {
    Box::new(move |w: &mut BitWriter<'_>| {
        w.write_varuint(1).unwrap();
        w.write_varuint(u64::from(spot.index())).unwrap();
        Spot { x, tag: 1 }.encode(w).unwrap();
    })
}

#[test]
fn an_entity_keeps_only_the_ring() {
    let (mut world, mut client, spot, _) = setup();
    let ring = usize::from(client.ring_ticks);
    for tick in 1..=200u64 {
        let m = snapshot(
            tick,
            vec![(0, vec![(0, spot_body(spot, tick as f32 * 0.25))])],
        );
        feed(&mut world, &mut client, &m);
        let zero = NetEntity::new(0, 0).unwrap();
        let held = client.history.len(zero);
        assert!(held <= ring, "{held} states at tick {tick}");
        assert_eq!(client.history.newest_tick(zero), Some(tick));
    }
}

/// REPL-04 and REPL-08: a snapshot's tick is the server's and can be any `u64`. One at
/// `u64::MAX`, with a nack recorded just before it and the prune after it, applies without an
/// overflow, which would panic a debug client.
#[test]
fn a_snapshot_at_the_last_tick_does_not_overflow() {
    let (mut world, mut client, spot, _) = setup();
    let gap = client.nack_gap();
    let (zero, two, three) = (
        NetEntity::new(0, 0).unwrap(),
        NetEntity::new(2, 0).unwrap(),
        NetEntity::new(3, 0).unwrap(),
    );
    // Entity 2 was nacked one tick ago, entity 3 long ago.
    client.nacked.insert(two, u64::MAX - 1);
    client.nacked.insert(three, u64::MAX - 2 * gap);
    let delta = || -> BodyFn<'static> {
        Box::new(|w: &mut BitWriter<'_>| {
            w.write_bool(false).unwrap();
            w.write_bool(false).unwrap();
        })
    };
    // Entity 0's full state; deltas for 2 and 3 against a tick the client never had.
    let m = snapshot(
        u64::MAX,
        vec![
            (1, vec![(2, delta()), (3, delta())]),
            (0, vec![(0, spot_body(spot, 1.0))]),
        ],
    );
    let (tick, staged) = client.decode(&m).unwrap();
    assert_eq!(tick, u64::MAX);
    let (mut nacks, mut report) = (Vec::new(), ApplyReport::default());
    client
        .apply_snapshot(&mut world, tick, &staged, &mut nacks, &mut report)
        .unwrap();
    assert_eq!(report.missing_baseline, 2);
    assert_eq!(nacks, [three], "entity 2's nack is still within its gap");
    assert!(!client.nack_due(two, u64::MAX));
    assert!(client.nack_due(three, u64::MAX));
    assert_eq!(client.history.newest_tick(zero), Some(u64::MAX));
    // Both nacks are inside the ring of the newest tick, so the prune keeps them.
    client.prune(&mut report);
    assert!(client.nacked.contains_key(&two) && client.nacked.contains_key(&three));
}

#[test]
fn at_most_1024_entities_are_buffered() {
    let (mut world, mut client, spot, _) = setup();
    let extra = 76;
    for index in 100..100 + MAX_BUFFERED as u32 + extra {
        let m = snapshot(10, vec![(0, vec![(index, spot_body(spot, 1.0))])]);
        feed(&mut world, &mut client, &m);
    }
    let mut report = ApplyReport::default();
    client.prune(&mut report);
    assert_eq!(report.buffer_dropped, extra);
    assert_eq!(client.buffered.len(), MAX_BUFFERED);
    let unmapped = client
        .history
        .entities()
        .filter(|n| !client.map.contains(*n))
        .count();
    assert_eq!(unmapped, MAX_BUFFERED);
}

/// Counts what it is handed, by tick.
struct Ticks(Arc<std::sync::Mutex<Vec<u64>>>);

impl ReplicationSink for Ticks {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        component.name.ends_with("::Spot")
    }

    fn receive(&mut self, _: &mut World, _: Entity, tick: u64, _: SinkValue<'_>) {
        self.0.lock().unwrap().push(tick);
    }

    fn remove(&mut self, _: &mut World, _: Entity, tick: u64, _: ComponentNetId, _: SinkRemoval) {
        self.0.lock().unwrap().push(tick);
    }
}

#[test]
fn a_sink_never_sees_an_older_tick() {
    // The guard under the per-entity state tick and the ordered `events`: the record alone
    // refuses a value or removal older than the last handed.
    let (mut world, mut client, spot, _mood) = setup();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    client.add_sink(Box::new(Ticks(Arc::clone(&seen)))).unwrap();
    let registry = Arc::clone(&client.registry);
    let c = registry.component(spot).unwrap();
    let net = NetEntity::new(0, 0).unwrap();
    let entity = client.map.entity(net).unwrap();
    let value = Spot { x: 1.0, tag: 1 };
    let bytes = msg(|w| value.encode(w).unwrap());
    let bits = body_bits(|w| value.encode(w).unwrap());
    let mut report = ApplyReport::default();
    for tick in [10, 9, 11] {
        client
            .deliver(
                &mut world,
                net,
                entity,
                tick,
                c,
                bits,
                &bytes,
                false,
                false,
                &mut report,
            )
            .unwrap();
    }
    client
        .remove_tracked(&mut world, net, entity, 10, c, &mut report)
        .unwrap();
    assert_eq!(*seen.lock().unwrap(), vec![10, 11]);
    assert_eq!((report.routed, report.dropped_stale), (2, 2));
    assert!(
        world.get::<Spot>(entity).is_some(),
        "the stale removal removed nothing"
    );
}

/// batch19-ruling-a A7: `seq` `u32::MAX` would overflow `next` in `take`, in order or ahead of
/// the ones before it, so it is refused and nothing is recorded.
#[test]
fn the_last_spawn_batch_seq_is_refused() {
    let join = JoinProgress {
        next: u32::MAX,
        ..JoinProgress::default()
    };
    assert!(join.check(u32::MAX, 1).is_err(), "in order");
    assert!(join.check(u32::MAX, 0).is_err(), "in order, as the last");
    assert_eq!(join.next, u32::MAX);

    // Arrived ahead, it would be counted up to once `next` reached it.
    let mut join = JoinProgress {
        next: u32::MAX - 2,
        ..JoinProgress::default()
    };
    assert!(join.check(u32::MAX, 1).is_err(), "ahead");
    join.check(u32::MAX - 2, 1).unwrap();
    join.take(u32::MAX - 2, 1);
    join.check(u32::MAX - 1, 0).unwrap();
    join.take(u32::MAX - 1, 0);
    assert!(
        join.done,
        "the join ends on the batch before the refused one"
    );
}

/// The REPL-08 done review's N1: a pending owner change that a later `Ownership` replaces
/// leaves the queue, so only the change that stands is due.
#[test]
fn a_replaced_owner_change_leaves_the_queue() {
    let (mut world, mut client, _, _) = setup();
    let net = NetEntity::new(2, 0).unwrap();
    let ownership = |tick: u64, owned: bool, at: u64| {
        msg(|w| {
            w.write_bits(u64::from(KIND_OWNERSHIP), 8).unwrap();
            w.write_bits(tick, 64).unwrap();
            w.write_bits(u64::from(net.to_bits()), 32).unwrap();
            w.write_bool(owned).unwrap();
            w.write_bits(at, 64).unwrap();
        })
    };
    let mut report = ApplyReport::default();
    for (tick, owned, at) in [(10, true, 30), (11, false, 40), (12, true, 50)] {
        let m = ownership(tick, owned, at);
        client.validate_event(&m).unwrap();
        client.apply_event(&mut world, &m, &mut report).unwrap();
    }
    assert_eq!(report.ownership, 3);
    assert_eq!(
        client.owner_due.iter().copied().collect::<Vec<_>>(),
        [(50, net)]
    );
}

/// REPL-23 review, point 1: a late `SnapshotMsg` whose delta names a baseline still inside its
/// own ring but older than the client's, and not the entity's newest, finds no baseline. It
/// takes the missing-baseline path and applies nothing. Only the newest message nacks (a late
/// one's entity comes again in newer ones), so this one asks for nothing; the same delta in the
/// newest message asks for full state.
#[test]
fn a_late_delta_against_a_baseline_older_than_the_ring_applies_nothing() {
    let (mut world, mut client, spot, _) = setup();
    let ring = u64::from(client.ring_ticks);
    let one = NetEntity::new(1, 0).unwrap();
    let full = |tick: u64, index: u32, x: f32| {
        snapshot(tick, vec![(0, vec![(index, spot_body(spot, x))])])
    };
    // Entity 1's states at 10 and 12, then the newest snapshot moves the ring past both.
    feed(&mut world, &mut client, &full(10, 1, 1.0));
    feed(&mut world, &mut client, &full(12, 1, 2.0));
    feed(&mut world, &mut client, &full(ring + 15, 0, 9.0));
    assert_eq!(client.history.newest_tick(one), Some(12));
    assert!(client.history.get(one, 10).is_none());
    let proxy = client.map.entity(one).unwrap();
    let before = world.get::<Spot>(proxy).cloned();
    assert!(before.as_ref().is_some_and(|s| (s.x - 2.0).abs() < 0.01));
    // A message from tick 9 + ring, late: a delta against tick 10, inside its own ring.
    let late = ring + 9;
    let m = snapshot(
        late,
        vec![(
            late - 10,
            vec![(
                1,
                Box::new(|w: &mut BitWriter<'_>| {
                    w.write_bool(false).unwrap();
                    w.write_bool(false).unwrap();
                }) as BodyFn<'_>,
            )],
        )],
    );
    let (tick, staged) = client.decode(&m).unwrap();
    assert_eq!(staged.entities.len(), 1);
    assert!(staged.entities[0].state.is_none(), "the body was skipped");
    let (mut nacks, mut report) = (Vec::new(), ApplyReport::default());
    client
        .apply_snapshot(&mut world, tick, &staged, &mut nacks, &mut report)
        .unwrap();
    assert_eq!(report.missing_baseline, 1);
    assert!(nacks.is_empty(), "a late message nacks nothing");
    assert_eq!(world.get::<Spot>(proxy).cloned(), before, "nothing applied");
    assert_eq!(client.history.newest_tick(one), Some(12));
    // The same delta in the newest message: no baseline, a nack for full state.
    let newest = ring + 16;
    let m = snapshot(
        newest,
        vec![(
            newest - 20,
            vec![(
                1,
                Box::new(|w: &mut BitWriter<'_>| {
                    w.write_bool(false).unwrap();
                    w.write_bool(false).unwrap();
                }) as BodyFn<'_>,
            )],
        )],
    );
    let (tick, staged) = client.decode(&m).unwrap();
    let (mut nacks, mut report) = (Vec::new(), ApplyReport::default());
    client
        .apply_snapshot(&mut world, tick, &staged, &mut nacks, &mut report)
        .unwrap();
    assert_eq!((report.missing_baseline, nacks), (1, vec![one]));
    assert_eq!(world.get::<Spot>(proxy).cloned(), before, "nothing applied");
}

/// REPL-23 review, N4: change events queued while a message applies are sent once it has
/// applied, and dropped when it failed.
#[test]
fn a_failed_message_drops_its_change_events() {
    let (mut world, mut client, spot, _) = setup();
    client.notify::<Spot>().unwrap();
    let apply = |world: &mut World, client: &mut ReplicationClient, tick: u64| {
        let m = snapshot(tick, vec![(0, vec![(2, spot_body(spot, tick as f32))])]);
        let (tick, staged) = client.decode(&m).unwrap();
        let (mut nacks, mut report) = (Vec::new(), ApplyReport::default());
        client
            .apply_snapshot(world, tick, &staged, &mut nacks, &mut report)
            .unwrap();
        assert_eq!(client.notices.len(), 1, "one change queued");
    };
    let sent = |world: &mut World| {
        world.run_schedule();
        world.read_events::<crate::NetReplicated<Spot>>().len()
    };
    apply(&mut world, &mut client, 20);
    client.end_message(&mut world, &Err::<(), _>(ReplicationError::NotifyClosed));
    assert!(client.notices.is_empty());
    assert_eq!(sent(&mut world), 0, "the failed message sent nothing");
    apply(&mut world, &mut client, 21);
    client.end_message(&mut world, &Ok(()));
    assert_eq!(sent(&mut world), 1);
}
