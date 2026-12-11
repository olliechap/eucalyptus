//! Snapshot digests (REPL-47): a client's digest of a sampled `SnapshotMsg` equals the server's,
//! under loss, and a single wrong value shows at its tick alone.

mod common;

use std::collections::BTreeMap;

use common::*;
use euc_ecs::Entity;
use euc_replication::{DigestSampler, Owner, SnapshotDigest};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

fn lossy(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 30.0,
            jitter: JitterModel::Normal { sigma_ms: 5.0 },
            loss: LossModel::Random { p: 0.05 },
            reorder_p: 0.02,
            ..LinkModel::default()
        },
        seed,
    )
}

/// Spawns, moves, adds and removes components and moves owners, seeded.
fn churn(s: &mut Session, rng: &mut Rng, live: &mut Vec<Entity>) {
    if live.len() < 24 && rng.chance(40) {
        let e = s.spawn();
        let x = rng.unit() * 400.0;
        s.server.world.insert(e, Position { x, y: -x }).unwrap();
        live.push(e);
    }
    for _ in 0..4 {
        let Some(&e) = live.get(rng.below(live.len().max(1) as u64) as usize) else {
            break;
        };
        let clients = s.clients.len() as u64;
        let owner = rng.below(clients + 1) as usize;
        let conn = (owner < s.clients.len())
            .then(|| s.server_conn(owner))
            .flatten();
        let v = rng.next_u64();
        let w = &mut s.server.world;
        match rng.below(8) {
            0..=2 => w
                .insert(
                    e,
                    Position {
                        x: rng.unit() * 400.0,
                        y: rng.unit() * 400.0,
                    },
                )
                .unwrap(),
            3 => w
                .insert(
                    e,
                    Ammo {
                        rounds: (v % 1000) as u16,
                    },
                )
                .unwrap(),
            4 => w.remove::<Ammo>(e).unwrap(),
            5 => w.insert(e, Pose { lean: rng.unit() }).unwrap(),
            6 => w.remove::<Pose>(e).unwrap(),
            _ => match conn {
                Some(conn) => w.insert(e, Owner(conn)).unwrap(),
                None => w.remove::<Owner>(e).unwrap(),
            },
        }
    }
}

fn sample(s: &mut Session, every_ticks: u64) {
    let sampler = Some(DigestSampler { every_ticks });
    s.server.core.set_digest_sampler(sampler);
    for c in &mut s.clients {
        c.core.set_digest_sampler(sampler);
    }
}

/// The server's digests to client `i`, by (tick, piece). Two with one key would fail here,
/// never collapse to the last (#1041 review C4).
fn sent(s: &Session, i: usize) -> BTreeMap<(u64, u64), SnapshotDigest> {
    let conn = s.server_conn(i).unwrap();
    let mut out = BTreeMap::new();
    for d in s.server.core.snapshot_digests(conn) {
        let before = out.insert((d.tick, d.piece), *d);
        assert!(
            before.is_none(),
            "client {i}: two digests for tick {} piece {}",
            d.tick,
            d.piece
        );
    }
    out
}

/// A digest is compared by (tick, piece, connection) alone, so that key must name one message:
/// with hundreds of moving entities a tick is sent as several pieces, and neither ring holds two
/// digests with one key (#1041 review C4).
#[test]
fn each_tick_and_piece_names_one_digest_per_connection() {
    let mut s = Session::new(2);
    s.connect_all();
    let mut rng = Rng(17);
    let mut live = Vec::new();
    for _ in 0..400 {
        let e = s.spawn();
        live.push(e);
    }
    sample(&mut s, 1);
    for _ in 0..180 {
        for &e in &live {
            let x = rng.unit() * 400.0;
            let y = rng.unit() * 400.0;
            s.server.world.insert(e, Position { x, y }).unwrap();
        }
        s.step();
    }
    let mut multi = 0;
    for i in 0..2 {
        let server = sent(&s, i);
        assert!(server.len() > 100, "client {i}: {} digests", server.len());
        let mut per_tick = BTreeMap::<u64, usize>::new();
        for (tick, _) in server.keys() {
            *per_tick.entry(*tick).or_default() += 1;
        }
        multi += per_tick.values().filter(|&&n| n > 1).count();
        let mut seen = BTreeMap::new();
        for d in s.clients[i].core.snapshot_digests() {
            assert!(
                seen.insert((d.tick, d.piece), d.digest).is_none(),
                "client {i} holds two digests for tick {} piece {}",
                d.tick,
                d.piece
            );
        }
    }
    assert!(multi > 0, "no tick was sent as more than one piece");
}

#[test]
fn every_client_digest_equals_the_servers_under_loss() {
    let mut s = Session::with(2, |i| Some(lossy(40 + i as u64)), |_| {});
    s.connect_all();
    sample(&mut s, 3);
    let mut rng = Rng(9);
    let mut live = Vec::new();
    let mut compared = [0usize; 2];
    for step in 0..600 {
        churn(&mut s, &mut rng, &mut live);
        s.step();
        // The rings hold 256: compare as the run goes, every 60 ticks.
        if step % 60 == 59 {
            for (i, seen) in compared.iter_mut().enumerate() {
                let server = sent(&s, i);
                for d in s.clients[i].core.snapshot_digests() {
                    let Some(want) = server.get(&(d.tick, d.piece)) else {
                        // Older than the server's ring.
                        continue;
                    };
                    assert_eq!(
                        (d.digest, d.entities),
                        (want.digest, want.entities),
                        "client {i}, tick {} piece {}",
                        d.tick,
                        d.piece
                    );
                    *seen += 1;
                }
            }
        }
    }
    s.run(60);
    s.check_complete().unwrap();
    for (i, seen) in compared.iter().enumerate() {
        assert!(*seen > 100, "client {i}: {seen} digests compared");
    }
}

#[test]
fn one_wrong_value_changes_only_its_ticks_digest() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 1.0, y: 2.0 })
        .unwrap();
    sample(&mut s, 1);
    let mut rng = Rng(3);
    let mut flipped = None;
    for step in 0..120 {
        let x = rng.unit() * 100.0;
        s.server.world.insert(e, Position { x, y: 2.0 }).unwrap();
        if step == 60 {
            flipped = Some(s.tick + 1);
            euc_replication::faults::set_digest_flip_tick(flipped);
        }
        s.step();
    }
    euc_replication::faults::set_digest_flip_tick(None);
    let flipped = flipped.unwrap();
    let server = sent(&s, 0);
    let mut differ = Vec::new();
    let mut same = 0;
    for d in s.clients[0].core.snapshot_digests() {
        if d.entities == 0 {
            continue;
        }
        let want = server[&(d.tick, d.piece)];
        if want.digest == d.digest {
            same += 1;
        } else {
            differ.push(d.tick);
        }
    }
    assert_eq!(differ, vec![flipped]);
    assert!(same > 100, "{same}");
}

#[test]
fn a_fixed_snapshots_digest_is_pinned() {
    let mut s = Session::new(1);
    s.connect_all();
    let e = s.spawn();
    s.server
        .world
        .insert(e, Position { x: 1.5, y: -2.25 })
        .unwrap();
    s.server.world.insert(e, Pose { lean: 0.5 }).unwrap();
    sample(&mut s, 1);
    s.run(30);
    let server = sent(&s, 0);
    let client: Vec<_> = s.clients[0]
        .core
        .snapshot_digests()
        .filter(|d| d.entities == 1)
        .copied()
        .collect();
    assert!(!client.is_empty());
    for d in &client {
        assert_eq!(server[&(d.tick, d.piece)].digest, d.digest);
    }
    // The entity holds still, so every sampled snapshot that carries it hashes the same.
    assert_eq!(
        client.last().unwrap().digest,
        GOLDEN,
        "{:#x}",
        client.last().unwrap().digest
    );
}

/// FNV-1a 64 of the fixture entity: changes only when the digest's input or hash changes.
const GOLDEN: u64 = 0x9e73_581f_b37a_0ffb;
