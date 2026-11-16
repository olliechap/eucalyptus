//! The derived-data cache (DDC) and the cook step harness (APIPE-09).
//!
//! - [`DerivedDataCache`]: cooked bytes on disk under a [`CacheKey`] built from everything a step
//!   reads. Entries are checked against their hash on every read. A project's cache is local
//!   (`.eucalyptus/ddc/v1`), with an optional shared cache behind it ([`SharedCache`]): a miss
//!   reads through to the shared cache, and a machine writes to it only when it is told to
//!   (`ddc.shared_write`).
//! - [`StepRunner`], [`CookStep`] and [`CookCtx`]: how a bake or cook step outside the asset
//!   pipeline's built-in steps (procedural generation nodes, HLOD, lightmaps, impostors, cluster
//!   builds) gets cached. A step sees its declared inputs, a seeded RNG and an order-preserving
//!   parallel map, and nothing else; the runner keys it, caches it, and cooks a sample twice with
//!   different worker counts to catch a step whose output is not a function of its inputs.
//!
//! The crate depends on no engine crate but `euc_math`, so a module at any layer can cache
//! through it without linking the importers.

mod cache;
mod key;
mod shared;
mod step;

pub use cache::{DdcError, DdcStats, DerivedDataCache, DDC_DIR, DDC_LAYOUT_VERSION};
pub use key::{CacheKey, CacheKeyBuilder};
pub use shared::{open_shared, FolderShare, SharedCache};
pub use step::{
    verify_picks, CookCtx, CookStep, Determinism, DoubleCook, StepError, StepInputs, StepOutput,
    StepRunner, StepStats,
};
