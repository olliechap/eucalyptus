//! The derived-data cache (DDC) and the cook step harness (APIPE-09).
//!
//! - [`DerivedDataCache`]: cooked bytes on disk under a [`CacheKey`] built from everything a step
//!   reads. Entries are checked against their hash on every read. A project's cache is local
//!   (`.eucalyptus/ddc/v1`), with an optional shared cache behind it ([`SharedCache`]): a miss
//!   reads through to the shared cache, and a machine writes to it only when it is told to
//!   (`ddc.shared_write`).
//! - [`StepRunner`], [`CookStep`] and [`CookCtx`]: how a bake or cook step outside the asset
//!   pipeline's built-in steps (procedural generation nodes, HLOD, lightmaps, impostors, cluster
//!   builds) gets cached. A step sees its declared inputs, seeds for random streams and an order-preserving
//!   parallel map, and nothing else; the runner keys it, caches it, and cooks a sample twice with
//!   different worker counts to catch a step whose output is not a function of its inputs.
//! - [`prune`], [`RetentionPolicy`] and [`PrunableCache`]: shared-cache retention (APIPE-42),
//!   which a person or a farm job runs and nothing runs on its own.
//!
//! The crate depends on no engine crate, so a module at any layer can cache
//! through it without linking the importers.

mod cache;
mod host;
mod key;
mod retention;
mod shared;
mod step;

pub use cache::{
    redact_address, DdcError, DdcStats, DerivedDataCache, DDC_DIR, DDC_LAYOUT_VERSION,
    DEFAULT_SHARED_QUEUE_BYTES, DROP_FLUSH_TIMEOUT,
};
pub use host::{host_math_fingerprint, host_math_hex, host_tag, host_triple, HOST_MATH_FUNCTIONS};
pub use key::{CacheKey, CacheKeyBuilder};
pub use retention::{
    plan, prune, PrunableCache, PruneReason, PruneReport, Removed, RetentionPolicy, SharedEntry,
    PRUNE_GRACE,
};
pub use shared::{
    open_shared, open_shared_folder, FolderShare, SharedCache, REFRESH_AFTER, STALE_TEMP_AFTER,
};
pub use step::{
    verify_picks, CookCtx, CookStep, Determinism, DoubleCook, StepError, StepInputs, StepOutput,
    StepRunner, StepStats,
};
