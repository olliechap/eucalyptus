//! REPL-12: a server that splits its sends and its relevancy pass over a job pool sends every
//! client the same messages, in the same order, as one that does not.

mod common;

use std::sync::Arc;

use common::*;
use euc_ecs::Entity;
use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_replication::{NetOrigin, NetTeam, RelevancyMode, SendReport, ViewPoint};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

/// Three bands of eight.
const CLIENTS: usize = 24;
const ENTITIES: u64 = 240;

/// The messages a client received in each step: channel and payload.
type Received = Vec<Vec<(u8, Vec<u8>)>>;

/// What every client received, and every send's report.
struct Ran {
    received: Vec<Received>,
    sends: Vec<SendReport>,
}

fn lossy(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 30.0,
            jitter: JitterModel::Normal { sigma_ms: 5.0 },
            loss: LossModel::Random { p: 0.05 },
            ..LinkModel::default()
        },
        seed,
    )
}

/// A busy session on lossy links: moving views, entities that move, change, come, go and change
/// owner, teams, a budget that holds most of it back, and a client that joins late.
fn ran(workers: Option<usize>) -> Ran {
    let mut s = Session::with(CLIENTS, |i| Some(lossy(i as u64)), |_| {});
    let core = &mut s.server.core;
    core.set_relevancy_mode(RelevancyMode::Spatial);
    core.set_budget_kbps(6, 12);
    core.set_jobs(workers.map(|n| Arc::new(JobSystem::new(n))));
    s.record = true;
    let mut rng = Rng(71);
    let mut entities: Vec<Entity> = (0..ENTITIES).map(|_| placed(&mut s, &mut rng)).collect();
    let mut sends = Vec::new();
    for t in 0..400u32 {
        if t == 200 {
            s.add_client_with(Some(lossy(99)), &builder());
        }
        for i in 0..s.clients.len() {
            let Some(conn) = s.server_conn(i) else {
                continue;
            };
            let x = 40.0 * i as f64 + f64::from(t);
            s.server.core.set_view(
                conn,
                Some(ViewPoint {
                    position: WorldPos(DVec3::new(x, 0.0, 0.0)),
                    direction: Vec3::new(1.0, 0.0, 0.0),
                }),
            );
            s.server
                .core
                .set_team(conn, Some(NetTeam((i % 2) as u16 + 1)));
        }
        for _ in 0..120 {
            let e = entities[rng.below(entities.len() as u64) as usize];
            let at = Position {
                x: rng.unit() * 100.0,
                y: rng.unit() * 100.0,
            };
            s.server.world.insert(e, at).unwrap();
        }
        for _ in 0..4 {
            let k = rng.below(entities.len() as u64) as usize;
            let gone = std::mem::replace(&mut entities[k], placed(&mut s, &mut rng));
            s.server.world.despawn(gone).unwrap();
            s.spawned.retain(|e| *e != gone);
        }
        let e = entities[rng.below(entities.len() as u64) as usize];
        let owner = rng.below(CLIENTS as u64) as usize;
        if s.server_conn(owner).is_some() {
            s.own(e, owner);
        }
        s.step();
        sends.push(s.last_send.clone());
    }
    Ran {
        received: s.clients.into_iter().map(|c| c.received).collect(),
        sends,
    }
}

/// A replicated entity somewhere on the line the views move along.
fn placed(s: &mut Session, rng: &mut Rng) -> Entity {
    let e = s.spawn();
    let x = f64::from(rng.unit()) * 1400.0;
    let world = &mut s.server.world;
    world
        .insert(e, NetOrigin(WorldPos(DVec3::new(x, 0.0, 0.0))))
        .unwrap();
    world.insert(e, Position { x: 0.0, y: 0.0 }).unwrap();
    e
}

#[test]
fn every_client_gets_the_same_messages_however_many_jobs_send_them() {
    let alone = ran(None);
    let total = |r: &Ran, f: fn(&SendReport) -> u32| r.sends.iter().map(|s| u64::from(f(s))).sum();
    let (deferred, hits): (u64, u64) = (
        total(&alone, |s| s.budget_deferred),
        total(&alone, |s| s.cache_hits),
    );
    assert!(deferred > 0 && hits > 0, "{deferred} {hits}");
    for workers in [0, 1, 3] {
        let shared = ran(Some(workers));
        for (i, (a, b)) in alone.received.iter().zip(&shared.received).enumerate() {
            assert!(a.iter().any(|step| !step.is_empty()), "client {i}");
            assert!(a == b, "client {i} with {workers} workers");
        }
        for (t, (a, b)) in alone.sends.iter().zip(&shared.sends).enumerate() {
            let mut a = a.clone();
            a.cache_hits = b.cache_hits;
            assert_eq!(&a, b, "send {t} with {workers} workers");
        }
        // Fewer shared encodes show that the clients really were split.
        let split: u64 = total(&shared, |s| s.cache_hits);
        assert_eq!(split < hits, workers > 0, "{split} of {hits}, {workers}");
    }
}
