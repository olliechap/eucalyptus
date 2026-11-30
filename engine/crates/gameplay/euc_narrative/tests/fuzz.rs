//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_asset_db::AssetId;
use euc_memory::CountingAllocator;
use std::sync::Arc;

use euc_math::{DVec3, WorldPos};
use euc_narrative::challenge::{
    start_challenge, ActiveChallenge, Challenge, ChallengeRecords, ChallengeResult, ChallengeRun,
    ChallengeSource, Ghost,
};
use euc_narrative::net::{NetJournal, ReplicatedJournal};
use euc_narrative::quest::{MissionJournal, QuestEvent, QuestGraph, QuestKey, QuestSource};
use euc_transport::{BitReader, BitWriter, NetCodec};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const HEIST: &str = include_str!("data/heist.mquest");
const MISSION: AssetId = AssetId(0x51);

fn heist() -> QuestGraph {
    QuestSource::from_ron(HEIST).unwrap().cook(MISSION).unwrap()
}

/// A mission with only a start and a success.
fn tiny() -> QuestGraph {
    QuestSource::from_ron(
        "(version: 1, title: 1, objectives: [], nodes: [(id: 1, kind: Start), (id: 2, kind: \
         Succeed)], edges: [(1, 2)])",
    )
    .unwrap()
    .cook(AssetId(0x52))
    .unwrap()
}

/// Ghosts and challenge results seal their body with a trailing blake3: magic, a `u16` version,
/// the body, then its hash.
fn reseal_trailing(bytes: &mut [u8]) {
    if bytes.len() >= 6 + 32 {
        let end = bytes.len() - 32;
        let hash = blake3::hash(&bytes[6..end]);
        bytes[end..].copy_from_slice(hash.as_bytes());
    }
}

/// Cooked missions hash their body into bytes 6..38.
fn reseal_mission(bytes: &mut [u8]) {
    if bytes.len() >= 38 {
        let hash = blake3::hash(&bytes[38..]);
        bytes[6..38].copy_from_slice(hash.as_bytes());
    }
}

/// The recorded slalom ghost, and the same header with no frames.
fn ghosts() -> Vec<Vec<u8>> {
    let golden = include_bytes!("golden/slalom.mcgh").to_vec();
    // Magic, version, then the 50-byte body header whose last four bytes are the frame count.
    let mut empty = golden[..6 + 50].to_vec();
    empty[6 + 46..6 + 50].copy_from_slice(&0u32.to_le_bytes());
    empty.extend([0; 32]);
    reseal_trailing(&mut empty);
    let empty = Ghost::from_bytes(&empty).unwrap().to_bytes();
    vec![golden, empty]
}

fn results() -> Vec<Vec<u8>> {
    let v2 = ChallengeResult::from_bytes(include_bytes!("golden/time_trial.mchr")).unwrap();
    let v1 = include_bytes!("golden/time_trial_v1.mchr").to_vec();
    vec![v2.to_bytes(), v1]
}

fn records() -> Vec<Vec<u8>> {
    let mut one = ChallengeRecords::new();
    one.offer(ChallengeResult::from_bytes(include_bytes!("golden/time_trial.mchr")).unwrap());
    vec![ChallengeRecords::new().to_bytes(), one.to_bytes()]
}

/// A slalom with a time limit, a leash and a pickup, for runs saved part way (NARR-17).
const SLALOM: &str = "(version: 2, name: \"fuzz.slalom\", title: 1, order: Sequential, laps: 1, \
    gates: [(position: (-15.0, 0.0, -40.0), shape: Plane(yaw_deg: 0.0, half_width_m: 12.0, \
    half_height_m: 4.0), bonus_s: 1.0), (position: (15.0, 0.0, -80.0), shape: Plane(yaw_deg: \
    0.0, half_width_m: 12.0, half_height_m: 4.0), points: 2), (position: (0.0, 0.0, -120.0), \
    shape: Cylinder(radius_m: 6.0, half_height_m: 4.0))], countdown_s: 0.5, time_limit_s: \
    Some(9.0), leash: Some((distance_m: 90.0, grace_s: 0.5)), win: Finish, scoring: Points, \
    pickups: [(position: (0.0, 0.0, -60.0), radius_m: 5.0, half_height_m: 4.0, points: 3, \
    bonus_s: 0.5)])";

fn slalom() -> Arc<Challenge> {
    Arc::new(ChallengeSource::from_ron(SLALOM).unwrap().cook().unwrap())
}

fn racer_at(slot: u16, frame: u64) -> WorldPos {
    let z = 2.0 - (20.0 + f64::from(slot) * 3.0) * (frame as f64 / 60.0);
    WorldPos(DVec3::new(
        15.0 * (z * 0.0785).cos() + f64::from(slot),
        0.0,
        z,
    ))
}

/// The slalom's run saved fresh, part way (slot 0 recording, slot 2 racing a ghost, slot 1 out)
/// and after the end, with the active challenge around the part-way run.
fn runs(challenge: &Arc<Challenge>) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let mut solo = ChallengeRun::new(challenge.clone(), 1, 0, 60).unwrap();
    solo.record_ghost(0).unwrap();
    for f in 0..90 {
        solo.tick(&[racer_at(0, f)]).unwrap();
    }
    let ghost = Arc::new(solo.ghost(0).unwrap());
    let mut run = ChallengeRun::new(challenge.clone(), 3, 0, 60).unwrap();
    run.record_ghost(0).unwrap();
    run.race_ghost(2, ghost).unwrap();
    let mut out = vec![run.to_save_bytes()];
    let positions = |f| [racer_at(0, f), racer_at(1, f), racer_at(2, f)];
    for f in 0..120 {
        if f == 70 {
            run.retire(1);
        }
        run.tick(&positions(f)).unwrap();
    }
    out.push(run.to_save_bytes());
    let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    start_challenge(&mut world, run.clone());
    let active = vec![world.resource::<ActiveChallenge>().unwrap().to_save_bytes()];
    run.end();
    out.push(run.to_save_bytes());
    (out, active)
}

fn missions() -> Vec<Vec<u8>> {
    vec![tiny().to_bytes(), heist().to_bytes()]
}

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

/// What a player does in the heist: the events a loaded journal is driven with next.
fn heist_events() -> Vec<QuestEvent> {
    vec![
        QuestEvent::Start,
        QuestEvent::Overlap(key("vault_door")),
        QuestEvent::Item {
            item: key("coin"),
            count: 3,
        },
        QuestEvent::Chose {
            choice: 7,
            option: 1,
        },
        QuestEvent::Overlap(key("exit")),
    ]
}

/// The heist journal fresh, started, at its checkpoint, and finished.
fn journals(graph: &QuestGraph) -> Vec<Vec<u8>> {
    let mut j = MissionJournal::new(graph, 0x5eed);
    let mut out = vec![j.to_save_bytes()];
    let mut effects = Vec::new();
    for (i, event) in heist_events().into_iter().enumerate() {
        j.apply_event(graph, event, &mut effects).unwrap();
        if i == 0 || i == 2 || i == 4 {
            out.push(j.to_save_bytes());
        }
    }
    out
}

fn net_bytes(net: &NetJournal) -> Vec<u8> {
    let mut buf = vec![0u8; NetJournal::MAX_BITS.div_ceil(8) as usize];
    let mut w = BitWriter::new(&mut buf);
    net.encode(&mut w).unwrap();
    let n = w.finish();
    buf.truncate(n);
    buf
}

fn net_decode(bytes: &[u8]) -> Result<NetJournal, euc_transport::BitError> {
    NetJournal::decode(&mut BitReader::new(bytes))
}

fn net_journals(graph: &QuestGraph) -> Vec<Vec<u8>> {
    let mut j = MissionJournal::new(graph, 0x5eed);
    let mut out = vec![net_bytes(&NetJournal::capture(&j).unwrap())];
    let mut effects = Vec::new();
    for event in heist_events().into_iter().take(3) {
        j.apply_event(graph, event, &mut effects).unwrap();
    }
    out.push(net_bytes(&NetJournal::capture(&j).unwrap()));
    out
}

#[test]
fn fuzz_decoders() {
    let graph = heist();
    let (ghosts, results, records, missions) = (ghosts(), results(), records(), missions());
    let (journals, nets) = (journals(&graph), net_journals(&graph));
    let challenge = slalom();
    let (saved_runs, actives) = runs(&challenge);
    for seed in &saved_runs {
        assert!(ChallengeRun::from_save_bytes(challenge.clone(), seed).is_ok());
    }
    for seed in &actives {
        assert!(ActiveChallenge::from_save_bytes(challenge.clone(), seed).is_ok());
    }
    let (run_challenge, active_challenge) = (challenge.clone(), challenge);
    for seed in &ghosts {
        assert!(Ghost::from_bytes(seed).is_ok());
    }
    for seed in &results {
        assert!(ChallengeResult::from_bytes(seed).is_ok());
    }
    for seed in &records {
        assert!(ChallengeRecords::from_bytes(seed).is_ok());
    }
    for seed in &missions {
        assert!(QuestGraph::from_bytes(seed).is_ok());
    }
    for seed in &journals {
        assert!(MissionJournal::from_save_bytes(&graph, seed).is_ok());
    }
    for seed in &nets {
        assert!(net_decode(seed).is_ok());
    }
    let journal_graph = graph.clone();
    let net_graph = graph;
    Fuzzer::new(Some(PROBE))
        .target(
            Target::new("narrative_ghost", ghosts, |bytes| {
                round_trip(bytes, Ghost::from_bytes, Ghost::to_bytes);
                if let Ok(ghost) = Ghost::from_bytes(bytes) {
                    for frame in [0, 1, 100, u64::MAX] {
                        let _ = ghost.position(frame);
                    }
                }
            })
            .fixup(|b| reseal_trailing(b)),
        )
        .target(
            Target::new("narrative_challenge_result", results, |bytes| {
                round_trip(
                    bytes,
                    ChallengeResult::from_bytes,
                    ChallengeResult::to_bytes,
                );
                if let Ok(result) = ChallengeResult::from_bytes(bytes) {
                    let _ = result.subject_result().map(|r| r.finish_time());
                    let _ = result.beats(&result);
                }
            })
            .fixup(|b| reseal_trailing(b)),
        )
        // Records hold results and ghosts whole, each sealed by its own hash; mutations reach
        // the record framing, and the targets above reach the blobs.
        .target(Target::new(
            "narrative_challenge_records",
            records,
            |bytes| {
                round_trip(
                    bytes,
                    ChallengeRecords::from_bytes,
                    ChallengeRecords::to_bytes,
                );
                let _ = ChallengeRecords::from_bytes_version(bytes, 1);
            },
        ))
        .target(
            Target::new("narrative_mission", missions, |bytes| {
                round_trip(bytes, QuestGraph::from_bytes, QuestGraph::to_bytes);
                // A loaded mission is played next.
                if let Ok(graph) = QuestGraph::from_bytes(bytes) {
                    let _ = graph.nodes().count();
                    let mut j = MissionJournal::new(&graph, 1);
                    let mut effects = Vec::new();
                    for event in heist_events() {
                        let _ = j.apply_event(&graph, event, &mut effects);
                    }
                }
            })
            .fixup(|b| reseal_mission(b)),
        )
        .target(Target::new(
            "narrative_journal_save",
            journals,
            move |bytes| {
                let graph = &journal_graph;
                let _ = MissionJournal::saved_mission(bytes);
                round_trip(
                    bytes,
                    |b| MissionJournal::from_save_bytes(graph, b).map(|load| load.journal),
                    MissionJournal::to_save_bytes,
                );
                // A loaded journal is played on.
                if let Ok(load) = MissionJournal::from_save_bytes(graph, bytes) {
                    let mut j = load.journal;
                    let mut effects = Vec::new();
                    for event in heist_events() {
                        let _ = j.apply_event(graph, event, &mut effects);
                    }
                }
            },
        ))
        .target(
            Target::new("narrative_challenge_run", saved_runs, move |bytes| {
                let challenge = &run_challenge;
                let _ = ChallengeRun::saved_course(bytes);
                round_trip(
                    bytes,
                    |b| ChallengeRun::from_save_bytes(challenge.clone(), b),
                    ChallengeRun::to_save_bytes,
                );
                // A loaded run is played on.
                if let Ok(mut run) = ChallengeRun::from_save_bytes(challenge.clone(), bytes) {
                    let n = run.racer_count();
                    for f in 0..20 {
                        let positions: Vec<WorldPos> = (0..n).map(|s| racer_at(s, f)).collect();
                        let _ = run.tick(&positions);
                    }
                    run.end();
                    let _ = run.result().map(|r| r.to_bytes());
                    let _ = run.ghost(0);
                }
            })
            .fixup(|b| reseal_trailing(b)),
        )
        // The active challenge holds a run whole, sealed by its own hash; mutations reach the
        // framing and the game's positions, and the target above reaches the run.
        .target(
            Target::new("narrative_active_challenge", actives, move |bytes| {
                let challenge = &active_challenge;
                let _ = ActiveChallenge::saved_course(bytes);
                round_trip(
                    bytes,
                    |b| ActiveChallenge::from_save_bytes(challenge.clone(), b),
                    ActiveChallenge::to_save_bytes,
                );
            })
            .fixup(|b| reseal_trailing(b)),
        )
        .target(Target::new("narrative_net_journal", nets, move |bytes| {
            round_trip(bytes, net_decode, net_bytes);
            if let Ok(net) = net_decode(bytes) {
                let _ = ReplicatedJournal::resolve(&net, &net_graph);
            }
        }))
        .run_or_panic();
}
