//! Tagged budgets and reservations on [`MemorySystem`], the pressure they add up to, and the
//! report of every tag.
//!
//! Pressure comes from two sources: a tag over its soft or hard budget, and the reserved total
//! against the platform limit set with [`MemorySystem::configure_pressure`]. Levels rise as
//! soon as a threshold is passed and fall only once usage drops a margin below it, so a value
//! hovering at a threshold does not flip the level every frame. A tag is at Hard once its
//! reservations reach its hard budget, or once a reservation is refused, until it next reserves
//! or releases (MEM-09). Subscribers added with [`MemorySystem::on_pressure`] hear each change,
//! in order, after every memory lock is released; a subscriber that panics is skipped.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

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
    /// Reserved on [`MemorySystem`]; budgets and pressure count these bytes.
    pub reserved_bytes: u64,
    pub soft_bytes: u64,
    pub hard_bytes: u64,
    /// At or over the hard budget, or refused a reservation since it last reserved or
    /// released: the rule that puts the tag at [`PressureLevel::Hard`].
    pub over_hard: bool,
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

impl Default for PressureConfig {
    fn default() -> Self {
        Self {
            platform_limit_bytes: 0,
            soft_pct: 85,
            hard_pct: 92,
            critical_pct: 97,
        }
    }
}

/// How far below a threshold usage must drop, in percent of the threshold, before the level
/// falls back past it.
pub const PRESSURE_HYSTERESIS_PCT: u64 = 5;

/// A subscription from [`MemorySystem::on_pressure`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SubscriptionId(u64);

type Callback = Arc<dyn Fn(PressureLevel) + Send + Sync>;

struct MemoryState {
    budgets: Vec<MemoryBudget>,
    reserved: Vec<u64>,
    /// Tags refused a reservation since they last reserved or released.
    refused: Vec<bool>,
    pressure: PressureConfig,
    level: PressureLevel,
    /// Bumped on every level change, so deliveries can tell the newest.
    seq: u64,
}

struct Subscribers {
    next: u64,
    list: Vec<(SubscriptionId, Callback)>,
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

static MEMORY: OnceLock<Mutex<MemoryState>> = OnceLock::new();
static SUBSCRIBERS: Mutex<Subscribers> = Mutex::new(Subscribers {
    next: 1,
    list: Vec::new(),
});

impl MemoryState {
    /// The level for the current usage, given the level it is at now.
    fn evaluate(&self) -> PressureLevel {
        let mut up = PressureLevel::Ok;
        let mut down = PressureLevel::Ok;
        let mut step = |used: u64, threshold: u64, level: PressureLevel| {
            if threshold == 0 {
                return;
            }
            if used > threshold {
                up = up.max(level);
            }
            let floor = threshold - threshold / 100 * PRESSURE_HYSTERESIS_PCT;
            if used > floor {
                down = down.max(level);
            }
        };
        for b in &self.budgets {
            let used = self.reserved[usize::from(b.tag.0)];
            step(used, b.soft_bytes, PressureLevel::Soft);
            step(used, b.hard_bytes, PressureLevel::Hard);
        }
        // Reservations never pass the hard budget, so reaching it, or being refused, is Hard.
        let at_hard = self.budgets.iter().any(|b| self.over_hard(b));
        let limit = self.pressure.platform_limit_bytes;
        if limit > 0 {
            let total: u64 = self.reserved.iter().sum();
            let at = |pct: u8| limit / 100 * u64::from(pct);
            step(total, at(self.pressure.soft_pct), PressureLevel::Soft);
            step(total, at(self.pressure.hard_pct), PressureLevel::Hard);
            step(
                total,
                at(self.pressure.critical_pct),
                PressureLevel::Critical,
            );
        }
        if at_hard {
            up = up.max(PressureLevel::Hard);
            down = down.max(PressureLevel::Hard);
        }
        // Rise to `up` at once; fall only as far as `down` allows.
        self.level.max(up).min(down)
    }

    /// At or over its hard budget, or refused since it last reserved or released.
    fn over_hard(&self, budget: &MemoryBudget) -> bool {
        let id = usize::from(budget.tag.0);
        (budget.hard_bytes > 0 && self.reserved[id] >= budget.hard_bytes) || self.refused[id]
    }
}

/// Process-wide reservations per tag. Works before [`MemorySystem::init`]: with no budgets
/// set, every reservation succeeds and is still counted.
pub struct MemorySystem;

impl MemorySystem {
    fn state() -> MutexGuard<'static, MemoryState> {
        MEMORY
            .get_or_init(|| {
                Mutex::new(MemoryState {
                    budgets: Vec::new(),
                    reserved: vec![0; 256],
                    refused: vec![false; 256],
                    pressure: PressureConfig::default(),
                    level: PressureLevel::Ok,
                    seq: 0,
                })
            })
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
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
    /// already reserved; refusals are forgotten with the old budgets.
    pub fn init(budgets: Vec<MemoryBudget>) {
        let mut state = Self::state();
        state.budgets = budgets;
        state.refused.fill(false);
        Self::settle(state);
    }

    /// Sets the platform limit and thresholds the reserved total is measured against.
    pub fn configure_pressure(config: PressureConfig) {
        let mut state = Self::state();
        state.pressure = config;
        Self::settle(state);
    }

    /// Reserves `bytes` for `tag`, or refuses past its hard budget. A refusal reads as Hard
    /// for the tag until it next reserves or releases, and subscribers hear it, unless `bytes`
    /// alone is more than the whole budget: no shedding could make that fit, so it is the
    /// caller's error, not pressure.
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
        let hard = state
            .budgets
            .iter()
            .find(|b| b.tag == tag)
            .map_or(u64::MAX, |b| b.hard_bytes);
        let used = state.reserved[usize::from(tag.0)];
        let wanted = used.saturating_add(bytes);
        if wanted > hard {
            // The refusal is a hard breach: the tag reads Hard until it next reserves or
            // releases, and subscribers hear it. MEM-06's frame-driven evaluation will let it
            // decay, and `PressureScope` will keep it to the tag.
            if latch && bytes <= hard {
                state.refused[usize::from(tag.0)] = true;
                Self::settle(state);
            }
            return Err(MemoryError::OutOfMemory {
                tag: tag.name(),
                needed: usize::try_from(wanted).unwrap_or(usize::MAX),
                available: usize::try_from(hard).unwrap_or(usize::MAX),
            });
        }
        state.reserved[usize::from(tag.0)] = wanted;
        state.refused[usize::from(tag.0)] = false;
        Self::settle(state);
        Ok(())
    }

    pub fn release(tag: MemTag, bytes: u64) {
        let mut state = Self::state();
        let used = &mut state.reserved[usize::from(tag.0)];
        *used = used.saturating_sub(bytes);
        state.refused[usize::from(tag.0)] = false;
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
            let budget = state.budgets.iter().find(|b| b.tag == tag);
            let allocated_bytes = tag_stats(tag).live_bytes;
            if reserved_bytes == 0 && budget.is_none() && allocated_bytes == 0 {
                continue;
            }
            let (soft_bytes, hard_bytes) = budget.map_or((0, 0), |b| (b.soft_bytes, b.hard_bytes));
            tags.push(TagReport {
                tag,
                reserved_bytes,
                soft_bytes,
                hard_bytes,
                over_hard: budget.is_some_and(|b| state.over_hard(b)),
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

    /// The pressure level now.
    pub fn pressure() -> PressureLevel {
        Self::settle(Self::state())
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
        SUBSCRIBERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .list
            .retain(|(sub, _)| *sub != id);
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
mod tests {
    use super::*;
    use std::sync::Arc;
    use test_budgets as budgets;

    #[test]
    fn budgets_report_soft_and_hard_pressure() {
        let _budgets = budgets();
        MemorySystem::init(vec![MemoryBudget {
            tag: MemTag::Editor,
            soft_bytes: 10,
            hard_bytes: 20,
        }]);
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
        MemorySystem::try_reserve(MemTag::Editor, 12).unwrap();
        assert_eq!(MemorySystem::pressure(), PressureLevel::Soft);
        assert!(MemorySystem::try_reserve(MemTag::Editor, 20).is_err());
        let report = MemorySystem::report();
        assert_eq!(report.tags[0].reserved_bytes, 12);
        assert!(report.tags[0].over_hard, "a refusal is a hard breach");
        assert_eq!(report.level, PressureLevel::Hard);
        MemorySystem::release(MemTag::Editor, 12);
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
        assert!(!MemorySystem::report().tags[0].over_hard);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn reaching_the_hard_budget_is_hard() {
        let _budgets = budgets();
        MemorySystem::init(vec![MemoryBudget {
            tag: MemTag::Editor,
            soft_bytes: 10,
            hard_bytes: 20,
        }]);
        MemorySystem::try_reserve(MemTag::Editor, 20).unwrap();
        assert_eq!(MemorySystem::pressure(), PressureLevel::Hard);
        let report = MemorySystem::report();
        assert!(report.tags[0].over_hard, "report and level use one rule");
        MemorySystem::release(MemTag::Editor, 20);
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn a_refusal_reaches_subscribers() {
        let _budgets = budgets();
        MemorySystem::init(vec![MemoryBudget {
            tag: MemTag::Editor,
            soft_bytes: 10,
            hard_bytes: 20,
        }]);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let id = MemorySystem::on_pressure(Box::new(move |level| sink.lock().unwrap().push(level)));
        MemorySystem::try_reserve(MemTag::Editor, 5).unwrap();
        assert!(MemorySystem::try_reserve(MemTag::Editor, 16).is_err());
        MemorySystem::release(MemTag::Editor, 5);
        MemorySystem::unsubscribe(id);
        assert_eq!(
            *heard.lock().unwrap(),
            vec![PressureLevel::Hard, PressureLevel::Ok],
            "the refusal is heard without another reservation"
        );
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn init_keeps_live_reservations() {
        let _budgets = budgets();
        MemorySystem::init(Vec::new());
        let tag = MemTag(222);
        MemorySystem::try_reserve(tag, 30).unwrap();
        MemorySystem::init(vec![MemoryBudget {
            tag,
            soft_bytes: 10,
            hard_bytes: 20,
        }]);
        let report = MemorySystem::report();
        let row = report.tags.iter().find(|t| t.tag == tag).unwrap();
        assert_eq!(
            row.reserved_bytes, 30,
            "the new budget counts what is reserved"
        );
        assert!(row.over_hard);
        assert_eq!(report.level, PressureLevel::Hard);
        assert!(MemorySystem::try_reserve(tag, 1).is_err());
        MemorySystem::release(tag, 30);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn a_coalesced_change_still_drops_an_older_one_in_flight() {
        let _budgets = budgets();
        MemorySystem::init(Vec::new());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let id = MemorySystem::on_pressure(Box::new(move |level| sink.lock().unwrap().push(level)));
        // Two changes made (a: to Soft, b: back to Ok) whose deliveries arrive newest first,
        // as when the thread that made `a` is descheduled before it reaches `deliver`.
        let (a, b) = {
            let mut state = MemorySystem::state();
            state.seq += 2;
            (state.seq - 1, state.seq)
        };
        MemorySystem::deliver(b, PressureLevel::Ok);
        MemorySystem::deliver(a, PressureLevel::Soft);
        MemorySystem::unsubscribe(id);
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
        assert_eq!(
            *heard.lock().unwrap(),
            Vec::<PressureLevel>::new(),
            "the stale Soft is not heard after the newer Ok"
        );
    }

    #[test]
    fn a_request_past_the_whole_budget_is_not_pressure() {
        let _budgets = budgets();
        MemorySystem::init(vec![MemoryBudget {
            tag: MemTag::Editor,
            soft_bytes: 10,
            hard_bytes: 20,
        }]);
        assert!(MemorySystem::try_reserve(MemTag::Editor, 21).is_err());
        let report = MemorySystem::report();
        assert!(!report.tags[0].over_hard);
        assert_eq!(report.level, PressureLevel::Ok);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn a_quiet_refusal_changes_nothing() {
        let _budgets = budgets();
        MemorySystem::init(vec![MemoryBudget {
            tag: MemTag::Editor,
            soft_bytes: 0,
            hard_bytes: 20,
        }]);
        MemorySystem::try_reserve(MemTag::Editor, 5).unwrap();
        assert!(MemorySystem::try_reserve_quiet(MemTag::Editor, 16).is_err());
        assert_eq!(MemorySystem::report().level, PressureLevel::Ok);
        MemorySystem::try_reserve_quiet(MemTag::Editor, 10).unwrap();
        assert_eq!(MemorySystem::reserved_bytes(MemTag::Editor), 15);
        MemorySystem::release(MemTag::Editor, 15);
        MemorySystem::init(Vec::new());
    }

    #[test]
    fn a_panicking_subscriber_is_skipped() {
        let _budgets = budgets();
        MemorySystem::init(Vec::new());
        let tag = MemTag(223);
        let bad = MemorySystem::on_pressure(Box::new(|_| panic!("subscriber failed")));
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let good =
            MemorySystem::on_pressure(Box::new(move |level| sink.lock().unwrap().push(level)));
        MemorySystem::configure_pressure(PressureConfig {
            platform_limit_bytes: 10_000,
            ..PressureConfig::default()
        });
        MemorySystem::try_reserve(tag, 8_600).unwrap();
        // The panic stayed in the callback: release, called from drops, still works.
        MemorySystem::release(tag, 8_600);
        MemorySystem::unsubscribe(bad);
        MemorySystem::unsubscribe(good);
        MemorySystem::configure_pressure(PressureConfig::default());
        assert_eq!(
            *heard.lock().unwrap(),
            vec![PressureLevel::Soft, PressureLevel::Ok]
        );
    }

    #[test]
    fn changes_arrive_in_order_and_end_on_the_newest() {
        let _budgets = budgets();
        MemorySystem::init(Vec::new());
        let tag = MemTag(224);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let id = MemorySystem::on_pressure(Box::new(move |level| {
            sink.lock().unwrap().push(level);
            // A slow subscriber, so other threads' changes queue behind this one.
            std::thread::yield_now();
        }));
        MemorySystem::configure_pressure(PressureConfig {
            platform_limit_bytes: 10_000,
            ..PressureConfig::default()
        });
        let threads: Vec<_> = (0..4)
            .map(|_| {
                std::thread::spawn(move || {
                    // One thread's 9,000 is Soft, two together Critical.
                    for _ in 0..200 {
                        MemorySystem::try_reserve(tag, 9_000).unwrap();
                        MemorySystem::release(tag, 9_000);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        MemorySystem::unsubscribe(id);
        MemorySystem::configure_pressure(PressureConfig::default());
        let heard = heard.lock().unwrap();
        assert_eq!(
            heard.last(),
            Some(&MemorySystem::pressure()),
            "ends on the newest"
        );
        assert!(!heard.is_empty());
        assert!(
            heard.windows(2).all(|w| w[0] != w[1]),
            "each call is a change: {heard:?}"
        );
    }

    #[test]
    fn pressure_rises_and_falls_with_hysteresis() {
        let _budgets = budgets();
        MemorySystem::init(Vec::new());
        let tag = MemTag(220);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let id = MemorySystem::on_pressure(Box::new(move |level| {
            // No memory lock is held: reading a report from the callback does not deadlock.
            let _ = MemorySystem::report();
            sink.lock().unwrap().push(level);
        }));
        MemorySystem::configure_pressure(PressureConfig {
            platform_limit_bytes: 10_000,
            ..PressureConfig::default()
        });
        // Thresholds: soft 8,500, hard 9,200, critical 9,700; each falls back 5% below.
        MemorySystem::try_reserve(tag, 8_600).unwrap();
        assert_eq!(MemorySystem::pressure(), PressureLevel::Soft);
        MemorySystem::release(tag, 200); // 8,400: under soft, inside the margin.
        assert_eq!(MemorySystem::pressure(), PressureLevel::Soft);
        MemorySystem::try_reserve(tag, 1_400).unwrap(); // 9,800
        assert_eq!(MemorySystem::pressure(), PressureLevel::Critical);
        MemorySystem::release(tag, 300); // 9,500: hard, inside critical's margin.
        assert_eq!(MemorySystem::pressure(), PressureLevel::Critical);
        MemorySystem::release(tag, 500); // 9,000: past critical's margin, inside hard's.
        assert_eq!(MemorySystem::pressure(), PressureLevel::Hard);
        MemorySystem::release(tag, 9_000);
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
        assert_eq!(
            *heard.lock().unwrap(),
            vec![
                PressureLevel::Soft,
                PressureLevel::Critical,
                PressureLevel::Hard,
                PressureLevel::Ok
            ],
            "one call per change"
        );
        MemorySystem::unsubscribe(id);
        MemorySystem::configure_pressure(PressureConfig::default());
    }

    #[test]
    fn report_lists_every_tag() {
        let _budgets = budgets();
        MemorySystem::init(vec![MemoryBudget {
            tag: MemTag::Kernel,
            soft_bytes: 10,
            hard_bytes: 20,
        }]);
        MemorySystem::try_reserve(MemTag(221), 64).unwrap();
        MemorySystem::try_reserve(MemTag::Kernel, 15).unwrap();
        let report = MemorySystem::report();
        let ids: Vec<MemTag> = report.tags.iter().map(|t| t.tag).collect();
        assert!(ids.contains(&MemTag::Kernel) && ids.contains(&MemTag(221)));
        assert!(ids.windows(2).all(|w| w[0].0 < w[1].0), "sorted by id");
        let kernel = report
            .tags
            .iter()
            .find(|t| t.tag == MemTag::Kernel)
            .unwrap();
        assert_eq!((kernel.soft_bytes, kernel.hard_bytes), (10, 20));
        let unbudgeted = report.tags.iter().find(|t| t.tag == MemTag(221)).unwrap();
        assert_eq!((unbudgeted.reserved_bytes, unbudgeted.hard_bytes), (64, 0));
        assert!(!unbudgeted.over_hard);
        assert!(report.total_reserved_bytes >= 79);
        assert_eq!(report.level, PressureLevel::Soft);
        MemorySystem::release(MemTag(221), 64);
        MemorySystem::release(MemTag::Kernel, 15);
        MemorySystem::init(Vec::new());
    }
}
