//! The online services (ONLN-02 on), beginning with accounts: platform sign-in (dev only with
//! the `tools` feature), the player profile, profile bytes, account export and deletion, and
//! the telemetry id. tonic gRPC with gRPC-Web on one port and `/healthz` on another, over an
//! in-memory [`store::MemoryStore`] for P3b.
//!
//! A `service` crate: never in a game package, and nothing that is not a service depends on it
//! (`xtask check-deps`), so tokio stays here. Engine processes reach it through `euc_online`'s
//! SDK over gRPC-Web.

pub mod auth;
pub mod codec;
pub mod serve;
pub mod service;
pub mod store;
pub mod wire;

pub use auth::{AuthRefused, PlatformAuth, Platforms};
pub use serve::{
    accounts, check_dev_binds, is_loopback, serve_grpc, serve_health, ServeError, ACCOUNTS_OPEN,
};
pub use service::{AccountsService, Authenticator, Clock, ManualClock, RequireAuth, SystemClock};
pub use store::{AccountStore, MemoryStore, PlatformIdentity, StoreError};

#[cfg(feature = "tools")]
pub use auth::DevAuth;
