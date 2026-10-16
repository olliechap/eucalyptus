//! Fine-grained reactivity: signals, memos and effects with dependency tracking.
//!
//! Reading a signal inside a tracked scope (a memo, an effect, or a UI binding) records it.
//! Writing a signal bumps its version and marks it changed; the UI re-evaluates only the
//! bindings that read it. Memos cache their value until a signal they read changes.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::marker::PhantomData;
use std::rc::Rc;

/// A source value.
pub struct Signal<T> {
    id: u32,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Signal<T> {}

impl<T> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T> std::fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Signal({})", self.id)
    }
}

/// A cached value derived from signals.
pub struct Memo<T> {
    id: u32,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for Memo<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Memo<T> {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EffectId(u32);

type MemoFn = Rc<dyn Fn(&ReactiveCx) -> Box<dyn Any>>;

struct MemoCache {
    value: Rc<dyn Any>,
    deps: Vec<(u32, u64)>,
}

type EffectFn = Box<dyn FnMut(&mut ReactiveCx)>;

struct EffectSlot {
    run: Option<EffectFn>,
    deps: Vec<(u32, u64)>,
    ran: bool,
}

/// The reactive runtime. One per UI thread.
#[derive(Default)]
pub struct ReactiveCx {
    values: Vec<Box<dyn Any>>,
    versions: Vec<u64>,
    changed: BTreeSet<u32>,
    memos: Vec<MemoFn>,
    memo_cache: RefCell<HashMap<u32, MemoCache>>,
    effects: Vec<EffectSlot>,
    tracking: RefCell<Vec<Vec<u32>>>,
}

/// Effects re-run at most this many rounds per flush, so a feedback loop cannot hang a frame.
const EFFECT_ROUNDS: usize = 16;

impl<T: Clone + PartialEq + 'static> Signal<T> {
    /// The value, recorded as a dependency of the current tracked scope.
    pub fn get(&self, cx: &ReactiveCx) -> T {
        cx.read(self.id);
        cx.values[self.id as usize]
            .downcast_ref::<T>()
            .cloned()
            .expect("a signal keeps the type it was created with")
    }

    /// Sets the value. Equal values change nothing.
    pub fn set(&self, cx: &mut ReactiveCx, value: T) {
        let slot = &mut cx.values[self.id as usize];
        if slot.downcast_ref::<T>() == Some(&value) {
            return;
        }
        *slot = Box::new(value);
        cx.versions[self.id as usize] += 1;
        cx.changed.insert(self.id);
    }

    /// Changes the value in place.
    pub fn update(&self, cx: &mut ReactiveCx, f: impl FnOnce(&mut T)) {
        let mut value = self.get_untracked(cx);
        f(&mut value);
        self.set(cx, value);
    }

    /// The value, not recorded as a dependency.
    pub fn get_untracked(&self, cx: &ReactiveCx) -> T {
        cx.values[self.id as usize]
            .downcast_ref::<T>()
            .cloned()
            .expect("a signal keeps the type it was created with")
    }

    pub fn id(&self) -> u32 {
        self.id
    }
}

impl<T: Clone + 'static> Memo<T> {
    /// The cached value, recomputed only when a signal it read has changed.
    pub fn get(&self, cx: &ReactiveCx) -> T {
        let value = cx.memo_value(self.id);
        value
            .downcast_ref::<T>()
            .cloned()
            .expect("a memo keeps the type it was created with")
    }
}

impl ReactiveCx {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn signal<T: Clone + PartialEq + 'static>(&mut self, value: T) -> Signal<T> {
        let id = self.values.len() as u32;
        self.values.push(Box::new(value));
        self.versions.push(0);
        Signal {
            id,
            _t: PhantomData,
        }
    }

    pub fn memo<T: Clone + 'static>(&mut self, f: impl Fn(&ReactiveCx) -> T + 'static) -> Memo<T> {
        let id = self.memos.len() as u32;
        self.memos.push(Rc::new(move |cx: &ReactiveCx| {
            Box::new(f(cx)) as Box<dyn Any>
        }));
        Memo {
            id,
            _t: PhantomData,
        }
    }

    /// Registers an effect. It runs on the next [`ReactiveCx::run_effects`] and again whenever
    /// a signal it read changes.
    pub fn effect(&mut self, f: impl FnMut(&mut ReactiveCx) + 'static) -> EffectId {
        let id = EffectId(self.effects.len() as u32);
        self.effects.push(EffectSlot {
            run: Some(Box::new(f)),
            deps: Vec::new(),
            ran: false,
        });
        id
    }

    /// Runs effects whose dependencies changed, until nothing changes or the round limit.
    pub fn run_effects(&mut self) {
        for _ in 0..EFFECT_ROUNDS {
            let mut ran_any = false;
            for i in 0..self.effects.len() {
                let stale = {
                    let slot = &self.effects[i];
                    !slot.ran
                        || slot
                            .deps
                            .iter()
                            .any(|(id, v)| self.versions[*id as usize] != *v)
                };
                if !stale {
                    continue;
                }
                let Some(mut run) = self.effects[i].run.take() else {
                    continue;
                };
                self.tracking.borrow_mut().push(Vec::new());
                run(self);
                let deps = self.tracking.borrow_mut().pop().unwrap_or_default();
                let slot = &mut self.effects[i];
                slot.deps = deps
                    .into_iter()
                    .map(|id| (id, self.versions[id as usize]))
                    .collect();
                slot.run = Some(run);
                slot.ran = true;
                ran_any = true;
            }
            if !ran_any {
                break;
            }
        }
    }

    /// Runs `f` and returns the signals it read.
    pub fn track<R>(&self, f: impl FnOnce(&ReactiveCx) -> R) -> (R, Vec<u32>) {
        self.tracking.borrow_mut().push(Vec::new());
        let out = f(self);
        let mut deps = self.tracking.borrow_mut().pop().unwrap_or_default();
        deps.sort_unstable();
        deps.dedup();
        (out, deps)
    }

    /// Signals written since the last call.
    pub fn take_changed(&mut self) -> BTreeSet<u32> {
        std::mem::take(&mut self.changed)
    }

    /// True if any signal changed since the last [`ReactiveCx::take_changed`].
    pub fn has_changes(&self) -> bool {
        !self.changed.is_empty()
    }

    fn read(&self, id: u32) {
        if let Some(scope) = self.tracking.borrow_mut().last_mut() {
            scope.push(id);
        }
    }

    fn memo_value(&self, id: u32) -> Rc<dyn Any> {
        let cached = {
            let cache = self.memo_cache.borrow();
            cache.get(&id).and_then(|c| {
                c.deps
                    .iter()
                    .all(|(dep, v)| self.versions[*dep as usize] == *v)
                    .then(|| (Rc::clone(&c.value), c.deps.clone()))
            })
        };
        if let Some((value, deps)) = cached {
            for (dep, _) in deps {
                self.read(dep);
            }
            return value;
        }
        let f = Rc::clone(&self.memos[id as usize]);
        self.tracking.borrow_mut().push(Vec::new());
        let value: Rc<dyn Any> = Rc::from(f(self));
        let mut deps = self.tracking.borrow_mut().pop().unwrap_or_default();
        deps.sort_unstable();
        deps.dedup();
        for dep in &deps {
            self.read(*dep);
        }
        self.memo_cache.borrow_mut().insert(
            id,
            MemoCache {
                value: Rc::clone(&value),
                deps: deps
                    .into_iter()
                    .map(|d| (d, self.versions[d as usize]))
                    .collect(),
            },
        );
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn memos_cache_and_effects_follow_their_signals() {
        let mut cx = ReactiveCx::new();
        let ammo = cx.signal(30u32);
        let reserve = cx.signal(90u32);
        let runs = Rc::new(Cell::new(0));
        let r = Rc::clone(&runs);
        let text = cx.memo(move |cx| {
            r.set(r.get() + 1);
            format!("{}/{}", ammo.get(cx), reserve.get(cx))
        });
        assert_eq!(text.get(&cx), "30/90");
        assert_eq!(text.get(&cx), "30/90");
        assert_eq!(runs.get(), 1, "cached");
        ammo.set(&mut cx, 29);
        assert_eq!(text.get(&cx), "29/90");
        assert_eq!(runs.get(), 2);
        ammo.set(&mut cx, 29);
        assert_eq!(cx.take_changed().len(), 1, "an equal write is not a change");

        // A tracked scope that reads the memo depends on the memo's signals.
        let (_, deps) = cx.track(|cx| text.get(cx));
        assert_eq!(deps, vec![ammo.id(), reserve.id()]);

        let low = cx.signal(false);
        cx.effect(move |cx| {
            let v = ammo.get(cx) < 10;
            low.set(cx, v);
        });
        cx.run_effects();
        assert!(!low.get(&cx));
        ammo.set(&mut cx, 5);
        cx.run_effects();
        assert!(low.get(&cx));
    }
}
