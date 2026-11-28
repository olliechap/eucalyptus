//! NARR-08: challenge results as versioned bytes, the best result per challenge, and those
//! records in gameplay's saves. Courses and runs are generated.

use std::sync::Arc;

use euc_ecs::{World, WorldDesc};
use euc_gameplay::{MemorySaveStorage, SaveKind, SaveParticipant, Saves};
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_narrative::challenge::{
    ChallengeId, ChallengeRecordSaves, ChallengeRecords, ChallengeResult, ChallengeRun,
    ChallengeSource, GateOrder, GateShape, GateSource, OutReason, RaceTime, RacerResult,
    ResultStatus, RunPhase, Scoring, WinCondition, CHALLENGE_RESULT_VERSION, CHALLENGE_VERSION,
    RECORDS_VERSION,
};
use euc_narrative::quest::QuestKey;
use euc_narrative::NarrativeError;
use euc_reflect::LocKey;

const HZ: u32 = 60;

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A time trial of `gates` gates every 50 m down −Z, two laps if `laps`.
fn trial(name: &str, gates: usize) -> ChallengeSource {
    ChallengeSource {
        version: CHALLENGE_VERSION,
        name: name.into(),
        title: LocKey(1),
        order: GateOrder::Sequential,
        laps: 1,
        gates: (1..=gates)
            .map(|i| GateSource {
                position: [0.0, 0.0, -50.0 * i as f64],
                shape: GateShape::Plane {
                    yaw_deg: 0.0,
                    pitch_deg: 0.0,
                    half_width_m: 6.0,
                    half_height_m: 3.0,
                },
                bonus_s: 0.0,
                next: Vec::new(),
                points: 0,
            })
            .collect(),
        grid: Vec::new(),
        countdown_s: 0.0,
        time_limit_s: Some(30.0),
        leash: None,
        win: WinCondition::Time { under_s: 10.0 },
        tiers: Vec::new(),
        rewards: Vec::new(),
        on_win: None,
        on_lose: None,
        scoring: Scoring::Time,
        pickups: Vec::new(),
    }
}

/// Runs `src` with racers at the given speeds (metres a tick); a speed of 0 retires the racer.
fn run_at(src: &ChallengeSource, speeds: &[f64]) -> ChallengeResult {
    let mut r =
        ChallengeRun::new(Arc::new(src.cook().unwrap()), speeds.len() as u16, 0, HZ).unwrap();
    for t in 0..10_000u64 {
        let positions: Vec<WorldPos> = speeds
            .iter()
            .map(|v| wp(0.0, -v * t as f64 + 1.0))
            .collect();
        r.tick(&positions).unwrap();
        if t == 2 {
            for (slot, v) in speeds.iter().enumerate() {
                if *v == 0.0 {
                    r.retire(slot as u16);
                }
            }
        }
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    r.result().unwrap()
}

fn sample() -> ChallengeResult {
    run_at(&trial("test.trial", 4), &[3.0, 2.5, 0.0, 0.05])
}

#[test]
fn a_result_round_trips() {
    let result = sample();
    assert_eq!(result.racers.len(), 4);
    assert!(matches!(
        result.racers[0].status,
        ResultStatus::Finished { place: 1, .. }
    ));
    assert!(matches!(
        result.racers[2].status,
        ResultStatus::Out {
            reason: OutReason::Retired,
            ..
        }
    ));
    assert!(matches!(
        result.racers[3].status,
        ResultStatus::Out {
            reason: OutReason::TimeLimit,
            ..
        }
    ));
    let bytes = result.to_bytes();
    assert_eq!(&bytes[..4], b"MCHR");
    assert_eq!(ChallengeResult::from_bytes(&bytes).unwrap(), result);
    // Serde carries it too, for tools and leaderboards that speak RON or JSON.
    let ron = euc_reflect::to_ron(&result).unwrap();
    let back: ChallengeResult = euc_reflect::from_ron(&ron).unwrap();
    assert_eq!(back, result);
}

fn golden_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/time_trial.mchr")
}

#[test]
fn the_result_golden() {
    let bytes = sample().to_bytes();
    // `EUC_BLESS=1` writes the golden after a deliberate format change; a person reviews it.
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::write(golden_path(), &bytes).unwrap();
    }
    let golden = std::fs::read(golden_path()).expect("tests/golden/time_trial.mchr");
    assert_eq!(
        bytes, golden,
        "the result bytes changed: bless deliberately"
    );
    let back = ChallengeResult::from_bytes(&golden).unwrap();
    assert_eq!(back.challenge, ChallengeId::from_name("test.trial"));
    assert_eq!(back.tick_hz, HZ);
    let time = back.subject_result().unwrap().finish_time().unwrap();
    // 201 m at 3 m a tick and 60 ticks a second.
    assert_eq!(time.as_millis(HZ), 1116);
}

#[test]
fn damaged_results_never_panic() {
    let bytes = sample().to_bytes();
    for len in 0..bytes.len() {
        assert!(ChallengeResult::from_bytes(&bytes[..len]).is_err());
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(ChallengeResult::from_bytes(&extra).is_err());
    let mut newer = bytes.clone();
    newer[4..6].copy_from_slice(&(CHALLENGE_RESULT_VERSION + 1).to_le_bytes());
    assert!(matches!(
        ChallengeResult::from_bytes(&newer),
        Err(NarrativeError::BadVersion(_))
    ));
    let mut rng = Rng::stream(8, StreamId::from_name("narr08.damage"));
    for _ in 0..10_000 {
        let mut damaged = bytes.clone();
        for _ in 0..1 + rng.range_u32(0..4) {
            let i = rng.range_u32(0..damaged.len() as u32) as usize;
            damaged[i] ^= 1 + rng.range_u32(0..255) as u8;
        }
        assert!(ChallengeResult::from_bytes(&damaged).is_err());
    }
    // Damage behind a recomputed hash is still caught by the checks of the body.
    let body = |b: &[u8]| b[6..b.len() - 32].to_vec();
    let rehash = |body: Vec<u8>| {
        let mut out = b"MCHR".to_vec();
        out.extend_from_slice(&CHALLENGE_RESULT_VERSION.to_le_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(blake3::hash(&body).as_bytes());
        out
    };
    assert_eq!(
        ChallengeResult::from_bytes(&rehash(body(&bytes))).unwrap(),
        sample()
    );
    for _ in 0..10_000 {
        let mut b = body(&bytes);
        let i = rng.range_u32(0..b.len() as u32) as usize;
        b[i] = rng.range_u32(0..256) as u8;
        // Either it reads as some result, which writes back to the same bytes, or it is
        // refused; it never panics.
        let bytes = rehash(b);
        if let Ok(r) = ChallengeResult::from_bytes(&bytes) {
            assert_eq!(r.to_bytes(), bytes);
        }
    }
    // A huge list count with no data behind it is refused before allocating.
    let mut b = body(&bytes);
    let laps_at = 8 + 32 + 4 + 2 + 1 + 1 + 2 + 2 + 1 + 4 + 8;
    b[laps_at..laps_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(ChallengeResult::from_bytes(&rehash(b)).is_err());
}

#[test]
fn records_keep_the_best() {
    let src = trial("test.trial", 2);
    let mut records = ChallengeRecords::new();
    let slow = run_at(&src, &[0.15]);
    let fast = run_at(&src, &[2.0]);
    let faster = run_at(&src, &[3.0]);
    let out = run_at(&src, &[0.0]);
    assert!(!slow.won && fast.won);
    assert!(records.offer(slow.clone()));
    assert!(records.offer(fast.clone()));
    assert!(!records.offer(slow.clone()));
    assert!(!records.offer(out.clone()));
    assert!(!records.offer(fast.clone()));
    assert!(records.offer(faster.clone()));
    let id = ChallengeId::from_name("test.trial");
    assert_eq!(records.best(id), Some(&faster));
    // A finish beats no finish when neither wins.
    assert!(slow.beats(&out) && !out.beats(&slow));
    // Times compare across tick rates exactly.
    let mut at_30 = fast.clone();
    at_30.tick_hz = 30;
    at_30.racers[0].status = ResultStatus::Finished {
        place: 1,
        time: RaceTime(fast.subject_result().unwrap().finish_time().unwrap().0 / 2 - 1),
    };
    assert!(at_30.beats(&fast));
    // Another cut of the course replaces the record; another challenge sits beside it.
    let mut recut = src.clone();
    recut.gates[1].position[2] -= 10.0;
    let recut = run_at(&recut, &[0.15]);
    assert_ne!(recut.course_hash, faster.course_hash);
    assert!(!recut.beats(&faster));
    assert!(records.offer(recut.clone()));
    assert_eq!(records.best(id), Some(&recut));
    assert!(records.offer(run_at(&trial("test.other", 1), &[1.0])));
    assert_eq!(records.len(), 2);
    let back = ChallengeRecords::from_bytes(&records.to_bytes()).unwrap();
    assert_eq!(back, records);
    let bytes = records.to_bytes();
    for len in 0..bytes.len() {
        assert!(ChallengeRecords::from_bytes(&bytes[..len]).is_err());
    }
}

#[test]
fn records_save_and_load_through_gameplay_saves() {
    let mut world = World::new(WorldDesc::default());
    let mut saves = Saves::new(MemorySaveStorage::new());
    saves.game_version = "test".into();
    saves.autosave_interval_secs = 0.0;
    saves.participants.push(Arc::new(ChallengeRecordSaves));
    world.insert_resource(saves);
    let mut records = ChallengeRecords::new();
    records.offer(sample());
    records.offer(run_at(&trial("test.other", 3), &[1.5, 1.0]));
    world.insert_resource(records.clone());
    Saves::save_now(&world, "slot", SaveKind::Manual).unwrap();
    world.insert_resource(ChallengeRecords::new());
    Saves::load_now(&mut world, "slot").unwrap();
    assert_eq!(world.resource::<ChallengeRecords>(), Some(&records));

    // No records save as nothing and load as none; damage and newer versions are refused.
    let p = ChallengeRecordSaves;
    let empty = World::new(WorldDesc::default());
    assert!(p.save(&empty).unwrap().is_empty());
    let mut w = World::new(WorldDesc::default());
    p.load(&mut w, 1, &[]).unwrap();
    assert!(w.resource::<ChallengeRecords>().unwrap().is_empty());
    assert!(p
        .load(&mut w, RECORDS_VERSION + 1, &records.to_bytes())
        .is_err());
    assert!(p.load(&mut w, 1, &[1, 0, 0, 0]).is_err());
}

#[test]
fn a_racer_result_reports_its_finish() {
    let r = RacerResult {
        slot: 0,
        status: ResultStatus::Out {
            reason: OutReason::Rule(QuestKey::from_name("wrecked")),
            at: RaceTime(5),
        },
        laps: Vec::new(),
        splits: Vec::new(),
        gates: Vec::new(),
        score: 0,
    };
    assert_eq!(r.finish_time(), None);
}

fn golden_v1() -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/time_trial_v1.mchr"),
    )
    .expect("tests/golden/time_trial_v1.mchr")
}

/// NARR-16: version 2 added the scoring, scores and routes; the bytes NARR-08 wrote still load,
/// as the same run with time scoring, no points and no route.
#[test]
fn a_version_1_result_still_loads() {
    let old = golden_v1();
    assert_eq!(u16::from_le_bytes([old[4], old[5]]), 1);
    let back = ChallengeResult::from_bytes(&old).unwrap();
    let mut now = sample();
    assert_eq!(now.scoring, Scoring::Time);
    for r in &mut now.racers {
        assert_eq!(r.gates.len(), r.splits.len());
        assert_eq!(r.score, 0);
        r.gates.clear();
    }
    assert_eq!(back, now);
    // Written again it is version 2, and reads back the same.
    let bytes = back.to_bytes();
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        CHALLENGE_RESULT_VERSION
    );
    assert_eq!(ChallengeResult::from_bytes(&bytes).unwrap(), back);
}

/// NARR-16: a records blob written at version 1 (results only, no ghosts) still loads.
#[test]
fn version_1_records_still_load() {
    let old = golden_v1();
    let mut blob = Vec::new();
    blob.extend_from_slice(&1u32.to_le_bytes());
    blob.extend_from_slice(&(old.len() as u32).to_le_bytes());
    blob.extend_from_slice(&old);
    let records = ChallengeRecords::from_bytes_version(&blob, 1).unwrap();
    let id = ChallengeId::from_name("test.trial");
    assert_eq!(
        records.best(id),
        Some(&ChallengeResult::from_bytes(&old).unwrap())
    );
    assert!(records.ghost(id).is_none());
    // Read as version 2 the same bytes lack the ghost length.
    assert!(ChallengeRecords::from_bytes(&blob).is_err());
    let mut world = World::new(WorldDesc::default());
    ChallengeRecordSaves.load(&mut world, 1, &blob).unwrap();
    assert_eq!(world.resource::<ChallengeRecords>(), Some(&records));
}

/// NARR-16: the course hash a version 1 course had under NARR-08 (in the version 1 golden) is
/// the hash it has now, read as version 1 or 2, so records made on it still compare.
#[test]
fn version_1_courses_keep_their_hash() {
    let old = golden_v1();
    let recorded = &old[6 + 8..6 + 40];
    let mut src = trial("test.trial", 4);
    for version in [1, CHALLENGE_VERSION] {
        src.version = version;
        assert_eq!(
            &src.cook().unwrap().course_hash()[..],
            recorded,
            "{version}"
        );
    }
}
