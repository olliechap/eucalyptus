//! Anti-cheat (`euc_anticheat`, L4): server-side violation events, review cases and their
//! settings (anti-cheat spec; ACHT-01), and the shared side of build integrity (ACHT-06).
//!
//! A validator or a model reports a [`ViolationEvent`]; a [`CaseBook`] turns events and scores
//! into [`ReviewCase`]s and hands out [`EnforcementRequest`]s for online services to apply.
//! Nothing here changes the match: no validator, event or case touches health, position,
//! inventory or a hit verdict (invariant 1). Model scores never restrict or ban (invariant 2),
//! and events and cases carry connection or account ids, never an IP address (invariant 3).
//!
//! [`AntiCheatServer`] runs [`ServerValidator`]s on the server tick and files what they find
//! (ACHT-04): the [`InputValidator`] over netcode's frames and input-buffer counters, and the
//! [`RpcRejectionCounter`] over replication's RPC refusals; and (ACHT-02) the
//! [`MovementValidator`] over the server's motion record, the [`FireRateValidator`] over its
//! weapons' fire buckets and the [`UnmatchedClaimValidator`] over netcode's unmatched hit claims.
//! A movement or fire finding on a pawn or a shot the server stepped is `Review`, never
//! `Restrict`. The [`AimAssistAuditor`] (ACHT-18) checks clients' aim assist against the server's
//! own targets; a game registers it with its [`ServerAimTargets`], and the client declares its
//! player's tier and gyro toggle to it in an [`AimAssistDeclaration`] (ACHT-21).
//!
//! [`install_visibility`] registers the [`VisibilityPolicy`] with replication (ACHT-03): a
//! client is sent only the pawns and projectiles it could see or hear, with margins derived from
//! its latency and the pawns' speeds, and the policy fails open.
//!
//! The [`integrity`] module holds the build manifest, the attestation and heartbeat bytes, and
//! the server's [`integrity::IntegrityMonitor`]; the client crate `euc_anticheat_integrity`
//! produces the attestation.

mod assist;
mod case;
mod declare;
mod event;
mod fire;
mod input;
pub mod integrity;
mod los;
mod motion;
mod plugin;
mod rpc;
mod settings;
mod validate;
mod visibility;

pub use assist::{
    assist_codes, AimAssistAuditor, AssistAuditConfig, AssistAuditStats, SampleKey,
    ServerAimTargets,
};
pub use case::{
    CaseAction, CaseBook, CaseCounts, CaseDecision, CaseError, CaseFileError, CaseId, CasePolicy,
    CaseStatus, EnforcementAction, EnforcementRequest, MatchId, ReplaySpan, RequestOrigin,
    ReviewCase, CASE_FILE_VERSION, MAX_CASE_DECISIONS, MAX_CASE_EVENTS,
};
pub use declare::{register_assist_declaration, tier_code, AimAssistDeclaration, AssistDeclarer};
pub use event::{ModelScore, Severity, SubjectId, ViolationDetail, ViolationEvent, ViolationKind};
pub use fire::{
    fire_codes, FireRateValidator, UnmatchedClaimValidator, UnmatchedThresholds,
    UNMATCHED_MIN_CLAIMS,
};
pub use input::{
    input_codes, ConnectionTransportStats, InputLimits, InputThresholds, InputValidator,
    TransportEvidence, UnknownAxis, MAX_SYNTH_WINDOW_TICKS,
};
pub use los::{los_codes, LosSampler, LosStats, EVERY_HIT_SHOTS};
pub use motion::{movement_codes, CheckCounters, MovementValidator};
pub use plugin::{
    AntiCheatHandle, AntiCheatPluginError, AntiCheatServerConfig, AntiCheatServerPlugin,
    EngineChecks, EngineValidators, IntegrityWireCounts, ANTICHEAT_PLUGIN, INTEGRITY_GAUGES,
    LIVE_SETTING_KEYS, RESTART_SETTING_KEYS,
};
pub use rpc::{rpc_codes, RpcRejectionCounter, RpcThresholds};
pub use settings::AntiCheatSettings;
pub use validate::{AntiCheatServer, InspectCtx, SeatTally, ServerValidator, TickReport};
pub use visibility::{
    install_visibility, visibility_gather, VisibilityConfig, VisibilityCounters, VisibilityError,
    VisibilityFrame, VisibilityPolicy, VisibilityState, VisibilityTuning, GATHER_AFTER,
    VISIBILITY_GATHER,
};
