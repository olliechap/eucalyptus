//! NARR-16: ghosts recorded beside a challenge result, raced again as a slot, kept with the
//! best result in the records, and their bytes. Courses and paths are generated.

use std::sync::Arc;

use euc_ecs::{World, WorldDesc};
use euc_gameplay::{MemorySaveStorage, SaveKind, Saves};
use euc_math::det::soft;
use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_narrative::challenge::{
    add_challenge_system, start_challenge, ActiveChallenge, Challenge, ChallengeEvent,
    ChallengeRecordSaves, ChallengeRecords, ChallengeResult, ChallengeRun, ChallengeSource,
    GateOrder, GateShape, GateSource, Ghost, Racer, RunPhase, Scoring, WinCondition,
    CHALLENGE_VERSION, GHOST_STEPS_PER_M, GHOST_VERSION,
};
use euc_narrative::NarrativeError;
use euc_reflect::LocKey;

const HZ: u32 = 60;

fn wp(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// Gates every 40 m down −Z, swinging ±15 m in X, for a racer weaving through them.
fn slalom(name: &str, gates: usize) -> ChallengeSource {
    ChallengeSource {
        version: CHALLENGE_VERSION,
        name: name.into(),
        title: LocKey(9),
        order: GateOrder::Sequential,
        laps: 1,
        gates: (1..=gates)
            .map(|i| GateSource {
                position: [if i % 2 == 0 { 15.0 } else { -15.0 }, 0.0, -40.0 * i as f64],
                shape: GateShape::Plane {
                    yaw_deg: 0.0,
                    pitch_deg: 0.0,
                    half_width_m: 12.0,
                    half_height_m: 4.0,
                },
                bonus_s: 0.0,
                next: Vec::new(),
                points: 0,
            })
            .collect(),
        grid: Vec::new(),
        countdown_s: 1.0,
        time_limit_s: None,
        leash: None,
        win: WinCondition::Finish,
        tiers: Vec::new(),
        rewards: Vec::new(),
        on_win: None,
        on_lose: None,
        scoring: Scoring::Time,
        pickups: Vec::new(),
    }
}

/// A weaving path at `speed` m/s: down −Z swinging through each gate, never on the ghost grid.
/// Deterministic trig, so the golden is the same bits everywhere.
fn weave(speed: f64, frame: u64) -> WorldPos {
    let t = frame as f64 / f64::from(HZ);
    let z = 3.000_123 - speed * (t - 1.0).max(0.0);
    wp(
        15.0 * soft::cos64(z * std::f64::consts::PI / 40.0) + 0.000_37,
        z,
    )
}

/// Runs `src` with slot 0 recorded on `path`, every other slot standing still behind the line.
fn recorded(src: &ChallengeSource, path: impl Fn(u64) -> WorldPos) -> (ChallengeResult, Ghost) {
    let mut r = ChallengeRun::new(Arc::new(src.cook().unwrap()), 1, 0, HZ).unwrap();
    r.record_ghost(0).unwrap();
    for f in 0..100_000u64 {
        r.tick(&[path(f)]).unwrap();
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    (r.result().unwrap(), r.ghost(0).unwrap())
}

fn sample() -> (ChallengeResult, Ghost) {
    recorded(&slalom("test.slalom", 6), |f| weave(25.0, f))
}

#[test]
fn a_ghost_round_trips() {
    let (result, ghost) = sample();
    assert_eq!(ghost.challenge(), result.challenge);
    assert_eq!(ghost.course_hash(), result.course_hash);
    assert_eq!(ghost.tick_hz(), HZ);
    assert_eq!(ghost.slot(), 0);
    let bytes = ghost.to_bytes();
    assert_eq!(&bytes[..4], b"MCGH");
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 1, "without moves");
    let back = Ghost::from_bytes(&bytes).unwrap();
    assert_eq!(back, ghost);
    // Every frame is on the grid, within half a step of where the racer was.
    let step = 1.0 / GHOST_STEPS_PER_M as f64;
    for f in 0..ghost.frames() as u64 {
        let (g, p) = (ghost.position(f).unwrap().0, weave(25.0, f).0);
        assert!((g.x - p.x).abs() <= step / 2.0 && (g.z - p.z).abs() <= step / 2.0);
        assert_eq!((g.x * GHOST_STEPS_PER_M as f64).fract(), 0.0);
    }
    // Recording stopped on the finish; after its end a ghost holds its last frame.
    let finish = result.racers[0].finish_time().unwrap();
    let last = ghost.frames() as u64 - 1;
    assert_eq!(last, 60 + finish.0.div_ceil(1 << 16));
    assert_eq!(ghost.position(last + 1000), ghost.position(last));
}

#[test]
fn a_ghost_replays_its_recorded_times_exactly() {
    let src = slalom("test.slalom", 6);
    let (result, ghost) = sample();
    let ghost = Arc::new(ghost);
    let challenge = Arc::new(src.cook().unwrap());
    // Alone: the position the game gives for the ghost's slot is not used.
    let mut r = ChallengeRun::new(challenge.clone(), 1, 0, HZ).unwrap();
    r.race_ghost(0, ghost.clone()).unwrap();
    for _ in 0..10_000 {
        r.tick(&[wp(1e6, 1e6)]).unwrap();
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    let replay = r.result().unwrap();
    assert_eq!(replay.racers[0], result.racers[0]);
    assert_eq!(replay.to_bytes(), result.to_bytes());
    // As slot 1 against a live racer who is faster.
    let mut r = ChallengeRun::new(challenge, 2, 0, HZ).unwrap();
    r.race_ghost(1, ghost).unwrap();
    let mut events = Vec::new();
    for f in 0..10_000 {
        r.tick(&[weave(30.0, f), wp(0.0, 0.0)]).unwrap();
        r.drain_events(&mut events);
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    let both = r.result().unwrap();
    assert_eq!(both.racers[1].splits, result.racers[0].splits);
    assert_eq!(both.racers[1].finish_time(), result.racers[0].finish_time());
    assert!(matches!(
        events
            .iter()
            .find(|e| matches!(e, ChallengeEvent::Finished { slot: 1, .. })),
        Some(ChallengeEvent::Finished { place: 2, .. })
    ));
}

fn golden_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/slalom.mcgh")
}

#[test]
fn the_ghost_golden() {
    let (_, ghost) = recorded(&slalom("test.slalom", 3), |f| weave(20.0, f));
    let bytes = ghost.to_bytes();
    // `EUC_BLESS=1` writes the golden after a deliberate format change; a person reviews it.
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::write(golden_path(), &bytes).unwrap();
    }
    let golden = std::fs::read(golden_path()).expect("tests/golden/slalom.mcgh");
    assert_eq!(bytes, golden, "the ghost bytes changed: bless deliberately");
    assert_eq!(Ghost::from_bytes(&golden).unwrap(), ghost);
}

/// The bytes with the body's hash made good again, so the decoder itself sees the damage.
fn rehash(bytes: &mut [u8]) {
    let n = bytes.len();
    let hash = *blake3::hash(&bytes[6..n - 32]).as_bytes();
    bytes[n - 32..].copy_from_slice(&hash);
}

#[test]
fn damaged_ghosts_never_panic() {
    let (_, ghost) = recorded(&slalom("test.slalom", 2), |f| weave(30.0, f));
    let bytes = ghost.to_bytes();
    for n in 0..bytes.len() {
        assert!(Ghost::from_bytes(&bytes[..n]).is_err(), "truncated to {n}");
    }
    let mut rng = Rng::stream(16, StreamId::from_name("narr16.ghost_damage"));
    let mut refused = 0;
    for i in 0..10_000 {
        let mut damaged = bytes.clone();
        let flips = 1 + rng.range_u32(0..4);
        for _ in 0..flips {
            let at = rng.range_u32(0..damaged.len() as u32) as usize;
            damaged[at] ^= 1 << rng.range_u32(0..8);
        }
        // Half the time the hash is made good, so the body's own checks run.
        if i % 2 == 0 && damaged.len() >= 38 {
            rehash(&mut damaged);
        }
        match Ghost::from_bytes(&damaged) {
            Ok(g) => assert_eq!(Ghost::from_bytes(&g.to_bytes()).unwrap(), g),
            Err(_) => refused += 1,
        }
    }
    assert!(refused > 5_000, "{refused}");
    // Counts that cannot fit, a newer version and trailing bytes are refused.
    let mut big = bytes.clone();
    big[6 + 46..6 + 50].copy_from_slice(&u32::MAX.to_le_bytes());
    rehash(&mut big);
    assert!(Ghost::from_bytes(&big).is_err());
    let mut newer = bytes.clone();
    newer[4..6].copy_from_slice(&(GHOST_VERSION + 1).to_le_bytes());
    assert!(matches!(
        Ghost::from_bytes(&newer),
        Err(NarrativeError::BadVersion(_))
    ));
    let mut long = bytes[..bytes.len() - 32].to_vec();
    long.push(0);
    long.extend_from_slice(&[0; 32]);
    rehash(&mut long);
    assert!(Ghost::from_bytes(&long).is_err());
}

/// The racer of [`weave`], put back twice on the way: from beyond gates it never took.
fn jumpy() -> (ChallengeSource, ChallengeRun) {
    let src = slalom("test.slalom", 6);
    let mut r = ChallengeRun::new(Arc::new(src.cook().unwrap()), 1, 0, HZ).unwrap();
    r.record_ghost(0).unwrap();
    for frame in 0..100_000u64 {
        if frame == 200 || frame == 500 {
            // Past everything, beside it all, and then back to where it was.
            r.tick(&[wp(300.0, -400.0)]).unwrap();
            r.moved(0, wp(300.0, -300.0)).unwrap();
            r.moved(0, weave(25.0, frame)).unwrap();
        }
        r.tick(&[weave(25.0, frame)]).unwrap();
        if r.phase() == RunPhase::Ended {
            break;
        }
    }
    (src, r)
}

#[test]
fn a_ghost_that_was_moved_keeps_its_moves() {
    let (src, run) = jumpy();
    let (result, ghost) = (run.result().unwrap(), run.ghost(0).unwrap());
    assert_eq!(result.racers[0].splits.len(), 6);
    let bytes = ghost.to_bytes();
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), GHOST_VERSION);
    assert_eq!(Ghost::from_bytes(&bytes).unwrap(), ghost);
    let mut again = ChallengeRun::new(Arc::new(src.cook().unwrap()), 1, 0, HZ).unwrap();
    again.race_ghost(0, Arc::new(ghost)).unwrap();
    while again.phase() != RunPhase::Ended {
        again.tick(&[wp(0.0, 0.0)]).unwrap();
    }
    assert_eq!(again.result().unwrap().to_bytes(), result.to_bytes());
    // Damage to the moves is refused or read, and never panics.
    let mut rng = Rng::stream(74, StreamId::from_name("game74.moves"));
    let moves = bytes.len() - 32 - (4 + 2 * 28);
    let mut refused = 0;
    for _ in 0..5_000 {
        let mut damaged = bytes.clone();
        for _ in 0..1 + rng.range_u32(0..3) {
            let at = moves + rng.range_u32(0..60) as usize;
            damaged[at] ^= 1 << rng.range_u32(0..8);
        }
        rehash(&mut damaged);
        match Ghost::from_bytes(&damaged) {
            Ok(g) => assert_eq!(Ghost::from_bytes(&g.to_bytes()).unwrap(), g),
            Err(_) => refused += 1,
        }
    }
    assert!(refused > 500, "{refused}");
    // A version 2 without a move is none.
    let mut none = bytes[..moves].to_vec();
    none.extend_from_slice(&[0; 4 + 32]);
    rehash(&mut none);
    assert!(Ghost::from_bytes(&none).is_err());
}

#[test]
fn a_ghost_of_another_course_is_refused() {
    let (_, ghost) = sample();
    let ghost = Arc::new(ghost);
    let run = |src: &ChallengeSource, hz: u32| {
        ChallengeRun::new(Arc::new(src.cook().unwrap()), 2, 0, hz).unwrap()
    };
    assert!(run(&slalom("test.slalom", 5), HZ)
        .race_ghost(0, ghost.clone())
        .is_err());
    assert!(run(&slalom("test.other", 6), HZ)
        .race_ghost(0, ghost.clone())
        .is_err());
    assert!(run(&slalom("test.slalom", 6), 30)
        .race_ghost(0, ghost.clone())
        .is_err());
    let mut r = run(&slalom("test.slalom", 6), HZ);
    assert!(r.race_ghost(2, ghost.clone()).is_err());
    r.race_ghost(1, ghost.clone()).unwrap();
    // One ghost a slot, and not on a slot being recorded.
    assert!(r.race_ghost(1, ghost.clone()).is_err());
    assert!(r.record_ghost(1).is_err());
    r.record_ghost(0).unwrap();
    // Only before the first tick.
    r.tick(&[wp(0.0, 0.0), wp(0.0, 0.0)]).unwrap();
    let mut r2 = run(&slalom("test.slalom", 6), HZ);
    r2.tick(&[wp(0.0, 0.0), wp(0.0, 0.0)]).unwrap();
    assert!(r2.record_ghost(0).is_err());
    assert!(r2.race_ghost(1, ghost).is_err());
}

#[test]
fn a_minute_at_speed_fits_the_size_bound() {
    // 30 m/s for a minute at 60 Hz, turning all the while, on a course it never finishes.
    let src = slalom("test.long", 1000);
    let mut r = ChallengeRun::new(Arc::new(src.cook().unwrap()), 1, 0, HZ).unwrap();
    r.record_ghost(0).unwrap();
    for f in 0..(60 * HZ as u64 + 60) {
        r.tick(&[weave(30.0, f)]).unwrap();
    }
    let ghost = r.ghost(0).unwrap();
    assert_eq!(ghost.frames(), 60 * HZ as usize + 60);
    let bytes = ghost.to_bytes().len();
    println!("a minute at 30 m/s and 60 Hz: {bytes} bytes");
    assert!(bytes < 16 * 1024, "{bytes} bytes a minute");
}

#[test]
fn records_keep_the_ghost_beside_the_best_result() {
    let src = slalom("test.slalom", 6);
    let (fast, fast_ghost) = recorded(&src, |f| weave(30.0, f));
    let (slow, slow_ghost) = recorded(&src, |f| weave(20.0, f));
    let id = fast.challenge;
    let mut records = ChallengeRecords::new();
    assert!(records.offer_with_ghost(slow.clone(), Some(slow_ghost.clone())));
    assert_eq!(records.ghost(id), Some(&slow_ghost));
    assert!(records.offer_with_ghost(fast.clone(), Some(fast_ghost.clone())));
    assert_eq!(records.ghost(id), Some(&fast_ghost));
    // A slower run changes nothing, ghost and all.
    assert!(!records.offer_with_ghost(slow.clone(), Some(slow_ghost.clone())));
    assert_eq!(records.ghost(id), Some(&fast_ghost));
    // A ghost of another course is not kept.
    let (other, other_ghost) = recorded(&slalom("test.other", 2), |f| weave(30.0, f));
    assert!(records.offer_with_ghost(other.clone(), Some(fast_ghost.clone())));
    assert!(records.ghost(other.challenge).is_none());
    records.offer_with_ghost(other, Some(other_ghost.clone()));
    // Through bytes and gameplay's saves.
    assert_eq!(
        ChallengeRecords::from_bytes(&records.to_bytes()).unwrap(),
        records
    );
    let mut world = World::new(WorldDesc::default());
    let mut saves = Saves::new(MemorySaveStorage::new());
    saves.game_version = "test".into();
    saves.autosave_interval_secs = 0.0;
    saves.participants.push(Arc::new(ChallengeRecordSaves));
    world.insert_resource(saves);
    world.insert_resource(records.clone());
    Saves::save_now(&world, "slot", SaveKind::Manual).unwrap();
    world.insert_resource(ChallengeRecords::new());
    Saves::load_now(&mut world, "slot").unwrap();
    let loaded = world.resource::<ChallengeRecords>().unwrap();
    assert_eq!(loaded, &records);
    assert_eq!(loaded.ghost(id), Some(&fast_ghost));
    // A record whose ghost is of another run is refused.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&1u32.to_le_bytes());
    let result = fast.to_bytes();
    bytes.extend_from_slice(&(result.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&result);
    let ghost = other_ghost.to_bytes();
    bytes.extend_from_slice(&(ghost.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&ghost);
    assert!(ChallengeRecords::from_bytes(&bytes).is_err());
    // A better run with no ghost drops the old one.
    let mut faster = fast.clone();
    if let euc_narrative::challenge::ResultStatus::Finished { time, .. } =
        &mut faster.racers[0].status
    {
        time.0 -= 1;
    }
    assert!(records.offer(faster));
    assert!(records.ghost(id).is_none());
}

#[test]
fn the_system_offers_the_subjects_ghost() {
    let mut world = World::new(WorldDesc::default());
    add_challenge_system(&mut world);
    world.insert_resource(ChallengeRecords::new());
    let challenge: Arc<Challenge> = Arc::new(slalom("test.slalom", 6).cook().unwrap());
    let mut run = ChallengeRun::new(challenge.clone(), 1, 0, HZ).unwrap();
    run.record_ghost(0).unwrap();
    start_challenge(&mut world, run);
    let racer = world.spawn();
    for f in 0..2_000u64 {
        world
            .insert(
                racer,
                Racer {
                    slot: 0,
                    position: weave(25.0, f),
                },
            )
            .unwrap();
        world.run_schedule();
        if world.resource::<ActiveChallenge>().unwrap().run.phase() == RunPhase::Ended {
            break;
        }
    }
    let (result, ghost) = sample();
    let records = world.resource::<ChallengeRecords>().unwrap();
    assert_eq!(records.best(challenge.id()), Some(&result));
    assert_eq!(records.ghost(challenge.id()), Some(&ghost));
}
