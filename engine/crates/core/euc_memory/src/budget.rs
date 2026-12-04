//! Tagged budgets and reservations on [`MemorySystem`], the pressure they add up to, and the
//! report of every tag.
//!
//! Pressure comes from two sources: a tag over its soft or hard budget, and the reserved total
//! against the platform limit set with [`MemorySystem::configure_pressure`]. Levels rise as
//! soon as a threshold is passed and fall only once usage drops a margin below it, so a value
//! hovering at a threshold does not flip the level every frame. A tag is at Hard once its
//! reservations reach its hard budget, or once a reservation is refused, until it next reserves
//! or releases (MEM-09), or until [`MemorySystem::end_frame`] has run for the hold's frames
//! (MEM-06). Subscribers added with [`MemorySystem::on_pressure`] hear each change, in order,
//! after every memory lock is released; a subscriber that panics is skipped.
//!
//! Pressure has a scope ([`PressureScope`]): the platform limit is `Global`, and each budgeted
//! tag is a scope of its own, with its own level and hysteresis, so a tag over its budget or
//! refused a reservation does not put any other scope at pressure. [`MemorySystem::pressure`]
//! and `on_pressure` report the worst level of any scope. [`MemorySystem::on_frame_pressure`]
//! subscribes to one scope and is called from [`MemorySystem::end_frame`], on the thread that
//! ends the frame, so such a subscriber never runs inside a `Drop` (MEM-06).

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{tag_stats, MemTag, MemoryError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryBudget {
    pub tag: MemTag,
    pub soft_bytes: u64,
    pub hard_bytes: u64,
}

/// One tag in a [`BudgetReport`]. A tag with no budget has zero soft and hard bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagReport {
    pub tag: MemTag,
    /// The tag whose budget also covers this one's ([`MemTag::parent`]).
    pub parent: Option<MemTag>,
    /// Reserved on [`MemorySystem`] for this tag itself; the platform total counts these bytes.
    pub reserved_bytes: u64,
    /// This tag's reserved bytes and every descendant's: what its budget and level count.
    pub subtree_bytes: u64,
    pub soft_bytes: u64,
    pub hard_bytes: u64,
    /// Its subtree at or over the hard budget, or refused a reservation since it, or a tag
    /// under it, last reserved or released: the rule that puts the tag at [`PressureLevel::Hard`].
    pub over_hard: bool,
    /// The level of the tag's own scope ([`PressureScope::Tag`]); `Ok` without a budget.
    pub level: PressureLevel,
    /// Live bytes [`EucAllocator`](crate::EucAllocator) has counted for the tag, as of the
    /// last flush. Shown beside the budget; it does not feed pressure yet.
    pub allocated_bytes: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BudgetReport {
    /// Every tag with a budget, a reservation or counted allocations, by tag id.
    pub tags: Vec<TagReport>,
    pub total_reserved_bytes: u64,
    /// 0 when no platform limit is set.
    pub platform_limit_bytes: u64,
    pub level: PressureLevel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PressureLevel {
    #[default]
    Ok,
    Soft,
    Hard,
    Critical,
}

/// Where the pressure thresholds sit against the platform limit, in percent. The defaults are
/// those of `mem.pressure_soft_pct`, `mem.pressure_hard_pct` and `mem.pressure_critical_pct`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PressureConfig {
    /// Total bytes the process may reserve; 0 leaves only tag budgets.
    pub platform_limit_bytes: u64,
    pub soft_pct: u8,
    pub hard_pct: u8,
    pub critical_pct: u8,
}

impl PressureConfig {
    /// The defaults, usable in a `const`.
    const DEFAULT: Self = Self {
        platform_limit_bytes: 0,
        soft_pct: 85,
        hard_pct: 92,
        critical_pct: 97,
    };
}

impl Default for PressureConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How far below a threshold usage must drop, in percent of the threshold, before the level
/// falls back past it.
pub const PRESSURE_HYSTERESIS_PCT: u64 = 5;

/// How many [`MemorySystem::end_frame`] calls a refused reservation reads as Hard for, when its
/// tag neither reserves nor releases meanwhile. The default of
/// `mem.pressure_refusal_hold_frames`; see [`MemorySystem::set_refusal_hold_frames`].
pub const REFUSAL_HOLD_FRAMES: u32 = 60;

/// What a pressure level is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PressureScope {
    /// Every reservation in the process against the platform limit.
    Global,
    /// One tag against its own budget, or refused a reservation.
    Tag(MemTag),
}

/// The level of one scope, as [`MemorySystem::on_frame_pressure`] subscribers hear it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryPressure {
    pub level: PressureLevel,
    pub scope: PressureScope,
    /// What the scope would shed to be under its soft threshold (its hard one when it has no
    /// soft), and at least what a refusal still held fell short by. 0 at `Ok`, and 0 while a
    /// level is only held by its hysteresis margin.
    pub over_by_bytes: u64,
}

/// A subscription from [`MemorySystem::on_pressure`] or [`MemorySystem::on_frame_pressure`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubscriptionId(u64);

type Callback = Arc<dyn Fn(PressureLevel) + Send + Sync>;
type FrameCallback = Arc<dyn Fn(MemoryPressure) + Send + Sync>;

/// A reservation that was refused and is still read as Hard.
#[derive(Clone, Copy)]
struct Refusal {
    /// [`MemoryState::frame`] when it was refused.
    frame: u64,
    /// How far past the hard budget the request would have gone.
    short_by: u64,
}

pub(crate) struct MemoryState {
    /// At most one budget per tag: [`MemorySystem::init`] keeps the first.
    budgets: Vec<MemoryBudget>,
    /// Each tag's own reservations.
    reserved: [u64; 256],
    /// Each tag's own reservations and every descendant's, which its budget covers.
    subtree: [u64; 256],
    /// Tags refused a reservation since they last reserved or released, and not yet decayed.
    refused: [Option<Refusal>; 256],
    pressure: PressureConfig,
    /// The worst level of any scope: what `pressure` and `on_pressure` report.
    level: PressureLevel,
    /// The level of [`PressureScope::Global`].
    global_level: PressureLevel,
    /// The level of each tag's scope; `Ok` for a tag with no budget.
    tag_levels: [PressureLevel; 256],
    /// Bumped on every level change, so deliveries can tell the newest.
    seq: u64,
    /// How many times [`MemorySystem::end_frame`] has run.
    frame: u64,
    /// How many frames a refusal is held for; at least 1.
    hold_frames: u32,
}

struct Subscribers {
    next: u64,
    list: Vec<(SubscriptionId, Callback)>,
    frame_list: Vec<(SubscriptionId, PressureScope, FrameCallback)>,
}

/// The level of every scope as frame subscribers last heard it. Held for the whole of
/// [`MemorySystem::end_frame`], callbacks included, so frames are delivered one at a time; it
/// is never taken anywhere else.
struct FrameLevels {
    global: PressureLevel,
    tags: [PressureLevel; 256],
}

static FRAME: Mutex<FrameLevels> = Mutex::new(FrameLevels {
    global: PressureLevel::Ok,
    tags: [PressureLevel::Ok; 256],
});

thread_local! {
    /// This thread is inside [`MemorySystem::end_frame`], so a callback's own call returns.
    static IN_FRAME: Cell<bool> = const { Cell::new(false) };
}

/// Level changes waiting to reach subscribers. Never held with the state lock, and never while
/// a callback runs, so a callback may reserve and release.
struct Delivery {
    /// The newest change not yet delivered.
    pending: Option<(u64, PressureLevel)>,
    /// The sequence number and level of the last change delivered.
    delivered: u64,
    last: PressureLevel,
    /// A thread is delivering; it picks up what others leave in `pending`.
    busy: bool,
}

static DELIVERY: Mutex<Delivery> = Mutex::new(Delivery {
    pending: None,
    delivered: 0,
    last: PressureLevel::Ok,
    busy: false,
});

/// The state, in the static itself rather than on the heap (SCRIPT-23): a plugin library links
/// its own copy of this crate, and a heap state its first reservation made would be leaked when
/// the library unloads, 10.5 KB a hot reload. A static is unmapped with the library.
static MEMORY: Mutex<MemoryState> = Mutex::new(MemoryState {
    budgets: Vec::new(),
    reserved: [0; 256],
    subtree: [0; 256],
    refused: [None; 256],
    pressure: PressureConfig::DEFAULT,
    level: PressureLevel::Ok,
    global_level: PressureLevel::Ok,
    tag_levels: [PressureLevel::Ok; 256],
    seq: 0,
    frame: 0,
    hold_frames: REFUSAL_HOLD_FRAMES,
});
static SUBSCRIBERS: Mutex<Subscribers> = Mutex::new(Subscribers {
    next: 1,
    list: Vec::new(),
    frame_list: Vec::new(),
});

/// One threshold's say in a scope's level: `up` once usage is past it, `down` while usage is
/// still inside its margin.
fn step(
    used: u64,
    threshold: u64,
    level: PressureLevel,
    up: &mut PressureLevel,
    down: &mut PressureLevel,
) {
    if threshold == 0 {
        return;
    }
    if used > threshold {
        *up = (*up).max(level);
    }
    let floor = threshold - threshold / 100 * PRESSURE_HYSTERESIS_PCT;
    if used > floor {
        *down = (*down).max(level);
    }
}

impl MemoryState {
    /// Settles the level of every scope for the current usage, each from the level it is at
    /// now, and returns the worst.
    fn evaluate(&mut self) -> PressureLevel {
        let mut worst = PressureLevel::Ok;
        for at in 0..self.budgets.len() {
            let (tag, soft, hard) = {
                let b = &self.budgets[at];
                (b.tag, b.soft_bytes, b.hard_bytes)
            };
            let id = usize::from(tag.0);
            let used = self.subtree[id];
            let (mut up, mut down) = (PressureLevel::Ok, PressureLevel::Ok);
            step(used, soft, PressureLevel::Soft, &mut up, &mut down);
            step(used, hard, PressureLevel::Hard, &mut up, &mut down);
            // Reservations never pass the hard budget, so reaching it, or being refused, is Hard.
            if self.over_hard(tag, hard) {
                up = up.max(PressureLevel::Hard);
                down = down.max(PressureLevel::Hard);
            }
            // Rise to `up` at once; fall only as far as `down` allows.
            let level = self.tag_levels[id].max(up).min(down);
            self.tag_levels[id] = level;
            worst = worst.max(level);
        }
        let (mut up, mut down) = (PressureLevel::Ok, PressureLevel::Ok);
        let limit = self.pressure.platform_limit_bytes;
        if limit > 0 {
            let total: u64 = self.reserved.iter().sum();
            let at = |pct: u8| limit / 100 * u64::from(pct);
            for (pct, level) in [
                (self.pressure.soft_pct, PressureLevel::Soft),
                (self.pressure.hard_pct, PressureLevel::Hard),
                (self.pressure.critical_pct, PressureLevel::Critical),
            ] {
                step(total, at(pct), level, &mut up, &mut down);
            }
        }
        self.global_level = self.global_level.max(up).min(down);
        worst.max(self.global_level)
    }

    /// At or over its hard budget, or refused since it last reserved or released and not yet
    /// decayed.
    fn over_hard(&self, tag: MemTag, hard_bytes: u64) -> bool {
        let id = usize::from(tag.0);
        (hard_bytes > 0 && self.subtree[id] >= hard_bytes) || self.refused[id].is_some()
    }

    /// One scope as it stands. Levels are settled by every call that changes usage.
    fn scope(&self, scope: PressureScope) -> MemoryPressure {
        let (level, over) = match scope {
            PressureScope::Global => {
                let limit = self.pressure.platform_limit_bytes;
                let soft = limit / 100 * u64::from(self.pressure.soft_pct);
                let total: u64 = self.reserved.iter().sum();
                (self.global_level, total.saturating_sub(soft))
            }
            PressureScope::Tag(tag) => {
                let id = usize::from(tag.0);
                let threshold = self
                    .budgets
                    .iter()
                    .find(|b| b.tag == tag)
                    .map_or(u64::MAX, |b| {
                        if b.soft_bytes > 0 {
                            b.soft_bytes
                        } else {
                            b.hard_bytes
                        }
                    });
                let short_by = self.refused[id].map_or(0, |r| r.short_by);
                (
                    self.tag_levels[id],
                    self.subtree[id].saturating_sub(threshold).max(short_by),
                )
            }
        };
        MemoryPressure {
            level,
            scope,
            over_by_bytes: if level == PressureLevel::Ok { 0 } else { over },
        }
    }
}

/// The tag and each of its ancestors, nearest first. A parent is registered before its child,
/// so the chain ends; the bound is for a registry that is somehow not a tree.
fn ancestry(tag: MemTag) -> impl Iterator<Item = MemTag> {
    std::iter::successors(Some(tag), |t| t.parent()).take(256)
}

/// Process-wide reservations per tag. Works before [`MemorySystem::init`]: with no budgets
/// set, every reservation succeeds and is still counted.
pub struct MemorySystem;

impl MemorySystem {
    pub(crate) fn state() -> MutexGuard<'static, MemoryState> {
        MEMORY.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Re-evaluates the level under the state lock, and tells subscribers of a change once the
    /// lock is released.
    fn settle(mut state: MutexGuard<'static, MemoryState>) -> PressureLevel {
        let level = state.evaluate();
        let change = (level != state.level).then(|| {
            state.level = level;
            state.seq += 1;
            state.seq
        });
        drop(state);
        if let Some(seq) = change {
            Self::deliver(seq, level);
        }
        level
    }

    /// Hands a change to subscribers in order, coalescing. The first thread in delivers; a change another
    /// thread makes meanwhile, or a callback makes, waits in `pending` and is delivered next,
    /// and an older one than the last delivered, or one back at the level last heard, is dropped,
    /// so subscribers always end on the newest level and each call is a change.
    fn deliver(seq: u64, level: PressureLevel) {
        let lock = || DELIVERY.lock().unwrap_or_else(PoisonError::into_inner);
        let mut delivery = lock();
        if delivery.pending.is_none_or(|(newest, _)| newest < seq) {
            delivery.pending = Some((seq, level));
        }
        if delivery.busy {
            return;
        }
        delivery.busy = true;
        loop {
            let Some((seq, level)) = delivery.pending.take() else {
                delivery.busy = false;
                return;
            };
            // An older change is dropped. A change back at the level last heard is dropped too,
            // but still counts as delivered, so an older one still on its way cannot follow it.
            if seq <= delivery.delivered {
                continue;
            }
            delivery.delivered = seq;
            if level == delivery.last {
                continue;
            }
            delivery.last = level;
            drop(delivery);
            let callbacks: Vec<Callback> = SUBSCRIBERS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .list
                .iter()
                .map(|(_, f)| Arc::clone(f))
                .collect();
            for f in callbacks {
                // `release` runs from drops, so a panic here must not unwind through it.
                let _ = catch_unwind(AssertUnwindSafe(|| f(level)));
            }
            delivery = lock();
        }
    }

    /// Replace the budgets. Live reservations are kept, so a new hard budget counts what is
    /// already reserved; refusals are forgotten with the old budgets. A tag listed twice keeps
    /// its first budget. A tag's budget covers its subtree: its own reservations and those of
    /// every tag under it ([`MemTag::parent`]).
    pub fn init(budgets: Vec<MemoryBudget>) {
        let state = Self::state();
        Self::set_budgets(state, budgets, None, None);
    }

    /// Replaces the budgets, and the pressure thresholds and refusal hold when given, under one
    /// lock, then settles: [`init`](Self::init) and [`configure`](Self::configure).
    pub(crate) fn set_budgets(
        mut state: MutexGuard<'static, MemoryState>,
        mut budgets: Vec<MemoryBudget>,
        pressure: Option<PressureConfig>,
        hold_frames: Option<u32>,
    ) {
        let mut listed = [false; 256];
        budgets.retain(|b| !std::mem::replace(&mut listed[usize::from(b.tag.0)], true));
        if let Some(pressure) = pressure {
            state.pressure = pressure;
        }
        if let Some(frames) = hold_frames {
            state.hold_frames = frames.max(1);
        }
        state.budgets = budgets;
        state.refused.fill(None);
        // A tag that lost its budget has no scope of its own any more.
        for (level, listed) in state.tag_levels.iter_mut().zip(listed) {
            if !listed {
                *level = PressureLevel::Ok;
            }
        }
        Self::settle(state);
    }

    /// Sets the platform limit and thresholds the reserved total is measured against.
    pub fn configure_pressure(config: PressureConfig) {
        let mut state = Self::state();
        state.pressure = config;
        Self::settle(state);
    }

    /// Reserves `bytes` for `tag`, or refuses past its hard budget. A refusal reads as Hard
    /// for the tag until it next reserves or releases, or until [`end_frame`](Self::end_frame)
    /// has run for the hold's frames, and subscribers hear it, unless `bytes` alone is more
    /// than the whole budget: no shedding could make that fit, so it is the caller's error, not
    /// pressure.
    pub fn try_reserve(tag: MemTag, bytes: u64) -> Result<(), MemoryError> {
        Self::reserve_inner(tag, bytes, true)
    }

    /// As [`try_reserve`](Self::try_reserve), but a refusal changes nothing: for a speculative
    /// reservation the caller follows with a smaller one, such as a `VirtualRange` step (MEM-11).
    pub(crate) fn try_reserve_quiet(tag: MemTag, bytes: u64) -> Result<(), MemoryError> {
        Self::reserve_inner(tag, bytes, false)
    }

    fn reserve_inner(tag: MemTag, bytes: u64, latch: bool) -> Result<(), MemoryError> {
        let mut state = Self::state();
        // The tag's own budget first, then each ancestor's: each covers its whole subtree.
        for at in ancestry(tag) {
            let Some(hard) = state
                .budgets
                .iter()
                .find(|b| b.tag == at)
                .map(|b| b.hard_bytes)
            else {
                continue;
            };
            let wanted = state.subtree[usize::from(at.0)].saturating_add(bytes);
            if wanted > hard {
                // The refusal is a hard breach of that tag's own scope: it reads Hard until it,
                // or a tag under it, next reserves or releases, or the hold runs out, and
                // subscribers hear it.
                if latch && bytes <= hard {
                    state.refused[usize::from(at.0)] = Some(Refusal {
                        frame: state.frame,
                        short_by: wanted - hard,
                    });
                    Self::settle(state);
                }
                return Err(MemoryError::OutOfMemory {
                    tag: at.name(),
                    needed: usize::try_from(wanted).unwrap_or(usize::MAX),
                    available: usize::try_from(hard).unwrap_or(usize::MAX),
                });
            }
        }
        let id = usize::from(tag.0);
        state.reserved[id] = state.reserved[id].saturating_add(bytes);
        for at in ancestry(tag) {
            let at = usize::from(at.0);
            state.subtree[at] = state.subtree[at].saturating_add(bytes);
            state.refused[at] = None;
        }
        Self::settle(state);
        Ok(())
    }

    pub fn release(tag: MemTag, bytes: u64) {
        let mut state = Self::state();
        let id = usize::from(tag.0);
        // Never more than the tag holds, so its ancestors' subtrees stay their children's sum.
        let bytes = bytes.min(state.reserved[id]);
        state.reserved[id] -= bytes;
        for at in ancestry(tag) {
            let at = usize::from(at.0);
            state.subtree[at] = state.subtree[at].saturating_sub(bytes);
            state.refused[at] = None;
        }
        Self::settle(state);
    }

    /// Bytes reserved for `tag` now, with or without a budget.
    pub fn reserved_bytes(tag: MemTag) -> u64 {
        Self::state().reserved[usize::from(tag.0)]
    }

    /// Every tag with a budget, a reservation or counted allocations, and the pressure level.
    pub fn report() -> BudgetReport {
        let state = Self::state();
        let mut tags = Vec::new();
        for id in 0..=u8::MAX {
            let tag = MemTag(id);
            let reserved_bytes = state.reserved[usize::from(id)];
            let subtree_bytes = state.subtree[usize::from(id)];
            let budget = state.budgets.iter().find(|b| b.tag == tag);
            let allocated_bytes = tag_stats(tag).live_bytes;
            if subtree_bytes == 0 && budget.is_none() && allocated_bytes == 0 {
                continue;
            }
            let (soft_bytes, hard_bytes) = budget.map_or((0, 0), |b| (b.soft_bytes, b.hard_bytes));
            tags.push(TagReport {
                tag,
                parent: tag.parent(),
                reserved_bytes,
                subtree_bytes,
                soft_bytes,
                hard_bytes,
                over_hard: budget.is_some_and(|b| state.over_hard(tag, b.hard_bytes)),
                level: state.tag_levels[usize::from(id)],
                allocated_bytes,
            });
        }
        BudgetReport {
            tags,
            total_reserved_bytes: state.reserved.iter().sum(),
            platform_limit_bytes: state.pressure.platform_limit_bytes,
            level: state.level,
        }
    }

    /// The pressure level now: the worst of any scope.
    pub fn pressure() -> PressureLevel {
        Self::settle(Self::state())
    }

    /// One scope's level now: the platform limit's, or one tag's.
    pub fn scope_pressure(scope: PressureScope) -> MemoryPressure {
        Self::state().scope(scope)
    }

    /// How many times [`end_frame`](Self::end_frame) has run.
    pub fn frame() -> u64 {
        Self::state().frame
    }

    /// How many [`end_frame`](Self::end_frame) calls a refusal reads as Hard for when its tag
    /// neither reserves nor releases; at least 1, so a frame subscriber always hears it.
    /// [`REFUSAL_HOLD_FRAMES`] until set.
    pub fn set_refusal_hold_frames(frames: u32) {
        Self::state().hold_frames = frames.max(1);
    }

    /// The frame-driven evaluation: whoever owns the process's frame calls it once a frame.
    ///
    /// It drops each refusal that has been read as Hard for the hold's frames, counts the
    /// frame, settles every scope, and then calls each [`on_frame_pressure`](Self::on_frame_pressure)
    /// subscriber whose scope changed level since the last frame, on this thread and with no
    /// memory lock held. `on_pressure` subscribers hear a change it makes as they hear any
    /// other. Returns the worst level of any scope.
    ///
    /// Frames are delivered one at a time: a second thread's call waits for the first. A
    /// subscriber that calls it gets the level back and no frame is counted.
    pub fn end_frame() -> PressureLevel {
        if IN_FRAME.get() {
            return Self::pressure();
        }
        /// Clears the flag on the way out, also when a callback panics past `catch_unwind`.
        struct InFrame;
        impl Drop for InFrame {
            fn drop(&mut self) {
                IN_FRAME.set(false);
            }
        }
        let mut heard = FRAME.lock().unwrap_or_else(PoisonError::into_inner);
        IN_FRAME.set(true);
        let _in_frame = InFrame;

        let mut state = Self::state();
        let (frame, hold) = (state.frame, u64::from(state.hold_frames));
        for refusal in &mut state.refused {
            if refusal.is_some_and(|r| frame - r.frame >= hold) {
                *refusal = None;
            }
        }
        state.frame += 1;
        let level = state.evaluate();
        let change = (level != state.level).then(|| {
            state.level = level;
            state.seq += 1;
            state.seq
        });
        let mut events = Vec::new();
        if state.global_level != heard.global {
            heard.global = state.global_level;
            events.push(state.scope(PressureScope::Global));
        }
        for id in 0..=u8::MAX {
            let level = state.tag_levels[usize::from(id)];
            if level != heard.tags[usize::from(id)] {
                heard.tags[usize::from(id)] = level;
                events.push(state.scope(PressureScope::Tag(MemTag(id))));
            }
        }
        drop(state);
        if let Some(seq) = change {
            Self::deliver(seq, level);
        }
        if !events.is_empty() {
            let callbacks: Vec<(PressureScope, FrameCallback)> = SUBSCRIBERS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .frame_list
                .iter()
                .map(|(_, scope, f)| (*scope, Arc::clone(f)))
                .collect();
            for event in events {
                for (_, f) in callbacks.iter().filter(|(scope, _)| *scope == event.scope) {
                    let _ = catch_unwind(AssertUnwindSafe(|| f(event)));
                }
            }
        }
        level
    }

    /// Calls `f` from [`end_frame`](Self::end_frame) when `scope`'s level is not the one it had
    /// at the frame before: at most once a frame, on the thread that ends the frame, with no
    /// memory lock held, so `f` may reserve, release and read reports, and never runs inside a
    /// `Drop`. A level that rose and fell back within one frame is not heard; a refusal is,
    /// since it is held for at least a frame.
    ///
    /// `f` hears changes only, so read [`scope_pressure`](Self::scope_pressure) for the level
    /// at the time of subscribing. A panic in `f` is caught, and the other subscribers still
    /// hear the change. [`unsubscribe`](Self::unsubscribe) removes it; like `on_pressure`, it
    /// can run once more after that returns, when another thread is ending a frame.
    pub fn on_frame_pressure(
        scope: PressureScope,
        f: Box<dyn Fn(MemoryPressure) + Send + Sync>,
    ) -> SubscriptionId {
        let mut subscribers = SUBSCRIBERS.lock().unwrap_or_else(PoisonError::into_inner);
        let id = SubscriptionId(subscribers.next);
        subscribers.next += 1;
        subscribers.frame_list.push((id, scope, Arc::from(f)));
        id
    }

    /// Calls `f` as the level changes. Changes made close together can be coalesced: `f` hears
    /// them in order, possibly with intermediate levels left out, always ends on the newest
    /// level, and never hears the same level twice in a row.
    ///
    /// `f` runs with no memory lock held, so it may reserve, release or read reports. It runs
    /// on whichever thread is delivering: the one that changed the level, or one already
    /// delivering, which may be inside a `Drop` that released memory. So `f` must not take a
    /// lock its own thread may hold while reserving or releasing. It can run once more after
    /// [`unsubscribe`](Self::unsubscribe) returns. A panic in `f` is caught, and the other
    /// subscribers still hear the change.
    pub fn on_pressure(f: Box<dyn Fn(PressureLevel) + Send + Sync>) -> SubscriptionId {
        let mut subscribers = SUBSCRIBERS.lock().unwrap_or_else(PoisonError::into_inner);
        let id = SubscriptionId(subscribers.next);
        subscribers.next += 1;
        subscribers.list.push((id, Arc::from(f)));
        id
    }

    pub fn unsubscribe(id: SubscriptionId) {
        let mut subscribers = SUBSCRIBERS.lock().unwrap_or_else(PoisonError::into_inner);
        subscribers.list.retain(|(sub, _)| *sub != id);
        subscribers.frame_list.retain(|(sub, _, _)| *sub != id);
    }
}

/// Held by tests that read reservations, set budgets or check the level, since both are
/// process-wide.
#[cfg(test)]
static BUDGETS: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn test_budgets() -> MutexGuard<'static, ()> {
    BUDGETS.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
