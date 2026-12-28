//! GAME-60: a requested save is captured in the tick, and encoded and written on a thread of the
//! save service's own. The waits themselves are tested in `src/save_writer.rs`.

use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;

use euc_ecs::{EntityGuid, World};
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_kernel::{JobMode, JobSystem};
use euc_physics::{PhysicsWorld, SimJobs, WorldTransform};

#[derive(Default)]
struct Log {
    held: bool,
    /// Writes that have begun, each with its thread.
    writes: Vec<(String, ThreadId)>,
}

/// Memory storage that logs its writes, holds them on demand, and panics for the slot `panic`.
#[derive(Clone, Default)]
struct Storage {
    slots: Arc<MemorySaveStorage>,
    log: Arc<(Mutex<Log>, Condvar)>,
}

impl Storage {
    fn hold(&self, held: bool) {
        self.log.0.lock().unwrap().held = held;
        self.log.1.notify_all();
    }

    fn writes(&self) -> Vec<(String, ThreadId)> {
        self.log.0.lock().unwrap().writes.clone()
    }

    fn game(&self, slot: &str) -> SaveGame {
        let bytes = self.slots.read(slot).unwrap();
        SaveCodec::default().decode(&bytes).unwrap()
    }
}

impl SaveStorage for Storage {
    fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), SaveError> {
        let mut log = self.log.0.lock().unwrap();
        let entry = (slot.to_string(), std::thread::current().id());
        log.writes.push(entry);
        drop(self.log.1.wait_while(log, |log| log.held).unwrap());
        assert!(slot != "panic", "the storage broke");
        self.slots.write(slot, bytes)
    }

    fn read(&self, slot: &str) -> Result<Vec<u8>, SaveError> {
        self.slots.read(slot)
    }
}

/// A pawn on the course, with saves into `storage` and `workers` job threads.
fn game(workers: usize, storage: impl SaveStorage) -> TraversalHarness {
    let (mut h, _) =
        TraversalHarness::on_course(workers, MovementParams::default(), |c| c.gap).unwrap();
    persist(&mut h.world, h.pawn).unwrap();
    let mut saves = Saves::new(storage);
    saves.autosave_interval_secs = 0.0;
    saves.checkpoint_saves = false;
    h.world.insert_resource(saves);
    h
}

fn saves(h: &mut TraversalHarness) -> &mut Saves {
    h.world.resource_mut::<Saves>().unwrap()
}

fn step(h: &mut TraversalHarness, ticks: u32) {
    for _ in 0..ticks {
        h.step(MoveIntent::forward_at(FACE_PLUS_X));
    }
}

/// Asks for a save and runs the tick that takes it.
fn save(h: &mut TraversalHarness, slot: &str) -> SaveTicket {
    let ticket = saves(h).request_save(slot, SaveKind::Manual);
    step(h, 1);
    ticket
}

fn finish(h: &mut TraversalHarness) -> Vec<SaveOutcome> {
    saves(h).finish();
    saves(h).take_outcomes()
}

#[test]
fn a_background_save_is_the_inline_save() {
    let run = |workers| {
        let storage = Storage::default();
        let mut h = game(workers, storage.clone());
        step(&mut h, 30);
        let ticket = save(&mut h, "slot");
        let outcomes = finish(&mut h);
        assert_eq!(outcomes.len(), 1);
        assert_eq!((outcomes[0].ticket, &outcomes[0].result), (ticket, &Ok(())));
        assert_eq!(outcomes[0].kind, Some(SaveKind::Manual));
        let on_this_thread = storage.writes()[0].1 == std::thread::current().id();
        (storage.slots.read("slot").unwrap(), on_this_thread)
    };
    let (inline, here) = run(0);
    let (background, there) = run(2);
    assert_eq!((here, there), (true, false));
    assert_eq!(inline, background);
}

#[test]
fn a_tick_does_not_wait_for_a_save() {
    let storage = Storage::default();
    let mut h = game(2, storage.clone());
    storage.hold(true);
    let ticket = saves(&mut h).request_save("slot", SaveKind::Manual);
    assert!(saves(&mut h).is_saving("slot"), "asked for");
    step(&mut h, 61);
    assert_eq!(saves(&mut h).take_outcomes(), []);
    assert!(saves(&mut h).is_saving("slot"));
    assert!(!saves(&mut h).is_saving("other"));
    storage.hold(false);
    let outcomes = finish(&mut h);
    assert_eq!(outcomes.len(), 1);
    assert_eq!((outcomes[0].ticket, &outcomes[0].result), (ticket, &Ok(())));
    assert!(!saves(&mut h).is_saving("slot"));
}

/// A participant whose value the test sets, and whose save fails for the value 0.
#[derive(Clone)]
struct Value(Arc<Mutex<u8>>);

impl SaveParticipant for Value {
    fn key(&self) -> String {
        "value".into()
    }
    fn version(&self) -> u32 {
        1
    }
    fn save(&self, _: &World) -> Result<Vec<u8>, SaveError> {
        match *self.0.lock().unwrap() {
            0 => Err(SaveError::Participant {
                key: self.key(),
                message: "no value".into(),
            }),
            value => Ok(vec![value]),
        }
    }
    fn load(&self, _: &mut World, _: u32, _: &[u8]) -> Result<(), SaveError> {
        Ok(())
    }
}

#[test]
fn a_save_holds_the_world_as_it_was() {
    let storage = Storage::default();
    let value = Value(Arc::new(Mutex::new(1)));
    let mut h = game(2, storage.clone());
    saves(&mut h).participants.push(Arc::new(value.clone()));
    storage.hold(true);
    save(&mut h, "old");
    let old = h.position();
    let mut at = *h.world.get::<WorldTransform>(h.pawn).unwrap();
    at.position.0.x += 10.0;
    h.world.insert(h.pawn, at).unwrap();
    *value.0.lock().unwrap() = 2;
    save(&mut h, "new");
    let new = h.position();
    assert!(new.distance(old) > 5.0);
    storage.hold(false);
    assert!(finish(&mut h).iter().all(|o| o.result.is_ok()));
    for (slot, position, value) in [("old", old, 1), ("new", new, 2)] {
        let game = storage.game(slot);
        assert_eq!(game.global.pawns[0].transform.position, position, "{slot}");
        assert_eq!(game.subsystems[0].data, [value], "{slot}");
    }
}

#[test]
fn saves_of_a_slot_finish_in_the_order_asked() {
    let storage = Storage::default();
    let value = Value(Arc::new(Mutex::new(1)));
    let mut h = game(2, storage.clone());
    saves(&mut h).participants.push(Arc::new(value.clone()));
    storage.hold(true);
    let mut tickets = Vec::new();
    // The third's capture fails.
    for (slot, v) in [("a", 1), ("b", 2), ("a", 0), ("a", 3)] {
        *value.0.lock().unwrap() = v;
        tickets.push(save(&mut h, slot));
    }
    assert_eq!(saves(&mut h).take_outcomes(), []);
    storage.hold(false);
    let outcomes = finish(&mut h);
    let ended: Vec<_> = outcomes.iter().map(|o| o.ticket).collect();
    assert_eq!(ended, tickets);
    let failed: Vec<_> = outcomes.iter().map(|o| o.result.is_err()).collect();
    assert_eq!(failed, [false, false, true, false]);
    assert_eq!(storage.game("a").subsystems[0].data, [3]);
    assert_eq!(storage.game("b").subsystems[0].data, [2]);
}

#[test]
fn a_failed_write_is_reported_and_the_old_file_stays() {
    let scratch = euc_verify_harness::scratch_dir("euc_gameplay_background_saves");
    let dir = DirSaveStorage::new(scratch.path());
    let mut h = game(2, dir.clone());
    save(&mut h, "slot");
    assert_eq!(finish(&mut h)[0].result, Ok(()));
    let old = dir.read("slot").unwrap();
    // A folder where the temporary file goes.
    let blocker = scratch.path().join(".slot.msav.tmp");
    std::fs::create_dir(&blocker).unwrap();
    save(&mut h, "slot");
    let result = finish(&mut h).remove(0).result;
    assert!(matches!(result, Err(SaveError::Io(_))), "{result:?}");
    assert_eq!(dir.read("slot").unwrap(), old);
    std::fs::remove_dir(&blocker).unwrap();
    save(&mut h, "slot");
    assert_eq!(finish(&mut h)[0].result, Ok(()));
    assert_ne!(dir.read("slot").unwrap(), old);
}

#[test]
fn a_panic_in_the_storage_is_an_outcome() {
    for workers in [0, 2] {
        let mut h = game(workers, Storage::default());
        save(&mut h, "panic");
        // A wait on the slot ends.
        let absent = h.world.resource::<Saves>().unwrap().read_slot("panic");
        assert_eq!(absent, Err(SaveError::NotFound("panic".into())));
        save(&mut h, "slot");
        let outcomes = finish(&mut h);
        let Err(SaveError::Io(why)) = &outcomes[0].result else {
            panic!("{outcomes:?}");
        };
        assert!(why.contains("the storage broke"), "{why}");
        assert_eq!(outcomes[1].result, Ok(()));
    }
}

#[test]
fn dropping_the_world_finishes_its_saves() {
    let storage = Storage::default();
    let mut h = game(2, storage.clone());
    storage.hold(true);
    for slot in ["a", "b", "c"] {
        save(&mut h, slot);
    }
    storage.hold(false);
    drop(h);
    for slot in ["a", "b", "c"] {
        assert_eq!(storage.game(slot).global.pawns.len(), 1);
    }
}

#[test]
fn without_workers_or_in_an_ordered_mode_the_outcome_is_in_the_same_tick() {
    let pools = [
        JobSystem::new(0),
        JobSystem::with_mode(
            2,
            JobMode::Deterministic {
                single_thread: false,
            },
        ),
        JobSystem::with_mode(2, JobMode::Shuffle { seed: 7 }),
    ];
    for pool in pools {
        let mode = pool.mode();
        let storage = Storage::default();
        let mut h = game(0, storage.clone());
        h.world.insert_resource(SimJobs(Arc::new(pool)));
        let ticket = save(&mut h, "slot");
        // Not `take_outcomes`, which asks the save thread too.
        let outcomes = saves(&mut h).outcomes();
        assert_eq!(outcomes.len(), 1, "{mode:?}");
        assert_eq!((outcomes[0].ticket, &outcomes[0].result), (ticket, &Ok(())));
        let here = std::thread::current().id();
        assert_eq!(storage.writes(), [("slot".to_string(), here)], "{mode:?}");
    }
}

#[test]
fn a_background_save_changes_no_state() {
    let run = |workers| {
        let mut h = game(workers, Storage::default());
        saves(&mut h).autosave_interval_secs = 1.0;
        let states: Vec<_> = (0..300)
            .map(|_| {
                step(&mut h, 1);
                let physics = h.world.resource::<PhysicsWorld>().unwrap();
                let mut movement = h.movement().unwrap().clone();
                movement.ground_body = None;
                (physics.state_hash(), h.position(), movement)
            })
            .collect();
        let saved = finish(&mut h);
        assert!(saved.len() >= 4 && saved.iter().all(|o| o.result.is_ok()));
        states
    };
    assert!(run(0) == run(4));
}

/// A cell store whose rest logs its thread, and fails while `broken`.
#[derive(Clone, Default)]
struct Cells(Arc<Mutex<CellsLog>>);

#[derive(Default)]
struct CellsLog {
    broken: bool,
    /// The name of each thread that finished a read.
    finished: Vec<Option<String>>,
}

impl CellStore for Cells {
    fn save_cells(
        &self,
        world: &World,
        tombstones: &BTreeSet<EntityGuid>,
    ) -> Result<SavedCells, SaveError> {
        let ReadCells { owned, rest } = self.read_cells(world, tombstones)?;
        let (cells, tombstones) = rest()?;
        Ok(SavedCells {
            cells,
            tombstones,
            owned,
        })
    }

    fn read_cells(
        &self,
        _: &World,
        tombstones: &BTreeSet<EntityGuid>,
    ) -> Result<ReadCells, SaveError> {
        let log = Arc::clone(&self.0);
        let tombstones = tombstones.iter().copied().collect();
        let rest = move || {
            let mut log = log.lock().unwrap();
            let thread = std::thread::current();
            log.finished.push(thread.name().map(String::from));
            if log.broken {
                return Err(SaveError::Cells("cell 0x7: it does not encode".into()));
            }
            let data = vec![1, 2, 3];
            Ok((vec![CellDelta { cell: 7, data }], tombstones))
        };
        Ok(ReadCells {
            owned: BTreeSet::new(),
            rest: Box::new(rest),
        })
    }

    fn load_cells(
        &self,
        _: &mut World,
        _: &[CellDelta],
        _: &[EntityGuid],
    ) -> Result<(), SaveError> {
        Ok(())
    }
}

#[test]
fn cells_are_finished_on_the_save_thread() {
    let here = std::thread::current().name().map(String::from);
    for (workers, thread) in [(2, Some("euc-saves".to_string())), (0, here)] {
        let storage = Storage::default();
        let cells = Cells::default();
        let mut h = game(workers, storage.clone());
        saves(&mut h).cells = Some(Arc::new(cells.clone()));
        save(&mut h, "slot");
        assert_eq!(finish(&mut h)[0].result, Ok(()));
        assert_eq!(cells.0.lock().unwrap().finished, [thread]);
        assert_eq!(storage.game("slot").cells[0].cell, 7);
    }
}

#[test]
fn a_cell_that_does_not_encode_fails_its_save_only() {
    let storage = Storage::default();
    let cells = Cells::default();
    let mut h = game(2, storage.clone());
    saves(&mut h).cells = Some(Arc::new(cells.clone()));
    save(&mut h, "slot");
    assert_eq!(finish(&mut h)[0].result, Ok(()));
    let good = storage.slots.read("slot").unwrap();

    cells.0.lock().unwrap().broken = true;
    step(&mut h, 30);
    let ticket = save(&mut h, "slot");
    let outcome = finish(&mut h).remove(0);
    assert_eq!(outcome.ticket, ticket);
    let failed = outcome.result;
    assert!(matches!(&failed, Err(SaveError::Cells(why)) if why.contains("0x7")));
    assert_eq!(
        storage.slots.read("slot").unwrap(),
        good,
        "the last good file"
    );

    cells.0.lock().unwrap().broken = false;
    save(&mut h, "slot");
    assert_eq!(finish(&mut h)[0].result, Ok(()));
    assert_ne!(storage.slots.read("slot").unwrap(), good);
}
