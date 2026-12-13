//! The online client SDK (ONLN-01): the types games and dedicated servers use to talk to the
//! online services, the protobuf wire contract under them, and an in-process fake of the
//! services for tests.
//!
//! - **Types.** [`MatchRequest`], [`MatchTicket`], [`ServerAllocation`], [`Session`],
//!   [`PlayerProfile`], [`PartyId`], [`VoiceChannel`] and the rest are the API. They convert to
//!   and from the wire types in [`wire`], which `cargo run -p xtask -- proto` generates from
//!   `proto/online/*.proto` and which only the services and tests use.
//! - **Calls without a runtime.** [`OnlineClient`] never blocks and never needs an async
//!   runtime (KERNEL-D8). Each call returns a [`Call`] handle at once; whoever owns the client
//!   (an IO job or a kernel phase, never the sim tick) polls it until it is ready or its
//!   deadline passes. The bytes travel through an [`OnlineTransport`]: gRPC-Web over HTTPS on
//!   `euc_tls` ([`grpc_web`](mod@grpc_web), ONLN-11), the page's `fetch` in a browser build
//!   (`FetchTransport` to a [`FetchEndpoint`], ONLN-26), or [`FakeOnline`] in tests.
//! - **Driving a transport.** [`grpc_web()`](fn@grpc_web) returns three handles over one call table: the
//!   front [`GrpcWebTransport`], which the owner's `OnlineClient` holds and which never blocks;
//!   [`GrpcWebDriver`], whose `drive(now)` does only non-blocking socket IO; and
//!   [`GrpcWebConnector`], whose `connect(now)` does the only blocking steps (name lookup, TCP
//!   connect, TLS handshake). The owner runs the driver while the front's `wants_drive()`
//!   holds and the connector while `wants_connect()` holds, each as its own `Background`
//!   kernel job, at most one of each at a time. `euc_online` spawns no thread.
//! - **Ping beacons.** [`BeaconResponder`] is a region's UDP echo and [`RegionPinger`] measures
//!   each region's round trip into a [`PingVector`] that picks the region to queue in
//!   ([`beacon`], ONLN-06).
//! - **Accounts.** Profiles, profile bytes ([`ProfileBytes`], at most [`PROFILE_BYTES_MAX`]),
//!   account export and deletion, and telemetry's pseudonym [`TelemetryId`] (ONLN-02). With
//!   the `tools` feature, `dev` mints and checks dev sign-in tokens.
//! - **Parties and presence.** Parties, invites, presence and block lists ([`social`],
//!   ONLN-03): the rules as plain data, which the service and the fake share.
//! - **Private sessions and join tokens.** A party's private session ([`session`]) and the join
//!   token a dedicated server checks with [`JoinGate`] ([`join`], ONLN-04).
//! - **The fake.** [`FakeOnline`] answers the client's calls in process, with no sockets and
//!   no threads, by decoding and encoding the same wire messages a service does.

#[cfg(not(target_family = "wasm"))]
pub mod agones;
pub mod beacon;
mod client;
#[doc(hidden)]
pub mod contract;
#[cfg(feature = "tools")]
pub mod dev;
mod fake;
// The browser's `fetch` transport (ONLN-26).
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod fetch;
pub mod grpc_web;
mod grpc_web_transport;
/// The services' and the fleet agent's internal HTTP/1.1 reader and request writer; not SDK
/// API, and it may change without notice.
#[doc(hidden)]
pub mod http1;
pub mod join;
mod region;
pub mod session;
pub mod social;
mod types;
mod wiped;

#[doc(hidden)]
pub mod wire;

/// The fuzz targets' entry points (`engine/fuzz`, ONLN-11). Not part of the API.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing {
    /// Reads `bytes` as a gRPC-Web reply: the first two bytes choose split points, the rest is
    /// the reply. Panics only on a bug: an outcome that depends on the split, or a reply that
    /// does not survive its own encoder.
    pub fn read_reply(bytes: &[u8]) {
        crate::grpc_web::fuzz_read(bytes);
    }

    /// The seed files, by name.
    pub fn grpc_web_reply_seeds() -> Vec<(&'static str, Vec<u8>)> {
        crate::grpc_web::fuzz_seeds()
    }
}

pub use beacon::{
    beacon_reply, BeaconLimits, BeaconResponder, BeaconStats, PingVector, RegionPing, RegionPinger,
};
pub use client::{
    Budget, Call, CallId, CallPoll, Method, OnlineClient, OnlineTransport, StatusCode,
    DEFAULT_TIMEOUT, INVITES_POLL_INTERVAL, PARTY_POLL_INTERVAL, PRESENCE_POLL_INTERVAL,
    PRESENCE_REFRESH_INTERVAL, REPLY_LINGER,
};
pub use fake::{FakeConfig, FakeOnline};
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use fetch::{fetch_available, FetchTransport};
pub use grpc_web::FetchEndpoint;
#[cfg(not(target_family = "wasm"))]
pub use grpc_web_transport::{
    grpc_web, GrpcWebConnector, GrpcWebDriver, GrpcWebEndpoint, Security,
};
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub use grpc_web_transport::{grpc_web_with_resolver, Resolver};
pub use grpc_web_transport::{
    GrpcWebTransport, DNS_REFRESH, IDLE_CLOSE, LOOKUP_RETRY, MAX_ADDRESSES, MAX_CONNECTIONS,
    MAX_QUEUED_CALLS,
};
pub use join::{AdmitReport, JoinClaims, JoinError, JoinGate, JoinKey, JoinToken, SessionJoinKey};
pub use region::{
    valid_region_id, Region, RegionChoice, RegionTable, MAX_REGIONS, REGION_ID_MAX, UNKNOWN_REGION,
};
pub use session::{MintConfig, MintLimits, SessionError, SessionHost, NO_SUCH_SESSION};
pub use social::{BlockedAccount, Presence, PresenceState, SocialExport};
#[doc(hidden)]
pub use types::{
    id128_from_wire, id128_to_wire, play_transport, valid_web_gateway, WEB_GATEWAY_URL_MAX,
};
pub use types::{valid_residency_region, MAX_RESIDENCY_REGION_LEN};
pub use types::{
    AccountExport, AccountId, AssetId, ImageDigest, LedgerEntry, MatchConfig, MatchRequest,
    MatchResult, MatchTicket, ModeId, Party, PartyId, PartyInvite, PartyMember, Placement,
    PlatformLink, PlatformToken, PlayTransport, PlayerProfile, ProfileBytes, RegionId,
    ResourceClass, Sanction, SanctionKind, ServerAllocation, Session, SessionId, SessionRecord,
    SkillRating, TelemetryId, TicketId, TicketState, UnknownPresenceState, VoiceChannel,
    VoiceChannelId, VoiceFrame, VoiceKind, PLATFORMS, PROFILE_BYTES_MAX,
};

/// Why an online call failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OnlineError {
    /// No reply before the call's deadline. The call is cancelled.
    #[error("the call timed out")]
    Timeout,
    /// The service answered with a gRPC status other than OK.
    #[error("{code:?}: {message}")]
    Status { code: StatusCode, message: String },
    /// The transport could not carry the call: no connection, TLS, an HTTP error.
    #[error("transport: {0}")]
    Transport(String),
    /// The reply could not be read: bad protobuf, a missing field, an id of the wrong length.
    #[error("bad reply: {0}")]
    BadReply(String),
    /// A call that needs a login was made before one succeeded.
    #[error("not logged in")]
    NotLoggedIn,
    /// The call was cancelled, or polled again after it finished.
    #[error("the call was cancelled or already finished")]
    Cancelled,
}
