//! The attestation and heartbeat bytes a client sends (ACHT-06). Fixed layouts, no serde.
//!
//! The version byte is first in every version and never moves. A decoder reads it first, then
//! the length, then the fields, and never panics. A later field is a new version, not a longer
//! version 1. Nothing here is a signature or a nonce: a client that knows the genuine digests can
//! send them, and transport's per-connection keys already stop a third party reading or relaying
//! them.

use super::manifest::BuildDigest;

/// The attestation and heartbeat format version this crate writes and reads.
pub const INTEGRITY_WIRE_VERSION: u8 = 1;
/// [`Attestation::encode`]'s length.
pub const ATTESTATION_LEN: usize = 98;
/// [`Heartbeat::encode`]'s length.
pub const HEARTBEAT_LEN: usize = 5;

/// What the client attested with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IntegrityStamp {
    /// `DevNull`: an editor, PIE or dev build that checks nothing. Only a server built with the
    /// `tools` feature and told to accept it lets it through; the client never decides that.
    Dev,
    /// The client attested with `SignedBuild` against a release package's manifest. Nothing in
    /// the attestation is a signature; the server decides what to trust.
    Signed,
}

impl IntegrityStamp {
    fn byte(self) -> u8 {
        match self {
            IntegrityStamp::Dev => 0,
            IntegrityStamp::Signed => 1,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            IntegrityStamp::Dev => "dev",
            IntegrityStamp::Signed => "signed",
        }
    }
}

/// Why bytes were not read as an attestation or a heartbeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    /// Empty input (`None`) or a version byte this crate does not read.
    #[error("integrity message version {0:?} is not supported (this reader reads {INTEGRITY_WIRE_VERSION})")]
    UnsupportedVersion(Option<u8>),
    #[error("integrity message is {got} bytes; version {INTEGRITY_WIRE_VERSION} is {want}")]
    Length { got: usize, want: usize },
    #[error("integrity stamp byte {0} is not 0 (dev) or 1 (signed)")]
    Stamp(u8),
}

fn version(bytes: &[u8]) -> Result<(), WireError> {
    match bytes.first() {
        Some(&INTEGRITY_WIRE_VERSION) => Ok(()),
        other => Err(WireError::UnsupportedVersion(other.copied())),
    }
}

fn length(bytes: &[u8], want: usize) -> Result<(), WireError> {
    if bytes.len() == want {
        Ok(())
    } else {
        Err(WireError::Length {
            got: bytes.len(),
            want,
        })
    }
}

fn digest_at(bytes: &[u8], at: usize) -> BuildDigest {
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes[at..at + 32]);
    BuildDigest(out)
}

/// What a client sends once, after replication's `Hello` passes: its stamp, the id of the
/// manifest it checked itself against, and the digests of its running executable and of the
/// manifest's modules as found on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attestation {
    pub stamp: IntegrityStamp,
    /// [`super::BuildManifest::manifest_digest`] of the manifest the client used.
    pub manifest: BuildDigest,
    /// The running executable's file digest.
    pub executable: BuildDigest,
    /// [`super::module_set_digest`] over the manifest's module names and the digests found.
    pub modules: BuildDigest,
}

impl Attestation {
    /// 98 bytes: `[0]` format version (1), `[1]` stamp (0 `Dev`, 1 `Signed`), then the
    /// manifest, executable and module-set digests, 32 bytes each, as blake3 output bytes.
    pub fn encode(&self) -> [u8; ATTESTATION_LEN] {
        let mut out = [0u8; ATTESTATION_LEN];
        out[0] = INTEGRITY_WIRE_VERSION;
        out[1] = self.stamp.byte();
        out[2..34].copy_from_slice(&self.manifest.0);
        out[34..66].copy_from_slice(&self.executable.0);
        out[66..98].copy_from_slice(&self.modules.0);
        out
    }

    /// Reads the version first and refuses an empty input or any version but 1
    /// (`UnsupportedVersion`); only then a length other than 98 (`Length`) and a stamp byte
    /// other than 0 or 1 (`Stamp`).
    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        version(bytes)?;
        length(bytes, ATTESTATION_LEN)?;
        let stamp = match bytes[1] {
            0 => IntegrityStamp::Dev,
            1 => IntegrityStamp::Signed,
            other => return Err(WireError::Stamp(other)),
        };
        Ok(Self {
            stamp,
            manifest: digest_at(bytes, 2),
            executable: digest_at(bytes, 34),
            modules: digest_at(bytes, 66),
        })
    }
}

/// A client's periodic report that its integrity provider is still running. It proves nothing
/// more: version 1 re-checks nothing on a heartbeat. `seq` starts at 1 and increases, so 0 is
/// the server's "no heartbeat yet".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heartbeat {
    pub seq: u32,
}

impl Heartbeat {
    /// 5 bytes: `[0]` format version (1), `[1..5]` `seq` as a little-endian `u32`.
    pub fn encode(&self) -> [u8; HEARTBEAT_LEN] {
        let mut out = [0u8; HEARTBEAT_LEN];
        out[0] = INTEGRITY_WIRE_VERSION;
        out[1..5].copy_from_slice(&self.seq.to_le_bytes());
        out
    }

    /// Reads the version first, then refuses a length other than 5.
    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        version(bytes)?;
        length(bytes, HEARTBEAT_LEN)?;
        Ok(Self {
            seq: u32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]),
        })
    }
}
