//! Tagged budgets and reservations on [`MemorySystem`], the pressure they add up to, and the
//! report of every tag.
//!
//! Pressure comes from two sources: a tag over its soft or hard budget, and the reserved total
//! against the platform limit set with [`MemorySystem::configure_pressure`]. Levels rise as
//! soon as a threshold is passed and fall only once usage drops a margin below it, so a value
//! hovering at a threshold does not flip the level every frame. Subscribers added with
//! [`MemorySystem::on_pressure`] hear each change, after every memory lock is released.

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
    pressure: PressureConfig,
    level: PressureLevel,
}

struct Subscribers {
    next: u64,
    list: Vec<(SubscriptionId, Callback)>,
}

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
        // Rise to `up` at once; fall only as far as `down` allows.
        self.level.max(up).min(down)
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
                    pressure: PressureConfig::default(),
                    level: PressureLevel::Ok,
                })
            })
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Re-evaluates the level under the state lock, and tells subscribers of a change once the
    /// lock is released.
    fn settle(mut state: MutexGuard<'static, MemoryState>) -> PressureLevel {
        let level = state.evaluate();
        let changed = level != state.level;
        state.level = level;
        drop(state);
        if changed {
            let callbacks: Vec<Callback> = SUBSCRIBERS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .list
                .iter()
                .map(|(_, f)| Arc::clone(f))
                .collect();
            for f in callbacks {
                f(level);
            }
        }
        level
    }

    /// Replace the budgets and clear every reservation.
    pub fn init(budgets: Vec<MemoryBudget>) {
        let mut state = Self::state();
        state.budgets = budgets;
        state.reserved.fill(0);
        Self::settle(state);
    }

    /// Sets the platform limit and thresholds the reserved total is measured against.
    pub fn configure_pressure(config: PressureConfig) {
        let mut state = Self::state();
        state.pressure = config;
        Self::settle(state);
    }

    pub fn try_reserve(tag: MemTag, bytes: u64) -> Result<(), MemoryError> {
        let mut state = Self::state();
        let hard = state
            .budgets
            .iter()
            .find(|b| b.tag == tag)
            .map_or(u64::MAX, |b| b.hard_bytes);
        let used = state.reserved[usize::from(tag.0)];
        let wanted = used.saturating_add(bytes);
        if wanted > hard {
            return Err(MemoryError::OutOfMemory {
                tag: tag.name(),
                needed: usize::try_from(wanted).unwrap_or(usize::MAX),
                available: usize::try_from(hard).unwrap_or(usize::MAX),
            });
        }
        state.reserved[usize::from(tag.0)] = wanted;
        Self::settle(state);
        Ok(())
    }

    pub fn release(tag: MemTag, bytes: u64) {
        let mut state = Self::state();
        let used = &mut state.reserved[usize::from(tag.0)];
        *used = used.saturating_sub(bytes);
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
                over_hard: budget.is_some() && reserved_bytes > hard_bytes,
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

    /// Calls `f` with the new level each time the level changes. `f` runs on the thread that
    /// changed it, with no memory lock held, so it may reserve, release or read reports.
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

/// Held by tests that read reservations, since `MemorySystem::init` clears every tag.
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
        assert!(!report.tags[0].over_hard);
        MemorySystem::release(MemTag::Editor, 12);
        assert_eq!(MemorySystem::pressure(), PressureLevel::Ok);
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
        assert_eq!(report.total_reserved_bytes, 79);
        assert_eq!(report.level, PressureLevel::Soft);
        MemorySystem::init(Vec::new());
    }
}
