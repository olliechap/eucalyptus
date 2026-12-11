//! The online services (ONLN-02 on). Accounts: platform sign-in (dev only with the `tools`
//! feature), the player profile, profile bytes, account export and deletion, and
//! the telemetry id. Parties, invites, presence and block lists on `Parties` and `Social`
//! (ONLN-03). Private sessions and their connect tokens on `Sessions` (ONLN-04). tonic gRPC
//! with gRPC-Web on one port and `/healthz` on another, over one in-memory
//! [`store::MemoryStore`] for P3b.
//!
//! A `service` crate: never in a game package, and nothing that is not a service depends on it
//! (`xtask check-deps`), so tokio stays here. Engine processes reach it through `euc_online`'s
//! SDK over gRPC-Web.

pub mod auth;
pub mod codec;
pub mod cors;
pub mod fleet;
pub mod logging;
pub mod serve;
pub mod service;
pub mod sessions;
pub mod settings;
pub mod social;
pub mod store;
pub mod tls;
pub mod wire;

pub use auth::{AuthRefused, PlatformAuth, Platforms};
pub use cors::{CorsLayer, WebOrigins, WEB_ORIGINS_KEY};
pub use serve::{
    accounts, check_descriptors, check_dev_binds, is_loopback, parties, pending_handshakes,
    regions, serve_grpc, serve_grpc_tls, serve_grpc_with, serve_health, serve_health_with,
    sessions, social, ServeError, ServeLimits, SourceKey, ACCOUNTS_OPEN, AGE_GRACE,
    CALLS_PER_CONNECTION, CALL_TIMEOUT_KEY, CALL_TIMEOUT_MAX_S, CONNECTION_AGE_KEY,
    IDLE_TIMEOUT_KEY, MAX_CONNECTIONS_KEY, MAX_CONNECTIONS_PER_SOURCE_KEY, MAX_SOCIAL_DECODE_BYTES,
    PARTIES_OPEN, REGIONS_OPEN, SESSIONS_OPEN, SOCIAL_OPEN, TLS_HANDSHAKE_TIMEOUT_KEY,
};
pub use service::{
    AccountsService, Authenticator, Clock, ManualClock, RequireAuth, SystemClock,
    CHARGED_IN_HANDLER,
};
pub use sessions::{
    load_session_keys, session_host, KeyArgs, RegionsService, SessionConfig, SessionKeys,
    SessionsService,
};
pub use settings::{beacon_limits, OnlineSettings, FLEET_REGIONS_KEY, SETTINGS_FILE};
pub use social::{PartiesConfig, SocialService, PARTY_CAP_KEY, SWEEP_S};
pub use store::{
    AccountStore, BadRegion, Directory, MemoryStore, PlatformIdentity, SocialStore, StoreError,
};

/// Reads the dev binary's `--residency-region` value: empty for none, otherwise a residency
/// region id ([`euc_online::valid_residency_region`]), or an error that names the flag.
pub fn residency_region_arg(value: &str) -> Result<String, String> {
    if value.is_empty() || euc_online::valid_residency_region(value) {
        Ok(value.to_string())
    } else {
        Err(format!(
            "--residency-region: {}",
            BadRegion(value.to_string())
        ))
    }
}

#[cfg(feature = "tools")]
pub use auth::DevAuth;
