//! The traversal bot plays every round, misses on purpose, and replays the same at any worker count.

use std::sync::Arc;

use euc_gameplay::{MemorySaveStorage, SaveError, SaveStorage};
use sky_pool_drop::bot::{play_round, Bot, BotRun};
use sky_pool_drop::progress::Progress;
use sky_pool_drop::round::{Phase, Round};
use sky_pool_drop::scene::pos;
use sky_pool_drop::session::{GameEvent, Session, SessionDesc, Start};

/// Two minutes of play; every round lands well inside it.
const MAX_TICKS: u64 = 60 * 120;

#[derive(Clone, Default)]
struct Shared(Arc<MemorySaveStorage>);

impl SaveStorage for Shared {
    fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), SaveError> {
        self.0.write(slot, bytes)
    }
    fn read(&self, slot: &str) -> Result<Vec<u8>, SaveError> {
        self.0.read(slot)
    }
}

fn session(workers: usize, storage: Shared) -> Session {
    Session::new(SessionDesc::shipped(workers, 7).unwrap(), storage).unwrap()
}

fn play(s: &mut Session, round: Round, start: Start) -> BotRun {
    let run = play_round(s, round, start, Bot::new(round, start), MAX_TICKS).unwrap();
    assert!(
        s.faults.is_empty(),
        "{round:?} script faults: {:?}",
        s.faults
    );
    run
}

fn assert_landed(run: &BotRun, start: Start) {
    let result = run
        .result
        .as_ref()
        .unwrap_or_else(|| panic!("{:?} from {start:?} did not land", run.round));
    assert_eq!(result.slabs, 0, "{:?} from {start:?} slabbed", run.round);
    assert!(
        result.card.score >= 5.0,
        "{:?} from {start:?} scored {}",
        run.round,
        result.card.score
    );
}

#[test]
fn every_round_lands_from_the_hoist_and_unlocks_the_next() {
    let storage = Shared::default();
    let mut s = session(0, storage.clone());
    assert!(!s.progress().is_unlocked(Round::TierTwo));
    for round in Round::ALL {
        let run = play(&mut s, round, Start::Hoist);
        assert_landed(&run, Start::Hoist);
        if round == Round::TierTwo {
            assert!(run.hangs > 0, "tier two's ladder should force a hang");
        }
        if let Some(next) = round.next() {
            assert!(s.progress().is_unlocked(next), "{next:?} stayed locked");
        }
    }
    let progress = s.progress();
    assert!(progress.finished);
    assert!(progress.best.iter().all(Option::is_some));

    // The profile survives a save and a new session.
    s.save_progress_now().unwrap();
    let mut again = session(0, storage);
    assert!(!again.progress().is_unlocked(Round::TierTwo));
    again.load_progress().unwrap();
    assert_eq!(again.progress(), progress);
}

#[test]
fn every_round_lands_from_its_checkpoint() {
    let mut s = session(0, Shared::default());
    s.world.insert_resource(Progress {
        unlocked: [true; 4],
        ..Progress::default()
    });
    for round in Round::ALL {
        let run = play(&mut s, round, Start::Checkpoint);
        assert_landed(&run, Start::Checkpoint);
    }
}

#[test]
fn a_miss_slabs_and_respawns_at_the_checkpoint_inside_three_seconds() {
    let mut s = session(0, Shared::default());
    let round = Round::TierOne;
    let bot = Bot::new(round, Start::Checkpoint).aiming_at(pos([23.0, 127.7, 0.0]));
    s.start_round(round, Start::Checkpoint).unwrap();
    let mut bot = bot;
    let mut slab_tick = None;
    let mut respawn = None;
    for _ in 0..MAX_TICKS {
        let input = bot.act(&s);
        s.step(input);
        for event in &s.events {
            match event {
                GameEvent::Slab(miss) => {
                    assert!(miss.speed_m_s > s.tuning.landing.slab_speed_m_s);
                    slab_tick = Some(s.tick);
                }
                GameEvent::Respawned {
                    checkpoint,
                    after_s,
                } => respawn = Some((*checkpoint, *after_s, s.tick)),
                _ => {}
            }
        }
        if respawn.is_some() {
            break;
        }
    }
    let slab_tick = slab_tick.expect("the miss never hit the slab");
    let (checkpoint, after_s, tick) = respawn.expect("Troy never respawned");
    assert_eq!(checkpoint, Some(round.spec().checkpoint));
    assert!(after_s < 3.0, "respawn took {after_s} s");
    assert!(((tick - slab_tick) as f32 * s.dt) < 3.0);
    assert!(matches!(s.phase, Phase::Walking));
    let respawn_at = s
        .scene
        .pieces
        .iter()
        .find_map(|p| p.checkpoint.as_ref().filter(|c| c.id == 1))
        .map(|c| pos(c.respawn))
        .unwrap();
    let off = s.feet().relative_to(respawn_at).length();
    assert!(off < 1.0, "respawned {off} m from the checkpoint");
    assert_eq!(s.stats.slabs, 1);
}

/// Feet and events, tick by tick, folded into one hash.
fn replay(workers: usize, round: Round) -> (u64, Vec<String>) {
    use std::hash::{Hash, Hasher};
    let mut s = session(workers, Shared::default());
    s.world.insert_resource(Progress {
        unlocked: [true; 4],
        ..Progress::default()
    });
    s.start_round(round, Start::Checkpoint).unwrap();
    let mut bot = Bot::new(round, Start::Checkpoint);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut events = Vec::new();
    for _ in 0..MAX_TICKS {
        let input = bot.act(&s);
        s.step(input);
        let f = s.feet().0;
        (f.x.to_bits(), f.y.to_bits(), f.z.to_bits()).hash(&mut hasher);
        events.extend(s.events.iter().map(|e| format!("{} {e:?}", s.tick)));
        if s.phase == Phase::Over {
            break;
        }
    }
    (hasher.finish(), events)
}

#[test]
fn replays_match_across_worker_counts() {
    for round in [Round::TierOne, Round::TierThree] {
        let (one, one_events) = replay(0, round);
        let (four, four_events) = replay(4, round);
        assert_eq!(one_events, four_events, "{round:?} events differ");
        assert_eq!(one, four, "{round:?} positions differ");
    }
}
