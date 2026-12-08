//! Capability tokens (EMCP-D4): a short-lived grant of scopes for one task, signed with ed25519.
//!
//! An issuer signs [`TokenClaims`] with its secret key ([`issue`]); a server holds only the
//! public key ([`TokenVerifier`]), so a harness cannot mint a broader token. A token is the text
//! `euct1.` followed by the base64url (no padding) of the claims and then their 64-byte
//! signature. The claims are a fixed binary layout, little-endian:
//!
//! | Bytes | Field |
//! |---|---|
//! | 1 | version, [`TOKEN_VERSION`] |
//! | 16 | token id |
//! | 4 | scopes, one bit per [`Permission::ALL`] index |
//! | 4, 4, 4 | quotas: calls per minute, capture MB, session CPU seconds |
//! | 8, 8 | issued and expires, Unix seconds |
//! | 2 + n | task id, UTF-8 |
//! | 2 + n | caller, UTF-8 |
//!
//! The signed message is [`TOKEN_DOMAIN`] followed by the claims bytes, so a signature over
//! anything else (a package, an audit segment) never passes as a token.
//!
//! A [`Registry`](crate::Registry) given a verifier ([`Registry::with_token_verifier`]) runs a
//! call only while its token is valid, unexpired, grants the tool's scope and is under its
//! [`Quotas`]; each refusal is a [`ToolError`] and one audit entry.
//!
//! [`Registry::with_token_verifier`]: crate::Registry::with_token_verifier

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ed25519_dalek::{Signature, Verifier as _, VerifyingKey};

use crate::{Grants, Permission, ToolError, ToolOutput};

/// The claims layout this crate writes and reads.
pub const TOKEN_VERSION: u8 = 1;
/// Prefixed to the claims before signing.
pub const TOKEN_DOMAIN: &[u8] = b"eucalyptus capability token v1\0";
/// The text every token starts with.
pub const TOKEN_PREFIX: &str = "euct1.";
/// The longest task id or caller a token carries.
pub const MAX_TOKEN_TEXT: usize = 256;

/// What one token may use. A zero limit means none at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quotas {
    /// `mcp.quota_calls_per_min`: tool calls per minute.
    pub calls_per_min: u32,
    /// `mcp.quota_capture_mb`: images returned by calls, in total, in MB.
    pub capture_mb: u32,
    /// `mcp.quota_session_cpu_s`: time spent in session and world calls, in total, in seconds.
    pub session_cpu_s: u32,
}

impl Default for Quotas {
    /// The spec's defaults.
    fn default() -> Self {
        Self {
            calls_per_min: 600,
            capture_mb: 2048,
            session_cpu_s: 3600,
        }
    }
}

/// What a token says: who may do what, for which task, until when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenClaims {
    pub token_id: [u8; 16],
    /// The task the run works on, such as a board id or a work-package id.
    pub task: String,
    /// The harness run or person the token was issued to.
    pub caller: String,
    pub scopes: Grants,
    pub quotas: Quotas,
    pub issued_s: u64,
    pub expires_s: u64,
}

impl TokenClaims {
    /// The token id as lower-case hex, as the audit log records it.
    pub fn id_hex(&self) -> String {
        self.token_id.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The claims in the binary layout the module doc gives.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.task.len() + self.caller.len());
        out.push(TOKEN_VERSION);
        out.extend_from_slice(&self.token_id);
        out.extend_from_slice(&self.scopes.bits().to_le_bytes());
        for quota in [
            self.quotas.calls_per_min,
            self.quotas.capture_mb,
            self.quotas.session_cpu_s,
        ] {
            out.extend_from_slice(&quota.to_le_bytes());
        }
        out.extend_from_slice(&self.issued_s.to_le_bytes());
        out.extend_from_slice(&self.expires_s.to_le_bytes());
        for text in [&self.task, &self.caller] {
            let mut end = text.len().min(MAX_TOKEN_TEXT);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let bytes = &text.as_bytes()[..end];
            out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    /// Reads claims written by [`TokenClaims::to_bytes`]; trailing bytes are refused.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TokenError> {
        let mut read = Reader { bytes, at: 0 };
        let version = read.take(1)?[0];
        if version != TOKEN_VERSION {
            return Err(TokenError::Version(version));
        }
        let mut token_id = [0u8; 16];
        token_id.copy_from_slice(read.take(16)?);
        let scopes = Grants::from_bits(read.u32()?);
        let quotas = Quotas {
            calls_per_min: read.u32()?,
            capture_mb: read.u32()?,
            session_cpu_s: read.u32()?,
        };
        let issued_s = read.u64()?;
        let expires_s = read.u64()?;
        let task = read.text()?;
        let caller = read.text()?;
        if read.at != bytes.len() {
            return Err(TokenError::Malformed("bytes after the claims".into()));
        }
        Ok(Self {
            token_id,
            task,
            caller,
            scopes,
            quotas,
            issued_s,
            expires_s,
        })
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], TokenError> {
        let part = self
            .bytes
            .get(self.at..self.at + n)
            .ok_or_else(|| TokenError::Malformed("the claims end early".into()))?;
        self.at += n;
        Ok(part)
    }

    fn u32(&mut self) -> Result<u32, TokenError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, TokenError> {
        Ok(u64::from(self.u32()?) | (u64::from(self.u32()?) << 32))
    }

    fn text(&mut self) -> Result<String, TokenError> {
        let len = self.take(2)?;
        let len = usize::from(u16::from_le_bytes([len[0], len[1]]));
        if len > MAX_TOKEN_TEXT {
            return Err(TokenError::Malformed("a text field is too long".into()));
        }
        String::from_utf8(self.take(len)?.to_vec())
            .map_err(|_| TokenError::Malformed("a text field is not UTF-8".into()))
    }
}

/// Makes ed25519 signatures: an issuer's for tokens, a server's for audit seals. The key holder
/// implements it; this crate never holds a secret key.
pub trait Signer {
    fn public_key(&self) -> [u8; 32];
    /// An ed25519 signature over `message`.
    fn sign(&self, message: &[u8]) -> [u8; 64];
}

/// Signs `claims` and returns the token text.
pub fn issue(claims: &TokenClaims, signer: &dyn Signer) -> String {
    let body = claims.to_bytes();
    let signature = signer.sign(&signed_message(&body));
    let mut raw = body;
    raw.extend_from_slice(&signature);
    format!("{TOKEN_PREFIX}{}", base64url(&raw))
}

fn signed_message(claims: &[u8]) -> Vec<u8> {
    let mut message = TOKEN_DOMAIN.to_vec();
    message.extend_from_slice(claims);
    message
}

/// Why a token was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("this server needs a capability token; start it through the task's harness run")]
    Missing,
    #[error("the capability token does not read: {0}")]
    Malformed(String),
    #[error("the capability token has layout version {0}, which this server does not read")]
    Version(u8),
    #[error("the capability token's signature does not check with this server's key")]
    BadSignature,
    #[error("the capability token expired at {expires_s} (now {now_s}); ask for a new one")]
    Expired { expires_s: u64, now_s: u64 },
    #[error("the capability token is not valid until {issued_s} (now {now_s})")]
    NotYetValid { issued_s: u64, now_s: u64 },
}

/// Checks tokens against one issuer's public key.
#[derive(Clone)]
pub struct TokenVerifier {
    key: VerifyingKey,
}

impl fmt::Debug for TokenVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenVerifier")
            .field("key", &hex(self.key.as_bytes()))
            .finish()
    }
}

impl TokenVerifier {
    /// A verifier for the issuer whose public key is `key`; `None` when it is not a valid
    /// ed25519 point.
    pub fn new(key: [u8; 32]) -> Option<Self> {
        VerifyingKey::from_bytes(&key).ok().map(|key| Self { key })
    }

    /// The key as 64 hex digits, as `eucalyptus-mcp --token-key` takes it.
    pub fn from_hex(text: &str) -> Option<Self> {
        let bytes = unhex(text.trim())?;
        Self::new(bytes.try_into().ok()?)
    }

    pub fn key(&self) -> [u8; 32] {
        self.key.to_bytes()
    }

    /// The claims of `token` when its signature checks and it is valid at `now_s`.
    pub fn verify(&self, token: &str, now_s: u64) -> Result<TokenClaims, TokenError> {
        let claims = self.verify_signature(token)?;
        check_time(&claims, now_s)?;
        Ok(claims)
    }

    /// The claims of `token` when its signature checks, whatever the time.
    pub fn verify_signature(&self, token: &str) -> Result<TokenClaims, TokenError> {
        let body = token.trim().strip_prefix(TOKEN_PREFIX).ok_or_else(|| {
            TokenError::Malformed(format!("it does not start with {TOKEN_PREFIX}"))
        })?;
        let raw =
            unbase64url(body).ok_or_else(|| TokenError::Malformed("it is not base64url".into()))?;
        if raw.len() < 64 {
            return Err(TokenError::Malformed("it is too short".into()));
        }
        let (claims, signature) = raw.split_at(raw.len() - 64);
        let signature = Signature::from_slice(signature).map_err(|_| TokenError::BadSignature)?;
        self.key
            .verify(&signed_message(claims), &signature)
            .map_err(|_| TokenError::BadSignature)?;
        TokenClaims::from_bytes(claims)
    }
}

fn check_time(claims: &TokenClaims, now_s: u64) -> Result<(), TokenError> {
    if now_s >= claims.expires_s {
        return Err(TokenError::Expired {
            expires_s: claims.expires_s,
            now_s,
        });
    }
    // A minute of slack for clocks that differ between issuer and server.
    if now_s + 60 < claims.issued_s {
        return Err(TokenError::NotYetValid {
            issued_s: claims.issued_s,
            now_s,
        });
    }
    Ok(())
}

/// What one token has used so far.
#[derive(Clone, Copy, Debug, Default)]
struct Usage {
    window_start_ms: u64,
    window_calls: u32,
    capture_bytes: u64,
    session_us: u64,
}

/// What tokens have used against their quotas, by token id.
///
/// A registry has one of its own unless it is given a shared one
/// ([`Registry::with_token_ledger`](crate::Registry::with_token_ledger)): a server that makes a
/// registry for each connection gives them all the same ledger, so a token's use is one count
/// however many connections present it, and ending a connection gives nothing back. Clones
/// share the one ledger. Use lives in memory: a new ledger, such as after a restart, starts
/// every token from zero.
///
/// Only a token whose signature checks gets an entry, so the issuer bounds its size.
///
/// The per-minute count is checked and raised in one hold of the lock, so registries on
/// several threads cannot pass it together. Image bytes and session time are checked before a
/// call and counted after it, so calls that run at the same moment can each go over those two
/// quotas by one call, as one call can within a single registry.
#[derive(Clone, Debug, Default)]
pub struct TokenLedger(Arc<Mutex<BTreeMap<[u8; 16], Usage>>>);

impl TokenLedger {
    /// An empty ledger.
    pub fn new() -> Self {
        Self::default()
    }

    /// The map, also after a thread panicked while holding it: the counts are plain integers
    /// with nothing a panic can leave half done.
    fn lock(&self) -> MutexGuard<'_, BTreeMap<[u8; 16], Usage>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A registry's view of its caller's token: the claims, and what each token has used.
#[derive(Clone, Debug)]
pub(crate) struct Authority {
    pub verifier: TokenVerifier,
    pub token: Result<TokenClaims, TokenError>,
    /// Usage by token id. It outlives a presentation, so presenting a token again, or another
    /// token in between, never gives back what the token has used.
    pub usage: TokenLedger,
}

impl Authority {
    pub fn new(verifier: TokenVerifier, usage: TokenLedger) -> Self {
        Self {
            verifier,
            token: Err(TokenError::Missing),
            usage,
        }
    }

    /// Takes `token` for every later call. Quotas are per token id: a token presented again
    /// carries on from what it has already used.
    pub fn present(&mut self, token: &str) -> Result<&TokenClaims, TokenError> {
        self.token = self.verifier.verify_signature(token);
        self.token.as_ref().map_err(Clone::clone)
    }

    pub fn allows(&self, permission: Permission) -> bool {
        self.token
            .as_ref()
            .is_ok_and(|claims| claims.scopes.allows(permission))
    }

    pub fn token_id(&self) -> Option<String> {
        self.token.as_ref().ok().map(TokenClaims::id_hex)
    }

    /// Lets a call for `tool` with `permission` run at `now_ms`, or says why not. An admitted
    /// call counts against the per-minute quota.
    pub fn admit(
        &mut self,
        tool: &str,
        permission: Permission,
        now_ms: u64,
    ) -> Result<(), ToolError> {
        let claims = self
            .token
            .as_ref()
            .map_err(|error| ToolError::Unauthorized(error.to_string()))?;
        check_time(claims, now_ms / 1000)
            .map_err(|error| ToolError::Unauthorized(error.to_string()))?;
        if !claims.scopes.allows(permission) {
            return Err(ToolError::PermissionDenied {
                tool: tool.into(),
                permission,
            });
        }
        let quotas = claims.quotas;
        // One hold of the lock from the checks to the count, so two registries that share the
        // ledger cannot both take a minute's last call.
        let mut ledger = self.usage.lock();
        let usage = ledger.entry(claims.token_id).or_default();
        check_calls(usage, quotas, now_ms)?;
        // Images and diagnostics captures share the quota (DIAG-14).
        if usage.capture_bytes >= u64::from(quotas.capture_mb) << 20
            && matches!(permission, Permission::Capture | Permission::DiagWrite)
        {
            return Err(ToolError::QuotaExceeded {
                quota: format!("mcp.quota_capture_mb ({})", quotas.capture_mb),
                retry_after_s: None,
            });
        }
        if is_session(permission) && usage.session_us >= u64::from(quotas.session_cpu_s) * 1_000_000
        {
            return Err(ToolError::QuotaExceeded {
                quota: format!("mcp.quota_session_cpu_s ({})", quotas.session_cpu_s),
                retry_after_s: None,
            });
        }
        usage.window_calls += 1;
        Ok(())
    }

    /// Counts a call to a tool that does not exist against the token's calls a minute, so
    /// unknown names cost what a call costs: each is one audit entry, and they must not be free
    /// to push the kept audit segments out. Refuses as [`Authority::admit`] does when the token
    /// is missing, expired or out of calls; `Ok` means the caller refuses the name itself.
    pub fn admit_unknown(&mut self, now_ms: u64) -> Result<(), ToolError> {
        let claims = self
            .token
            .as_ref()
            .map_err(|error| ToolError::Unauthorized(error.to_string()))?;
        check_time(claims, now_ms / 1000)
            .map_err(|error| ToolError::Unauthorized(error.to_string()))?;
        let mut ledger = self.usage.lock();
        let usage = ledger.entry(claims.token_id).or_default();
        check_calls(usage, claims.quotas, now_ms)?;
        usage.window_calls += 1;
        Ok(())
    }

    /// Counts what an admitted call used, against the token held now.
    pub fn record(
        &mut self,
        permission: Permission,
        duration_us: u64,
        output: Option<&ToolOutput>,
    ) {
        let Ok(claims) = &self.token else {
            return;
        };
        let mut ledger = self.usage.lock();
        let usage = ledger.entry(claims.token_id).or_default();
        if let Some(output) = output {
            let bytes: usize = output.images.iter().map(|image| image.bytes.len()).sum();
            usage.capture_bytes += bytes as u64 + output.written_bytes;
        }
        if is_session(permission) {
            usage.session_us += duration_us;
        }
    }
}

/// Calls that run a session's worlds, whose time counts against the session CPU quota.
/// Starts a new minute when the last one has passed, and refuses a call over the token's
/// calls a minute. The caller counts the call when it goes ahead.
fn check_calls(usage: &mut Usage, quotas: Quotas, now_ms: u64) -> Result<(), ToolError> {
    if now_ms.saturating_sub(usage.window_start_ms) >= 60_000 {
        usage.window_start_ms = now_ms;
        usage.window_calls = 0;
    }
    if usage.window_calls >= quotas.calls_per_min {
        let left_ms = 60_000 - now_ms.saturating_sub(usage.window_start_ms);
        return Err(ToolError::QuotaExceeded {
            quota: format!("mcp.quota_calls_per_min ({})", quotas.calls_per_min),
            retry_after_s: Some(left_ms.div_ceil(1000)),
        });
    }
    Ok(())
}

fn is_session(permission: Permission) -> bool {
    matches!(
        permission,
        Permission::SessionManage | Permission::WorldRead | Permission::WorldWrite
    )
}

const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for index in 0..=chunk.len() {
            out.push(BASE64URL[(n >> (18 - 6 * index)) as usize & 63] as char);
        }
    }
    out
}

fn unbase64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = BASE64URL.iter().position(|c| *c == byte)? as u32;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // Leftover bits must be zero padding; one leftover character is never valid.
    (bits < 6 && acc == 0).then_some(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_round_trips() {
        for len in 0..20 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 5) as u8).collect();
            assert_eq!(unbase64url(&base64url(&bytes)).unwrap(), bytes);
        }
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert!(unbase64url("Z").is_none());
        assert!(unbase64url("a+b").is_none());
    }

    #[test]
    fn claims_round_trip_and_refuse_trailing_bytes() {
        let claims = TokenClaims {
            token_id: [9; 16],
            task: "MCP-02".into(),
            caller: "claude-code".into(),
            scopes: Grants::read_only(),
            quotas: Quotas::default(),
            issued_s: 100,
            expires_s: 3700,
        };
        let bytes = claims.to_bytes();
        assert_eq!(TokenClaims::from_bytes(&bytes).unwrap(), claims);
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(matches!(
            TokenClaims::from_bytes(&longer),
            Err(TokenError::Malformed(_))
        ));
        assert!(TokenClaims::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        let mut other = bytes;
        other[0] = 2;
        assert_eq!(TokenClaims::from_bytes(&other), Err(TokenError::Version(2)));
    }

    #[test]
    fn hex_keys_read() {
        assert_eq!(unhex("00ff10").unwrap(), vec![0, 255, 16]);
        assert!(unhex("0").is_none());
        assert!(unhex("zz").is_none());
        assert!(TokenVerifier::from_hex("12").is_none());
    }
}
