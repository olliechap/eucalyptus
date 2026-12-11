//! Owner-exact values end to end (REPL-25): an `owner_exact` component reaches its entity's
//! owner bit for bit and every other client quantised, through loss and an owner change.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use common::*;
use euc_ecs::{Component, Entity, World};
use euc_reflect::Reflect;
use euc_replication::{
    Owner, RegisteredComponent, Replicated, ReplicationSink, SinkRemoval, SinkValue,
};
use euc_transport::{
    BitReader, BitWriter, JitterModel, LinkModel, LossModel, NetCodec, NetConditioner,
};

/// A predicted-style value: two quantised floats (a step of about 0.01) and a lossless one.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
pub struct Aim {
    #[net(range = -512.0..=512.0, precision = 0.01)]
    pub x: f32,
    #[net(range = -1.0..=1.0, bits = 10)]
    pub y: f32,
    pub step: u32,
}
impl Component for Aim {}

/// The same value without `owner_exact`, to show the key is what turns it on.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
pub struct Plain {
    #[net(range = -512.0..=512.0, precision = 0.01)]
    pub x: f32,
}
impl Component for Plain {}

/// The value at server tick `t`: never on the codec's grid.
fn aim_at(t: u64) -> Aim {
    let f = t as f32;
    Aim {
        x: 1.0 / 3.0 + f * 0.012_345_6,
        y: (f * 0.37).sin() * 0.9 + 0.000_123,
        step: t as u32,
    }
}

/// `value` after the quantised codec, as a client that does not own it gets it.
fn wire<T: NetCodec>(value: &T) -> T {
    let mut buf = [0u8; 64];
    let mut w = BitWriter::new(&mut buf);
    value.encode(&mut w).unwrap();
    let used = w.finish();
    T::decode(&mut BitReader::new(&buf[..used])).unwrap()
}

fn bits(a: &Aim) -> (u32, u32, u32) {
    (a.x.to_bits(), a.y.to_bits(), a.step)
}

/// One value a client's sink got.
#[derive(Clone, Copy, Debug)]
struct Got {
    tick: u64,
    exact: bool,
    owned: bool,
    value: Aim,
    /// The bits and bytes of its encoding, as the client history holds them.
    encoding: (u32, [u8; 16]),
}

type Log = Arc<Mutex<Vec<Got>>>;

struct Recorder(Log);

impl ReplicationSink for Recorder {
    fn accepts(&self, component: &RegisteredComponent, _owned: bool) -> bool {
        component.name.ends_with("::Aim")
    }

    fn receive(&mut self, _: &mut World, _: Entity, tick: u64, value: SinkValue<'_>) {
        let Some(aim) = value.downcast_ref::<Aim>() else {
            return;
        };
        let (n, bytes) = value.encoding();
        let mut copy = [0u8; 16];
        copy[..bytes.len()].copy_from_slice(bytes);
        self.0.lock().unwrap().push(Got {
            tick,
            exact: value.exact(),
            owned: value.owned(),
            value: *aim,
            encoding: (n, copy),
        });
    }

    fn remove(
        &mut self,
        _: &mut World,
        _: Entity,
        _: u64,
        _: euc_replication::ComponentNetId,
        _: SinkRemoval,
    ) {
    }
}

fn session(lossy: bool) -> (Session, [Log; 2]) {
    let mut b = builder();
    b.register::<Aim>().unwrap();
    b.register::<Plain>().unwrap();
    let conditioner = move |i: usize| {
        lossy.then(|| {
            NetConditioner::symmetric(
                LinkModel {
                    latency_ms: 30.0,
                    jitter: JitterModel::Normal { sigma_ms: 6.0 },
                    loss: LossModel::Random { p: 0.15 },
                    reorder_p: 0.05,
                    ..LinkModel::default()
                },
                70 + i as u64,
            )
        })
    };
    let mut s = Session::with_builder(2, conditioner, &b);
    let logs = [Log::default(), Log::default()];
    for (i, log) in logs.iter().enumerate() {
        s.clients[i]
            .core
            .add_sink(Box::new(Recorder(Arc::clone(log))))
            .unwrap();
    }
    (s, logs)
}

/// The quantised codec's encoding of `value`, as `(bits, bytes)`.
fn quantised_encoding(value: &Aim) -> (u32, [u8; 16]) {
    let mut buf = [0u8; 16];
    let mut w = BitWriter::new(&mut buf);
    value.encode(&mut w).unwrap();
    let n = w.bits_written() as u32;
    w.finish();
    (n, buf)
}

/// Runs a moving `Aim` owned by client 0, then by client 1 from the change on, and checks every
/// value each client got: exact ones only to the server's owner at their tick, equal bit for
/// bit to the server's; every other one quantised, its encoding the quantised codec's bytes.
fn owner_change(lossy: bool) {
    let (mut s, logs) = session(lossy);
    s.connect_all();
    let pawn = s.spawn();
    let mut sent: BTreeMap<u64, Aim> = BTreeMap::new();
    let put = |s: &mut Session, sent: &mut BTreeMap<u64, Aim>| {
        let v = aim_at(s.tick + 1);
        sent.insert(s.tick + 1, v);
        s.server.world.insert(pawn, v).unwrap();
        s.server.world.insert(pawn, Plain { x: v.x }).unwrap();
    };
    put(&mut s, &mut sent);
    s.own(pawn, 0);
    let first = s.tick + 1;
    for _ in 0..90 {
        put(&mut s, &mut sent);
        s.step();
    }
    // The change: client 1 owns it from the next send on.
    let change = s.tick + 1;
    s.own(pawn, 1);
    for _ in 0..90 {
        put(&mut s, &mut sent);
        s.step();
    }
    // Hold still so both settle on the last value.
    let last = *sent.values().next_back().unwrap();
    s.run(if lossy { 90 } else { 10 });

    let owner_at = |t: u64| if t < change { 0 } else { 1 };
    for (i, log) in logs.iter().enumerate() {
        let log = log.lock().unwrap();
        assert!(!log.is_empty(), "client {i} got nothing");
        let mut exact = [0u32; 2];
        for g in log.iter() {
            let server = sent
                .range(..=g.tick)
                .next_back()
                .map(|(_, v)| *v)
                .unwrap_or_else(|| panic!("client {i}: no value sent by tick {}", g.tick));
            if g.exact {
                assert!(g.tick >= first, "client {i}: exact before it was owned");
                assert_eq!(
                    owner_at(g.tick),
                    i,
                    "client {i} at tick {}: an exact value to a client that does not own it",
                    g.tick
                );
                assert_eq!(
                    bits(&g.value),
                    bits(&server),
                    "client {i} at tick {}",
                    g.tick
                );
                exact[usize::from(g.tick >= change)] += 1;
            } else {
                // The quantised codec bit for bit: its value and its encoding's bytes.
                assert_eq!(
                    bits(&g.value),
                    bits(&wire(&server)),
                    "client {i} at tick {}",
                    g.tick
                );
                assert_eq!(
                    g.encoding,
                    quantised_encoding(&server),
                    "client {i} at tick {}",
                    g.tick
                );
                assert_ne!(bits(&g.value), bits(&server), "never on the grid");
            }
            // A value marked exact is never one the client was told it does not own.
            assert!(!g.exact || g.owned || g.tick >= change, "client {i}: {g:?}");
        }
        // Each owner got exact values while it owned the entity, and only then.
        match i {
            0 => assert!(exact[0] > 0 && exact[1] == 0, "client 0: {exact:?}"),
            _ => assert!(exact[0] == 0 && exact[1] > 0, "client 1: {exact:?}"),
        }
    }
    // Settled: the owner holds the server's value bit for bit, the other client its grid point.
    let at = |i: usize| logs[i].lock().unwrap().last().copied().unwrap();
    assert!(
        at(1).exact && bits(&at(1).value) == bits(&last),
        "{:?}",
        at(1)
    );
    assert!(
        !at(0).exact && bits(&at(0).value) == bits(&wire(&last)),
        "{:?}",
        at(0)
    );
    // Without the key the owner gets the grid too.
    let p0 = s.proxy(0, pawn).unwrap();
    let p1 = s.proxy(1, pawn).unwrap();
    for (w, p) in [(&s.clients[0].world, p0), (&s.clients[1].world, p1)] {
        let plain = *w.get::<Plain>(p).unwrap();
        assert_eq!(plain, wire(&Plain { x: last.x }));
    }
    assert!(
        s.clients[1].world.get::<Owner>(p1).is_some(),
        "client 1 owns it"
    );
}

#[test]
fn the_owner_gets_exact_values_and_everyone_else_the_grid() {
    owner_change(false);
}

#[test]
fn exact_values_survive_loss_and_an_owner_change() {
    owner_change(true);
}

#[test]
fn the_registry_reads_owner_exact() {
    let mut b = builder();
    b.register::<Aim>().unwrap();
    b.register::<Plain>().unwrap();
    let (_, registry) = world_with(&b);
    let aim = registry
        .components()
        .find(|c| c.name.ends_with("::Aim"))
        .unwrap();
    let plain = registry
        .components()
        .find(|c| c.name.ends_with("::Plain"))
        .unwrap();
    assert!(aim.desc.owner_exact && aim.owner_exact());
    assert!(!plain.desc.owner_exact && !plain.owner_exact());
    // Two exact floats of 32 bits where the grid takes 17 and 10.
    assert_eq!(Aim::MAX_EXACT_BITS, Aim::MAX_BITS + (32 - 17) + (32 - 10));
    let schema = registry.export_schema();
    let entry = schema["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"].as_str().unwrap().ends_with("::Aim"))
        .unwrap()
        .clone();
    assert_eq!(entry["owner_exact"], serde_json::Value::Bool(true));
    assert_eq!(entry["max_exact_bits"], Aim::MAX_EXACT_BITS);
    // The key enters the schema hash: the same type without it hashes otherwise.
    let mut other = builder();
    other.register::<Plain>().unwrap();
    let (_, without) = world_with(&other);
    assert_ne!(registry.schema_hash(), without.schema_hash());
}
