//! Milestone 1 slice of `euc_memory`: tags, the tagged global allocator, a bump arena, a pool,
//! over-aligned blocks and budget reports.
//!
//! A binary installs [`EucAllocator`] as its `#[global_allocator]`; every allocation it makes is
//! then charged to the thread's current tag ([`with_tag`]). [`VirtualRange`] reserves address space and
//! commits it as it grows, under [`FrameArena::virtual_backed`]. Callers allocate through [`Arena`], [`Pool`] and
//! [`AlignedBlock`] and record reservations on [`MemorySystem`]. A streamer keeps each world
//! cell's data in a [`CellArena`] and gives it back in one call when the cell unloads
//! ([`CellArenas`]). [`LeakTracker`] samples live
//! allocations by call site and diffs them between marks when the `leak-sampling` feature is on.

mod arena;
mod budget;
mod cells;
mod global;
#[cfg_attr(not(feature = "leak-sampling"), path = "leak_stub.rs")]
mod leak;
mod pool;
mod r#virtual;

pub use arena::{AlignedBlock, Arena, FrameArena, CANARY_BYTES};
pub use budget::{
    BudgetReport, MemoryBudget, MemoryPressure, MemorySystem, PressureConfig, PressureLevel,
    PressureScope, SubscriptionId, TagReport, PRESSURE_HYSTERESIS_PCT, REFUSAL_HOLD_FRAMES,
};
pub use cells::{
    ArenaSlice, CellArena, CellArenaConfig, CellArenas, CellMemory, CELL_ARENA_COMMIT_SETTING,
    CELL_ARENA_RESERVE_SETTING,
};
pub use global::{
    current_tag, flush_thread_counters, tag_stats, with_tag, AllocReport, CountingAllocator,
    EucAllocator, TagStats, LARGE_ALLOCATION,
};
pub use leak::{LeakSite, LeakStats, LeakTracker, LEAK_CAPACITY, LEAK_LIMIT, MAX_FRAMES};
pub use pool::{Pool, PoolHandle};
pub use r#virtual::VirtualRange;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct MemTag(u8);

#[allow(non_upper_case_globals)]
impl MemTag {
    pub const Untagged: Self = Self(0);
    pub const Kernel: Self = Self(1);
    pub const Ecs: Self = Self(2);
    pub const Reflect: Self = Self(3);
    pub const Platform: Self = Self(4);
    pub const Diagnostics: Self = Self(5);
    pub const Editor: Self = Self(6);
    pub const Tools: Self = Self(7);
    /// World partition's manifest, spatial index and per-cell staging.
    pub const World: Self = Self(8);
    /// Streamed payload bytes: in flight, and resident under the IO residency budget.
    pub const Streaming: Self = Self(9);

    pub fn name(self) -> &'static str {
        match self.0 {
            0 => "Untagged",
            1 => "Kernel",
            2 => "Ecs",
            3 => "Reflect",
            4 => "Platform",
            5 => "Diagnostics",
            6 => "Editor",
            7 => "Tools",
            8 => "World",
            9 => "Streaming",
            _ => "Dynamic",
        }
    }
}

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
