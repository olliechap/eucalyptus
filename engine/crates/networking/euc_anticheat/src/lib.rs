//! Anti-cheat (`euc_anticheat`, L4): server-side violation events, review cases and their
//! settings (anti-cheat spec; ACHT-01), and the shared side of build integrity (ACHT-06).
//!
//! A validator or a model reports a [`ViolationEvent`]; a [`CaseBook`] turns events and scores
//! into [`ReviewCase`]s and hands out [`EnforcementRequest`]s for online services to apply.
//! Nothing here changes the match: no validator, event or case touches health, position,
//! inventory or a hit verdict (invariant 1). Model scores never restrict or ban (invariant 2),
//! and events and cases carry connection or account ids, never an IP address (invariant 3).
//!
//! The [`integrity`] module holds the build manifest, the attestation and heartbeat bytes, and
//! the server's [`integrity::IntegrityMonitor`]; the client crate `euc_anticheat_integrity`
//! produces the attestation.

mod case;
mod event;
pub mod integrity;
mod settings;

pub use case::{
    CaseAction, CaseBook, CaseCounts, CaseDecision, CaseError, CaseFileError, CaseId, CasePolicy,
    CaseStatus, EnforcementAction, EnforcementRequest, MatchId, ReplaySpan, RequestOrigin,
    ReviewCase, CASE_FILE_VERSION, MAX_CASE_DECISIONS, MAX_CASE_EVENTS,
};
pub use event::{ModelScore, Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};
pub use settings::AntiCheatSettings;
