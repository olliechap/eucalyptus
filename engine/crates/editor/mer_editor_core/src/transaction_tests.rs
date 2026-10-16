//! Transaction manager tests: undo and redo against a model, merging, groups, review, remote
//! changes from other participants, and the undo memory.

use mer_reflect::{Patch, Value};

use crate::ids::{Author, DocumentId, TxId};
use crate::journal::Journal;
use crate::store::MemoryStore;
use crate::transaction::*;
use crate::EditorError;

fn doc() -> DocumentId {
    DocumentId::new("level")
}

fn target(n: u64) -> TxTarget {
    TxTarget::Entity {
        entity: n,
        component: "Light".into(),
    }
}

fn store(targets: u64) -> MemoryStore {
    let mut store = MemoryStore::new();
    for n in 0..targets {
        store.values.insert(target(n), Value::I64(0));
    }
    store
}

/// Writes `value` and commits the change, the way a command does. `None` when nothing changed.
fn set(
    manager: &mut TransactionManager,
    store: &mut MemoryStore,
    who: &Author,
    at: &TxTarget,
    value: i64,
    key: Option<u64>,
) -> Option<TxId> {
    let before = store.read(at).unwrap();
    let after = Value::I64(value);
    if before == after {
        return None;
    }
    store.write(at, after.clone()).unwrap();
    let mut tx = manager.begin(format!("Set {at}"), who.clone(), doc());
    tx.push(TxOp::Patch {
        target: at.clone(),
        forward: Patch::diff(&before, &after),
        inverse: Patch::diff(&after, &before),
    });
    if let Some(key) = key {
        tx = tx.merge_key(key);
    }
    Some(tx.commit().unwrap())
}

/// A small deterministic random source, so failures replay.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn random_edits_undo_and_redo_match_a_model_exactly() {
    let me = Author::local("Sam");
    for seed in 1..=60u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let (clock, at) = Clock::manual(1_000);
        let mut manager = TransactionManager::new();
        manager.set_clock(clock);
        let mut store = store(3);
        // The model: the state before each undo step with the step's merge key and last time,
        // and the states the redo stack would restore.
        let mut undo: Vec<(MemoryStore, Option<u64>, u64)> = Vec::new();
        let mut redo: Vec<MemoryStore> = Vec::new();
        for _ in 0..200 {
            at.fetch_add(rng.below(400), std::sync::atomic::Ordering::Relaxed);
            let now = at.load(std::sync::atomic::Ordering::Relaxed);
            match rng.below(10) {
                0..=5 => {
                    let t = target(rng.below(3));
                    let value = rng.below(5) as i64;
                    let key = (rng.below(2) == 0).then(|| rng.below(2));
                    let before = store.clone();
                    if store.read(&t).unwrap() == Value::I64(value) {
                        continue;
                    }
                    let merges = key.is_some()
                        && redo.is_empty()
                        && undo
                            .last()
                            .is_some_and(|(_, k, last)| *k == key && now - last <= 500);
                    set(&mut manager, &mut store, &me, &t, value, key).unwrap();
                    if merges {
                        if let Some(top) = undo.last_mut() {
                            top.2 = now;
                        }
                    } else {
                        undo.push((before, key, now));
                        redo.clear();
                    }
                }
                6..=7 => {
                    let current = store.clone();
                    let result = manager.undo(&doc(), me.id, &mut store);
                    match undo.pop() {
                        Some((before, _, _)) => {
                            assert!(matches!(result, Ok(UndoOutcome::Applied(_))), "seed {seed}");
                            redo.push(current);
                            assert_eq!(
                                store, before,
                                "undo restores the exact values, seed {seed}"
                            );
                        }
                        None => assert_eq!(result, Err(EditorError::NothingToUndo(doc()))),
                    }
                }
                _ => {
                    let before = store.clone();
                    let result = manager.redo(&doc(), me.id, &mut store);
                    match redo.pop() {
                        Some(after) => {
                            assert!(matches!(result, Ok(UndoOutcome::Applied(_))), "seed {seed}");
                            assert_eq!(store, after, "redo restores the exact values, seed {seed}");
                            // The step goes back on the undo stack; it no longer merges.
                            undo.push((before, None, 0));
                        }
                        None => assert_eq!(result, Err(EditorError::NothingToRedo(doc()))),
                    }
                }
            }
        }
        // Undo everything: back to the start.
        while manager.undo(&doc(), me.id, &mut store).is_ok() {}
        assert_eq!(store, self::store(3), "seed {seed}");
    }
}

#[test]
fn a_drag_within_the_merge_window_is_one_step() {
    let me = Author::local("Sam");
    let (clock, at) = Clock::manual(0);
    let mut manager = TransactionManager::new();
    manager.set_clock(clock);
    let mut store = store(1);
    let first = set(&mut manager, &mut store, &me, &target(0), 1, Some(7)).unwrap();
    for value in 2..=10 {
        at.fetch_add(100, std::sync::atomic::Ordering::Relaxed);
        let id = set(&mut manager, &mut store, &me, &target(0), value, Some(7)).unwrap();
        assert_eq!(id, first, "merged into the first step");
    }
    let tx = manager.get(first).unwrap();
    assert_eq!(tx.merged, 9);
    assert_eq!(tx.ops.len(), 1, "sets on one target compact to one op");
    // A pause longer than the window starts a new step.
    at.fetch_add(501, std::sync::atomic::Ordering::Relaxed);
    let later = set(&mut manager, &mut store, &me, &target(0), 11, Some(7)).unwrap();
    assert_ne!(later, first);
    // A different key does not merge either.
    let other = set(&mut manager, &mut store, &me, &target(0), 12, Some(8)).unwrap();
    assert_ne!(other, later);
    manager.undo(&doc(), me.id, &mut store).unwrap();
    manager.undo(&doc(), me.id, &mut store).unwrap();
    assert_eq!(store.read(&target(0)).unwrap(), Value::I64(10));
    manager.undo(&doc(), me.id, &mut store).unwrap();
    assert_eq!(
        store.read(&target(0)).unwrap(),
        Value::I64(0),
        "one undo for the drag"
    );
    assert_eq!(manager.history(&HistoryFilter::default()).len(), 3);
}

#[test]
fn undo_is_author_scoped_and_conflicts_become_new_steps() {
    let me = Author::local("Sam");
    let agent = Author::agent("claude-code", None);
    let mut manager = TransactionManager::new();
    let mut store = store(2);
    set(&mut manager, &mut store, &me, &target(0), 1, None).unwrap();
    set(&mut manager, &mut store, &agent, &target(1), 5, None).unwrap();
    // My undo takes back my step only; the agent's value stays.
    let undone = manager.undo(&doc(), me.id, &mut store).unwrap();
    assert!(matches!(undone, UndoOutcome::Applied(_)));
    assert_eq!(store.read(&target(0)).unwrap(), Value::I64(0));
    assert_eq!(store.read(&target(1)).unwrap(), Value::I64(5));

    // The agent changes the value I changed: my undo becomes a new step that puts my old value
    // back, visible to everyone, and the agent's step stays in history as it was.
    let mine = set(&mut manager, &mut store, &me, &target(0), 2, None).unwrap();
    let theirs = set(&mut manager, &mut store, &agent, &target(0), 3, None).unwrap();
    let outcome = manager.undo(&doc(), me.id, &mut store).unwrap();
    let UndoOutcome::Replaced { original, new } = outcome else {
        panic!("expected a replacing step, got {outcome:?}");
    };
    assert_eq!(original, mine);
    assert_eq!(store.read(&target(0)).unwrap(), Value::I64(0));
    assert_eq!(manager.get(mine).unwrap().state, TxState::Superseded);
    assert_eq!(manager.get(new).unwrap().state, TxState::Permanent);
    assert_eq!(manager.get(new).unwrap().label, "Undo Set entity 0 Light");
    assert_eq!(manager.get(theirs).unwrap().state, TxState::Done);
    let history = manager.history(&HistoryFilter {
        author: Some(agent.id),
        ..HistoryFilter::default()
    });
    assert!(history.iter().all(|tx| tx.author == agent));
    assert_eq!(history.len(), 2);
}

#[test]
fn random_interleaving_never_reverts_another_authors_values() {
    let people = [
        Author::local("Sam"),
        Author::human("Ana"),
        Author::agent("claude-code", None),
    ];
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
        let mut manager = TransactionManager::new();
        let mut store = store(4);
        for _ in 0..150 {
            let who = &people[rng.below(3) as usize];
            match rng.below(6) {
                0..=2 => {
                    let t = target(rng.below(4));
                    set(&mut manager, &mut store, who, &t, rng.below(9) as i64, None);
                }
                3..=4 => {
                    let Some(next) = manager.next_undo(&doc(), who.id) else {
                        continue;
                    };
                    let touched: Vec<TxTarget> = next
                        .ops
                        .iter()
                        .filter_map(|op| match op {
                            TxOp::Patch { target, .. } => Some(target.clone()),
                            _ => None,
                        })
                        .collect();
                    let before = store.clone();
                    manager.undo(&doc(), who.id, &mut store).unwrap();
                    for n in 0..4 {
                        if !touched.contains(&target(n)) {
                            assert_eq!(
                                store.read(&target(n)).unwrap(),
                                before.read(&target(n)).unwrap(),
                                "an undo changed a value it never touched, seed {seed}"
                            );
                        }
                    }
                }
                _ => {
                    let _ = manager.redo(&doc(), who.id, &mut store);
                }
            }
        }
    }
}

#[test]
fn a_whole_agent_run_undoes_as_one_group() {
    let me = Author::local("Sam");
    let agent = Author::agent("claude-code", Some("lighting-1".into()));
    let mut manager = TransactionManager::new();
    let mut store = store(3);
    set(&mut manager, &mut store, &agent, &target(0), 4, None).unwrap();
    set(&mut manager, &mut store, &agent, &target(1), 5, None).unwrap();
    let last = set(&mut manager, &mut store, &agent, &target(0), 6, None).unwrap();
    let group = manager.get(last).unwrap().group.unwrap();
    assert_eq!(manager.group_for_run("lighting-1"), group);

    // A person changed a value the run changed: the group undo refuses and changes nothing.
    let mine = set(&mut manager, &mut store, &me, &target(1), 9, None).unwrap();
    let before = store.clone();
    let refused = manager.undo_group(group, &mut store);
    assert!(
        matches!(refused, Err(EditorError::Conflict(_))),
        "{refused:?}"
    );
    assert_eq!(store, before);

    manager.undo(&doc(), me.id, &mut store).unwrap();
    assert_eq!(manager.get(mine).unwrap().state, TxState::Undone);
    assert_eq!(manager.undo_group(group, &mut store), Ok(3));
    assert_eq!(store, self::store(3));
    assert!(
        manager.undo_group(group, &mut store).is_err(),
        "nothing left"
    );
}

#[test]
fn staged_work_waits_for_review() {
    let agent = Author::agent("claude-code", Some("run-9".into()));
    let mut manager = TransactionManager::new();
    let mut store = store(2);
    let stage = |manager: &mut TransactionManager, store: &mut MemoryStore, t: u64, v: i64| {
        let before = store.read(&target(t)).unwrap();
        store.write(&target(t), Value::I64(v)).unwrap();
        let mut tx = manager.begin("Agent edit", agent.clone(), doc()).staged();
        tx.push(TxOp::Patch {
            target: target(t),
            forward: Patch::diff(&before, &Value::I64(v)),
            inverse: Patch::diff(&Value::I64(v), &before),
        });
        tx.commit().unwrap()
    };
    let a = stage(&mut manager, &mut store, 0, 3);
    stage(&mut manager, &mut store, 1, 4);
    let groups = manager.staged_groups();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].transactions.len(), 2);
    let group = groups[0].group;
    assert_eq!(manager.get(a).unwrap().state, TxState::Staged);
    assert!(
        manager.next_undo(&doc(), agent.id).is_none(),
        "staged work is off the stacks"
    );
    assert_eq!(manager.staged_ops(group).len(), 2);

    // Rejecting takes it all back.
    assert_eq!(manager.reject(group, &mut store), Ok(2));
    assert_eq!(store, self::store(2));
    assert_eq!(manager.get(a).unwrap().state, TxState::Rejected);
    assert!(manager.staged_groups().is_empty());

    // Accepting puts it on the agent's undo stack.
    let b = stage(&mut manager, &mut store, 0, 7);
    let group = manager.get(b).unwrap().group.unwrap();
    assert_eq!(manager.accept(group), Ok(1));
    assert_eq!(manager.get(b).unwrap().state, TxState::Done);
    assert_eq!(manager.next_undo(&doc(), agent.id).map(|tx| tx.id), Some(b));
    assert!(manager.accept(group).is_err());
}

#[test]
fn remote_changes_are_recorded_off_the_stacks_and_block_a_plain_undo() {
    let me = Author::local("Sam");
    let mut manager = TransactionManager::new();
    let mut store = store(1);
    set(&mut manager, &mut store, &me, &target(0), 1, None).unwrap();
    let remote = Transaction::remote(
        "Set range",
        Author::human("Ana"),
        doc(),
        vec![TxOp::Patch {
            target: target(0),
            forward: Patch::diff(&Value::I64(1), &Value::I64(8)),
            inverse: Patch::diff(&Value::I64(8), &Value::I64(1)),
        }],
    );
    let id = manager.apply_remote(remote, &mut store).unwrap();
    assert!(manager.get(id).unwrap().remote);
    assert_eq!(store.read(&target(0)).unwrap(), Value::I64(8));
    let outcome = manager.undo(&doc(), me.id, &mut store).unwrap();
    assert!(
        matches!(outcome, UndoOutcome::Replaced { .. }),
        "{outcome:?}"
    );
    assert_eq!(store.read(&target(0)).unwrap(), Value::I64(0));
}

#[test]
fn the_undo_memory_drops_the_oldest_steps() {
    let me = Author::local("Sam");
    let mut manager = TransactionManager::new();
    let mut store = store(1);
    set(&mut manager, &mut store, &me, &target(0), 1, None).unwrap();
    let one_step = manager.used_bytes();
    manager.set_undo_budget_bytes(one_step * 3);
    for value in 2..=6 {
        set(&mut manager, &mut store, &me, &target(0), value, None).unwrap();
    }
    assert!(manager.used_bytes() <= one_step * 3);
    let mut undone = 0;
    while manager.undo(&doc(), me.id, &mut store).is_ok() {
        undone += 1;
    }
    assert_eq!(undone, 3);
    assert_eq!(store.read(&target(0)).unwrap(), Value::I64(3));
    let history = manager.history(&HistoryFilter::default());
    assert_eq!(history.len(), 6, "dropped steps stay in the history");
    assert!(history.iter().filter(|tx| tx.evicted).count() == 3);
}

#[test]
fn every_commit_and_undo_reaches_the_journal() {
    let me = Author::local("Sam");
    let dir = std::env::temp_dir().join(format!("mer_editor_core_tx_{}", std::process::id()));
    let path = dir.join("session.mtj");
    let mut manager = TransactionManager::new();
    manager.set_journal(Journal::at(&path));
    let mut store = store(1);
    set(&mut manager, &mut store, &me, &target(0), 1, None).unwrap();
    manager.undo(&doc(), me.id, &mut store).unwrap();
    manager.redo(&doc(), me.id, &mut store).unwrap();
    let read = Journal::read(&path).unwrap();
    let kinds: Vec<&str> = read.records.iter().map(|r| r.kind.as_str()).collect();
    assert_eq!(kinds, ["commit", "undo", "redo"]);
    assert_eq!(read.records[0].ops.len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_empty_transaction_is_refused() {
    let mut manager = TransactionManager::new();
    let result = manager.begin("Nothing", Author::local(""), doc()).commit();
    assert_eq!(result, Err(EditorError::NothingChanged));
}
