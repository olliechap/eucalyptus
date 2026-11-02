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
    (world, client, spot, mood)
}

fn msg(write: impl FnOnce(&mut BitWriter<'_>)) -> Vec<u8> {
    let mut buf = vec![0u8; 256];
    let mut w = BitWriter::new(&mut buf);
    write(&mut w);
    let n = w.finish();
    buf.truncate(n);
    buf
}

/// Valid messages to mutate: a `Spawn`, an `EventState` each way, a `Despawn` and a chunk.
fn seeds(spot: ComponentNetId, mood: ComponentNetId) -> Vec<Vec<u8>> {
    assert!(mood < spot);
    let net = |i| u64::from(NetEntity::new(i, 0).unwrap().to_bits());
    vec![
        msg(|w| {
            w.write_bits(2, 8).unwrap();
            w.write_bits(5, 64).unwrap();
            w.write_bits(net(9), 32).unwrap();
            w.write_bits(0, 16).unwrap();
            w.write_bool(true).unwrap();
            w.write_bits(7, 64).unwrap();
            w.write_bits(8, 64).unwrap();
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
        msg(|w| {
            w.write_bits(1, 8).unwrap();
            w.write_bits(6, 64).unwrap();
            w.write_varuint(2).unwrap();
            w.write_bits(net(0), 32).unwrap();
            w.write_varuint(1).unwrap();
            w.write_varuint(u64::from(spot.index())).unwrap();
            Spot { x: -2.0, tag: 1 }.encode(w).unwrap();
            w.write_bits(net(1), 32).unwrap();
            w.write_varuint(0).unwrap();
        }),
    ]
}

/// Feeds `bytes` to both decoders, and applies what validates.
fn feed(world: &mut World, client: &mut ReplicationClient, bytes: &[u8]) {
    let mut report = ApplyReport::default();
    if client.validate_event(bytes).is_ok() {
        client.apply_event(world, bytes, &mut report).unwrap();
    }
    if client.validate_chunk(bytes).is_ok() {
        client.apply_chunk(world, bytes, &mut report).unwrap();
    }
}

#[test]
fn the_seeds_are_valid() {
    let (mut world, mut client, spot, mood) = setup();
    for (i, m) in seeds(spot, mood).iter().enumerate() {
        let event = client.validate_event(m);
        let chunk = client.validate_chunk(m);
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
            client.apply_chunk(&mut world, &m, &mut report).unwrap();
        }
    }
    assert_eq!(report.spawned, 1);
    assert_eq!(report.despawned, 1);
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
    let chunk = msg(|w| {
        w.write_bits(1, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_varuint(u64::MAX >> 1).unwrap();
    });
    assert!(matches!(
        client.validate_chunk(&chunk),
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
    let (_world, client, spot, mood) = setup();
    let net = |i: u32, g: u16| u64::from(NetEntity::new(i, g).unwrap().to_bits());
    let spawn = |index: u64, class: u64, extra: bool| {
        msg(|w| {
            w.write_bits(2, 8).unwrap();
            w.write_bits(1, 64).unwrap();
            w.write_bits(index, 32).unwrap();
            w.write_bits(class, 16).unwrap();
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
        "a chunk on `events`"
    );
    assert!(refused(&[9]), "a reserved kind");
    // An event-stream component in a chunk.
    let chunk = msg(|w| {
        w.write_bits(1, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_varuint(1).unwrap();
        w.write_bits(net(0, 0), 32).unwrap();
        w.write_varuint(1).unwrap();
        w.write_varuint(u64::from(mood.index())).unwrap();
        Mood::Calm.encode(w).unwrap();
    });
    assert!(client.validate_chunk(&chunk).is_err());
    // Entities out of order.
    let chunk = msg(|w| {
        w.write_bits(1, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_varuint(2).unwrap();
        w.write_bits(net(1, 0), 32).unwrap();
        w.write_varuint(0).unwrap();
        w.write_bits(net(0, 0), 32).unwrap();
        w.write_varuint(0).unwrap();
    });
    assert!(client.validate_chunk(&chunk).is_err());
    let _ = spot;
}
