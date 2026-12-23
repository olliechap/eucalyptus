//! The asset database: stable ids, `.meta` sidecars, typed dependency edges, search,
//! structured provenance and validation rules.
//!
//! Each source file has a `.meta` sidecar ([`MetaFile`]) holding its UUIDv7 id, importer
//! settings, tags, budget profile, declared references and provenance. [`AssetDb::open`]
//! rebuilds the in-memory index from those sidecars, reading only the ones that changed since
//! the last open through a disposable index cache ([`CACHE_PATH`]); the pipeline adds what it extracts
//! (hashes, edges, metrics, sub-assets). Validation rules ([`builtin_rules`]) run at import,
//! before a cook and before a release, where an unapproved generated asset blocks the cook.
//!
//! Approvals are data here ([`WriteTxn::approve`]); the task board records one when a person
//! marks an asset's review task done. A game's source list of downloaded files
//! ([`SourceList`], `assets.json`) imports as `ThirdParty` provenance and is checked against
//! the database. Shipping builds, which have no database, resolve ids through the cook's
//! read-only [`RuntimeRegistry`] (`.mreg`).

#![forbid(unsafe_code)]

mod cache;
mod credits;
mod db;
mod fuzzy;
mod graph;
mod id;
mod meta;
mod postings;
mod provenance;
mod record;
mod registry;
mod search;
mod sources;
mod tokenize;
mod validate;

pub use cache::{
    OpenStats, CACHE_PATH, CACHE_VERSION, SOURCE_HASH_CACHE_PATH, SOURCE_HASH_CACHE_VERSION,
};
pub use credits::{credits, credits_markdown, Credit, CREDITS_FILE};
pub use db::{
    relative, AssetDb, AssetRecordChanged, CommitInfo, DbSettings, DeletePolicy, DuplicateGroup,
    HashStats, NewAsset, RefreshStats, SubAssetIdPolicy, ValidationIssue, WriteTxn,
};
pub use graph::{CycleError, CycleUpkeep, DependencyGraph, EdgeKind, EdgeMask, FULL_PASS_MIN};
pub use id::{AssetId, ContentHash, ContentHasher, UserId};
pub use meta::{
    content_write_target, meta_path_for, write_atomic, DeclaredRef, MetaFile, MAX_META_BYTES,
    META_EXTENSION, META_FORMAT,
};
pub use provenance::{
    is_spdx_expression, now_unix_ms, Origin, OriginKind, Provenance, ProvenanceEntry,
};
pub use record::{
    metrics, types, AssetRecord, CookTargetKey, CookedEntry, ImporterMeta, MetadataMap,
};
pub use registry::{
    EntryFlags, RegistryEntry, RegistryWriter, RuntimeRegistry, MAX_REDIRECT_HOPS, REGISTRY_MAGIC,
    REGISTRY_VERSION,
};
pub use search::{AssetQuery, QueryPage, Scored, TextIndex};
pub use sources::{
    spdx_for_licence_name, vendor_of, SourceFile, SourceImport, SourceList, SOURCE_LIST_FILE,
};
pub use tokenize::tokenize;
pub use validate::{
    builtin_budget_profiles, builtin_rules, edge_word, load_budget_profiles, parse_budget_profiles,
    BudgetProfile, DuplicateContent, Severity, ThirdPartyProvenance, Trigger, TriggerMask,
    ValidationCtx, ValidationReport, ValidationResult, ValidationRule, BUDGET_PROFILES_PATH,
    CONSENT_TAGS,
};

/// Errors from the asset database.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AssetDbError {
    #[error("asset {0} is not in the database")]
    NotFound(AssetId),
    #[error("`{0}` already has an asset")]
    PathTaken(String),
    #[error("{0} is a sub-asset; change its source instead")]
    SubAsset(AssetId),
    #[error("{0} is still referenced by {1} asset(s)")]
    StillReferenced(AssetId, usize),
    #[error("approval refused: {0}")]
    Approval(String),
    #[error("{path}: {reason}")]
    BadMeta { path: String, reason: String },
    #[error("io: {0}")]
    Io(String),
    #[error("runtime registry: {0}")]
    Registry(String),
    /// A write the content folder refuses: it would land outside the folder, through a link
    /// to a folder outside, or over a link (ADB-10).
    #[error("{path}: {reason}")]
    WriteRefused { path: String, reason: String },
    /// A write would have replaced a `.meta` that says something the database does not hold: it
    /// cannot be read (ADB-16), or it now names another asset (ADB-17). `path` is the `.meta`'s
    /// content path.
    #[error("{path} was not written over: {reason}")]
    SidecarUnread { path: String, reason: String },
}

#[cfg(test)]
mod tests;
