//! Build integrity, the shared side (anti-cheat spec, Integrity; ACHT-06).
//!
//! A client reports digests of its own executable and of the native modules a build manifest
//! lists; the server compares them with the manifests it accepts. This catches a build that was
//! not built to lie: a patched executable, a listed module replaced or missing, a stale or mixed
//! install, or a build the server does not accept. It does **not** see files the manifest does
//! not list, so a library dropped beside the game and loaded by the OS is not detected. It does
//! not stop a client written to send the genuine digest. A heartbeat only shows that the
//! client's provider is still running; version 1 re-checks nothing on a heartbeat.
//!
//! The attestation carries no signature and no nonce. "Signed" means the build is a
//! release-signed package (`euc_package`'s `manifest.sig`, a `Release` key held in the studio's
//! secret store); the server trusts the manifests in its own image.
//!
//! No path leaves the client: the attestation, the heartbeat and every event carry only the
//! subject, digests the server already knows, and reason codes. This crate does no file IO;
//! the client crate `euc_anticheat_integrity` hashes files.
//!
//! On the wire (ACHT-10), the messages travel on anti-cheat's own `anticheat` channel after
//! replication's `Hello` passes ([`anticheat_channels`], [`IntegrityMessage`]); the server's
//! [`crate::AntiCheatServerPlugin`] runs the monitor and the client's
//! `euc_anticheat_integrity::IntegrityClientPlugin` attests and heartbeats.

mod accepted;
mod channel;
mod manifest;
mod monitor;
mod wire;

pub use accepted::{AcceptedError, ACCEPTED_MANIFESTS_DIR, ACCEPTED_MANIFESTS_ENV, INTEGRITY_FILE};
pub use channel::{
    anticheat_channels, IntegrityChannels, IntegrityLayoutError, IntegrityMessage, IntegrityNotice,
    MessageError, ANTICHEAT_CHANNEL, INTEGRITY_SCHEMA_NAME, INTEGRITY_SCHEMA_VERSION, KIND_ATTEST,
    KIND_HEARTBEAT, KIND_NOTICE, KIND_POLICY, MAX_INTEGRITY_MESSAGE,
};

pub use manifest::{
    module_set_digest, BuildDigest, BuildManifest, ManifestError, BUILD_MANIFEST_VERSION,
    MANIFEST_DIGEST_CONTEXT, MODULE_SET_CONTEXT,
};
pub use monitor::{
    AcceptedManifests, IntegrityCounts, IntegrityMonitor, IntegrityOutcome, IntegrityPolicy,
    IntegrityVerdict, DEV_REFUSED, EXECUTABLE, HEARTBEAT_STOPPED, MODULES, NOT_ATTESTED,
    UNKNOWN_MANIFEST,
};
pub use wire::{
    Attestation, Heartbeat, IntegrityStamp, WireError, ATTESTATION_LEN, HEARTBEAT_LEN,
    INTEGRITY_WIRE_VERSION,
};
