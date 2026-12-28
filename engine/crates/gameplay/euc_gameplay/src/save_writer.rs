//! The thread that saves are encoded and written on (GAME-60).
//!
//! The tick captures a save and hands it over; the `euc-saves` thread encodes, compresses, hashes
//! and writes it. It is a thread and not a job, because a tick that waits on the job pool may be
//! given any queued job to run meanwhile, and would then sync a file.
//!
//! Saves are done one at a time in the order they were handed over, so saves of one slot finish
//! in the order asked. Whoever needs a slot's file waits on a condition variable and runs nothing
//! meanwhile. The lock is never held while a save is encoded or written.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use crate::{CapturedSave, SaveCodec, SaveError, SaveKind, SaveOutcome, SaveStorage, SaveTicket};

/// How many captured saves may wait or run. The tick that brings one more waits for the oldest:
/// a slow disk must not grow memory without end, and no save is dropped.
const MAX_WAITING: usize = 4;

/// A save as the tick took it, with the codec and the storage of that moment.
pub(crate) struct Captured {
    pub ticket: SaveTicket,
    pub slot: String,
    pub kind: SaveKind,
    /// A capture that failed is handed over too, so that its outcome keeps its place.
    pub game: Result<CapturedSave, SaveError>,
    pub codec: SaveCodec,
    pub storage: Arc<dyn SaveStorage>,
}

impl Captured {
    /// Finishes, encodes and writes the save. A panic in the cells, the codec or the storage is an
    /// error like any other: the next save goes ahead.
    fn finish(self) -> SaveOutcome {
        let Captured {
            ticket,
            slot,
            kind,
            game,
            codec,
            storage,
        } = self;
        let result = catch_unwind(AssertUnwindSafe(|| {
            // Both moved in, so that a panic as the last of a storage is dropped is caught too.
            let (codec, storage) = (codec, storage);
            storage.write(&slot, &codec.encode(&game?.finish()?)?)
        }))
        .unwrap_or_else(|panic| {
            let why = panic
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("no message");
            Err(SaveError::Io(format!("writing the save panicked: {why}")))
        });
        SaveOutcome {
            ticket,
            slot,
            kind: Some(kind),
            result,
        }
    }
}

#[derive(Default)]
struct State {
    queue: VecDeque<Captured>,
    /// The slot of the save under way.
    writing: Option<String>,
    /// In the order they finished.
    ended: Vec<SaveOutcome>,
    shutdown: bool,
    /// Threads in [`Shared::wait_while`].
    #[cfg(test)]
    waiting: usize,
}

impl State {
    fn is_saving(&self, slot: &str) -> bool {
        self.writing.as_deref() == Some(slot) || self.queue.iter().any(|s| s.slot == slot)
    }

    fn len(&self) -> usize {
        self.queue.len() + usize::from(self.writing.is_some())
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Signalled when a save is queued, or the writer shuts down.
    queued: Condvar,
    /// Signalled when a save has ended.
    ended: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `busy` is false, which it can only become as a save ends.
    fn wait_while(&self, busy: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        let mut state = self.lock();
        while busy(&state) {
            #[cfg(test)]
            {
                state.waiting += 1;
            }
            state = (self.ended.wait(state)).unwrap_or_else(PoisonError::into_inner);
            #[cfg(test)]
            {
                state.waiting -= 1;
            }
        }
        state
    }

    /// The thread: every queued save in turn, until the writer has shut down and none is left.
    fn work(&self) {
        let mut state = self.lock();
        loop {
            let Some(save) = state.queue.pop_front() else {
                if state.shutdown {
                    return;
                }
                state = (self.queued.wait(state)).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            state.writing = Some(save.slot.clone());
            drop(state);
            let outcome = save.finish();
            // What the tagged allocator counted on this thread reaches the totals (MEM-10).
            euc_memory::flush_thread_counters();
            state = self.lock();
            // Together, so that whoever waited for the save finds its outcome.
            state.writing = None;
            state.ended.push(outcome);
            self.ended.notify_all();
        }
    }
}

/// Does captured saves, on a thread of its own or on the caller's. Dropping it finishes the saves
/// it still has.
#[derive(Default)]
pub(crate) struct SaveWriter {
    shared: Arc<Shared>,
    /// Started by the first save in the background.
    thread: Option<JoinHandle<()>>,
    /// The thread could not be started, and that was warned of.
    refused: bool,
}

impl SaveWriter {
    /// Queues `save`, or does it on this thread when `background` is false or no thread starts.
    pub fn submit(&mut self, save: Captured, background: bool) {
        if !background || !self.start() {
            // After what is queued, so that a pool swapped in play cannot reorder a slot.
            self.wait_all();
            let outcome = save.finish();
            self.shared.lock().ended.push(outcome);
            return;
        }
        let mut state = self.shared.lock();
        if state.len() >= MAX_WAITING {
            tracing::warn!(
                target: "euc.gameplay",
                waiting = state.len(),
                "saves are asked for faster than the storage writes them: the tick waits for one"
            );
            drop(state);
            state = self.shared.wait_while(|s| s.len() >= MAX_WAITING);
        }
        state.queue.push_back(save);
        drop(state);
        self.shared.queued.notify_one();
    }

    /// Whether the thread runs, started now if need be.
    fn start(&mut self) -> bool {
        if self.thread.is_some() {
            return true;
        }
        if self.refused {
            return false;
        }
        let shared = Arc::clone(&self.shared);
        // Guarded, so that a stack overflow in a storage writes a crash report (KERN-42).
        let thread = euc_platform::spawn_guarded(
            std::thread::Builder::new().name("euc-saves".into()),
            move || shared.work(),
        );
        match thread {
            Ok(thread) => self.thread = Some(thread),
            Err(err) => {
                self.refused = true;
                tracing::warn!(
                    target: "euc.gameplay",
                    "no thread for saves ({err}): each is written in the tick that takes it"
                );
            }
        }
        self.thread.is_some()
    }

    /// Waits until every save of `slot` has ended.
    pub fn wait_slot(&self, slot: &str) {
        drop(self.shared.wait_while(|s| s.is_saving(slot)));
    }

    /// Waits until every save has ended.
    pub fn wait_all(&self) {
        drop(self.shared.wait_while(|s| s.len() > 0));
    }

    pub fn is_saving(&self, slot: &str) -> bool {
        self.shared.lock().is_saving(slot)
    }

    /// The outcomes since the last call, in the order the saves ended.
    pub fn collect(&self) -> Vec<SaveOutcome> {
        std::mem::take(&mut self.shared.lock().ended)
    }

    /// Threads that wait for a save to end.
    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.shared.lock().waiting
    }
}

impl Drop for SaveWriter {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.shared.lock().shutdown = true;
        self.shared.queued.notify_one();
        let _ = thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{persist, MemorySaveStorage, Saves};
    use euc_ecs::{World, WorldDesc};
    use euc_physics::{SimJobs, WorldTransform};

    /// Holds every write to a slot named `held…` until it is let go.
    #[derive(Default)]
    struct Held {
        slots: MemorySaveStorage,
        open: Mutex<bool>,
        opened: Condvar,
        /// Slots read while the writes were held.
        early: Mutex<Vec<String>>,
    }

    impl Held {
        fn set_open(&self, open: bool) {
            *self.open.lock().unwrap() = open;
            self.opened.notify_all();
        }
    }

    impl SaveStorage for Arc<Held> {
        fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), SaveError> {
            if slot.starts_with("held") {
                let shut = self.open.lock().unwrap();
                drop(self.opened.wait_while(shut, |open| !*open).unwrap());
            }
            self.slots.write(slot, bytes)
        }

        fn read(&self, slot: &str) -> Result<Vec<u8>, SaveError> {
            if !*self.open.lock().unwrap() {
                self.early.lock().unwrap().push(slot.to_string());
            }
            self.slots.read(slot)
        }
    }

    fn world() -> (World, Arc<Held>) {
        let mut world = World::new(WorldDesc::default());
        let storage = Arc::new(Held::default());
        let mut saves = Saves::new(Arc::clone(&storage));
        saves.autosave_interval_secs = 0.0;
        world.insert_resource(saves);
        world.insert_resource(SimJobs::new(1));
        let pawn = world.spawn();
        world.insert(pawn, WorldTransform::default()).unwrap();
        persist(&mut world, pawn).unwrap();
        (world, storage)
    }

    fn saves(world: &mut World) -> &mut Saves {
        world.resource_mut::<Saves>().unwrap()
    }

    /// Asks for a save of `slot` whose playtime is `marker`, in a tick of its own.
    fn save(world: &mut World, slot: &str, marker: f64) -> SaveTicket {
        saves(world).playtime_secs = marker;
        let ticket = saves(world).request_save(slot, SaveKind::Manual);
        Saves::run(world, 0.0, false);
        ticket
    }

    /// Runs `f`, which has to wait for a held save, and lets the writes go once a thread waits
    /// or `f` has ended without waiting. Gives whether it waited.
    fn waits<T>(world: &mut World, storage: &Held, f: impl FnOnce(&mut World) -> T) -> (bool, T) {
        let shared = Arc::clone(&saves(world).writer.shared);
        let ended = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let watch = scope.spawn(|| loop {
                let done = ended.load(std::sync::atomic::Ordering::Acquire);
                let waiting = shared.lock().waiting > 0;
                if waiting || done {
                    storage.set_open(true);
                    return waiting;
                }
                std::thread::yield_now();
            });
            let out = f(world);
            ended.store(true, std::sync::atomic::Ordering::Release);
            (watch.join().unwrap(), out)
        })
    }

    fn playtime(world: &World, slot: &str) -> f64 {
        let saves = world.resource::<Saves>().unwrap();
        let game = saves.codec.decode(&saves.read_slot(slot).unwrap());
        game.unwrap().header.playtime_secs
    }

    #[test]
    fn a_load_waits_for_its_slot() {
        let ways: [fn(&mut World) -> f64; 3] = [
            |world| {
                saves(world).request_load("held");
                Saves::run(world, 0.0, false);
                saves(world).playtime_secs
            },
            |world| {
                Saves::load_now(world, "held").unwrap();
                saves(world).playtime_secs
            },
            |world| playtime(world, "held"),
        ];
        for (i, way) in ways.into_iter().enumerate() {
            let (mut world, storage) = world();
            let ticket = save(&mut world, "held", 7.0);
            saves(&mut world).playtime_secs = 99.0;
            let (waited, loaded) = waits(&mut world, &storage, way);
            assert!(waited, "way {i}");
            assert_eq!(loaded, 7.0, "way {i}");
            assert_eq!(*storage.early.lock().unwrap(), [""; 0], "way {i}");
            // The save's outcome is there, and before the load's.
            let outcomes = saves(&mut world).take_outcomes();
            assert_eq!(outcomes[0].ticket, ticket);
            assert!(outcomes.iter().all(|o| o.result.is_ok()));
            assert_eq!(outcomes.len(), if i == 0 { 2 } else { 1 });
        }
    }

    #[test]
    fn a_load_of_another_slot_does_not_wait() {
        let (mut world, storage) = world();
        Saves::save_now(&world, "free", SaveKind::Manual).unwrap();
        save(&mut world, "held", 7.0);
        let (waited, loaded) = waits(&mut world, &storage, |w| Saves::load_now(w, "free"));
        assert_eq!((waited, loaded), (false, Ok(())));
        assert_eq!(*storage.early.lock().unwrap(), ["free"]);
    }

    #[test]
    fn save_now_waits_and_then_writes() {
        let (mut world, storage) = world();
        save(&mut world, "held", 7.0);
        saves(&mut world).playtime_secs = 8.0;
        let (waited, saved) = waits(&mut world, &storage, |w| {
            Saves::save_now(w, "held", SaveKind::Manual)
        });
        assert_eq!((waited, saved), (true, Ok(())));
        assert_eq!(playtime(&world, "held"), 8.0);
    }

    #[test]
    fn a_fifth_save_waits_for_the_first() {
        let (mut world, storage) = world();
        let mut tickets: Vec<_> = (0..MAX_WAITING)
            .map(|i| save(&mut world, &format!("held{i}"), i as f64))
            .collect();
        assert_eq!(saves(&mut world).writer.waiting(), 0);
        assert_eq!(saves(&mut world).writer.shared.lock().len(), MAX_WAITING);
        let (waited, last) = waits(&mut world, &storage, |w| {
            let ticket = save(w, "held4", 4.0);
            assert!(saves(w).writer.shared.lock().len() <= MAX_WAITING);
            ticket
        });
        assert!(waited);
        tickets.push(last);
        saves(&mut world).finish();
        let outcomes = saves(&mut world).take_outcomes();
        let ended: Vec<_> = outcomes.iter().map(|o| o.ticket).collect();
        assert_eq!(ended, tickets);
        for i in 0..=MAX_WAITING {
            assert_eq!(playtime(&world, &format!("held{i}")), i as f64);
        }
    }

    #[test]
    fn an_inline_save_comes_after_what_is_queued() {
        let (mut world, storage) = world();
        let first = save(&mut world, "held", 7.0);
        // The game goes over to a pool without workers.
        world.insert_resource(SimJobs::new(0));
        let (waited, second) = waits(&mut world, &storage, |w| save(w, "held", 8.0));
        assert!(waited);
        let outcomes = saves(&mut world).take_outcomes();
        let ended: Vec<_> = outcomes.iter().map(|o| o.ticket).collect();
        assert_eq!(ended, [first, second]);
        assert_eq!(playtime(&world, "held"), 8.0);
    }
}
