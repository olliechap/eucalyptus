//! Tagged budgets and reservations on [`MemorySystem`].

use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::{MemTag, MemoryError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryBudget {
    pub tag: MemTag,
    pub soft_bytes: u64,
    pub hard_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagReport {
    pub tag: MemTag,
    pub reserved_bytes: u64,
    pub hard_bytes: u64,
    pub over_hard: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BudgetReport {
    pub tags: Vec<TagReport>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressureLevel {
    Ok,
    Soft,
    Hard,
}

struct MemoryState {
    budgets: Vec<MemoryBudget>,
    reserved: Vec<u64>,
}

static MEMORY: OnceLock<Mutex<MemoryState>> = OnceLock::new();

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
                })
            })
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Replace the budgets and clear every reservation.
    pub fn init(budgets: Vec<MemoryBudget>) {
        let mut state = Self::state();
        state.budgets = budgets;
        state.reserved.fill(0);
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
        Ok(())
    }

    pub fn release(tag: MemTag, bytes: u64) {
        let mut state = Self::state();
        let used = &mut state.reserved[usize::from(tag.0)];
        *used = used.saturating_sub(bytes);
    }

    /// Bytes reserved for `tag` now, with or without a budget.
    pub fn reserved_bytes(tag: MemTag) -> u64 {
        Self::state().reserved[usize::from(tag.0)]
    }

    pub fn report() -> BudgetReport {
        let state = Self::state();
        let tags = state
            .budgets
            .iter()
            .map(|b| {
                let reserved_bytes = state.reserved[usize::from(b.tag.0)];
                TagReport {
                    tag: b.tag,
                    reserved_bytes,
                    hard_bytes: b.hard_bytes,
                    over_hard: reserved_bytes > b.hard_bytes,
                }
            })
            .collect();
        BudgetReport { tags }
    }

    pub fn pressure() -> PressureLevel {
        let state = Self::state();
        let mut level = PressureLevel::Ok;
        for b in &state.budgets {
            let used = state.reserved[usize::from(b.tag.0)];
            if used > b.hard_bytes {
                return PressureLevel::Hard;
            }
            if used > b.soft_bytes {
                level = PressureLevel::Soft;
            }
        }
        level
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
}
