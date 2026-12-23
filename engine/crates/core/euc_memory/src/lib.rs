//! Milestone 1 slice of `euc_memory`: tags, the tagged global allocator, a bump arena, a pool,
//! over-aligned blocks and budget reports.
//!
//! A binary installs [`EucAllocator`] as its `#[global_allocator]`; every allocation it makes is
//! then charged to the thread's current tag ([`with_tag`]). [`VirtualRange`] reserves address space,
//! commits it as it grows and gives pages back ([`VirtualRange::decommit_to`]), under
//! [`Arena::virtual_backed`] and [`FrameArena::virtual_backed`], which trims itself after a spike.
//! Callers allocate through [`Arena`], [`Pool`] and
//! [`AlignedBlock`] and record reservations on [`MemorySystem`]. A streamer keeps each world
//! cell's data in a [`CellArena`] and gives it back in one call when the cell unloads
//! ([`CellArenas`]). [`LeakTracker`] samples live
//! allocations by call site and diffs them between marks when the `leak-sampling` feature is on.
//! A [`BudgetProfile`] gives every subsystem's tag a budget, a parent's covering its children,
//! and [`MemorySystem::configure`] applies one at boot with the platform limit and thresholds.

mod arena;
mod budget;
mod cells;
mod global;
#[cfg_attr(not(feature = "leak-sampling"), path = "leak_stub.rs")]
mod leak;
mod pool;
mod profile;
// Tagged spans for small blocks (MEM-24), or a stub that has none.
#[cfg_attr(
    any(
        miri,
        target_arch = "wasm32",
        euc_web_memory,
        not(target_pointer_width = "64")
    ),
    path = "segments_stub.rs"
)]
mod segments;
mod tags;
mod r#virtual;

pub use arena::{AlignedBlock, Arena, FrameArena, CANARY_BYTES, TRIM_INTERVAL_FRAMES};
pub use budget::{
    BudgetReport, MemoryBudget, MemoryPressure, MemorySystem, PressureConfig, PressureLevel,
    PressureScope, SubscriptionId, TagReport, PRESSURE_HYSTERESIS_PCT, REFUSAL_HOLD_FRAMES,
};
pub use cells::{
    cell_arena_reserve, ArenaSlice, ArenaView, CellArena, CellArenaConfig, CellArenas, CellMemory,
    CELL_ARENA_COMMIT_SETTING, CELL_ARENA_RESERVE_SETTING, WEB_CELL_ARENAS, WEB_CELL_ARENA_RESERVE,
    WEB_CELL_ARENA_RESERVE_SETTING,
};
pub use global::{
    current_tag, flush_thread_counters, tag_stats, tagged_spans, with_tag, AllocReport,
    CountingAllocator, EucAllocator, TagStats, LARGE_ALLOCATION,
};
pub use leak::{LeakSite, LeakStats, LeakTracker, LEAK_CAPACITY, LEAK_LIMIT, MAX_FRAMES};
pub use pool::{Pool, PoolHandle};
pub use profile::{
    auto_profile, auto_profile_for, linear_memory_bytes, physical_memory_bytes, BudgetProfile,
    FrameOwner, MemoryConfig, ProfileError, BUDGET_PROFILE_SETTING, BUILTIN_PROFILES,
    PLATFORM_LIMIT_SETTING, PRESSURE_CRITICAL_SETTING, PRESSURE_HARD_SETTING,
    PRESSURE_SOFT_SETTING, REFUSAL_HOLD_SETTING,
};
pub use r#virtual::VirtualRange;
pub use tags::TagError;

/// Memory accounting tag: one byte, a fixed engine tag (`MemTag::Ecs`) or a dynamic tag a
/// plugin or game registers ([`MemTag::register`]). Names, parents and the registry are in
/// `tags.rs`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct MemTag(u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryError {
    /// Refused for want of memory. From a budget, `needed` is the tag's total with the request
    /// and `available` its hard budget; from a [`VirtualRange`], `needed` is the offset the
    /// range had to commit or hand out to, and `available` its reservation.
    OutOfMemory {
        tag: &'static str,
        needed: usize,
        available: usize,
    },
    BadHandle,
    /// A zero size, or an alignment that is not a power of two.
    BadLayout {
        size: usize,
        align: usize,
    },
}

impl std::fmt::Display for MemoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutOfMemory {
                tag,
                needed,
                available,
            } => {
                write!(
                    f,
                    "out of memory for {tag}: need {needed}, have {available}"
                )
            }
            Self::BadHandle => write!(f, "stale pool handle"),
            Self::BadLayout { size, align } => {
                write!(f, "cannot allocate {size} bytes aligned to {align}")
            }
        }
    }
}

impl std::error::Error for MemoryError {}
