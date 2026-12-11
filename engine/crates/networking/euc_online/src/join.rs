//! Join tokens (ONLN-04): how a dedicated server learns which session and account a connection
//! is, with no service call. Rules: reviews/onln04-expansion-review.md.
//!
//! The services hold a master [`JoinKey`] that never leaves them. For each session they derive a
//! [`SessionJoinKey`], and only the dedicated server that hosts that session receives it (ONLN-05,
//! at allocation). A join token minted for one session therefore verifies on no other server, and
//! a compromised server can forge joins only into its own session.
//!
//! The token rides in the first 64 bytes of the transport `ConnectToken`'s `user_data`, which the
//! connect token's AEAD already hides from the client. Layout v1, integers little-endian:
//!
//! ```text
//! byte  0       version, 1
//! byte  1       key id
//! bytes 2..8    zero
//! bytes 8..24   session id
//! bytes 24..40  account id
//! bytes 40..48  expiry, Unix seconds: the connect token's own `expires`
//! bytes 48..64  tag = keyed_hash(session_key, bytes 0..48 || client_id_le)[..16]
//! bytes 64..256 zero
//!
//! session_key = blake3::derive_key("eucalyptus online join v1",
//!                                  master_join_key || key_id || session_id_le)
//! ```
//!
//! [`JoinGate::admit_events`] runs the check on a poll's events, before the game sees them.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

use zeroize::Zeroize;

use euc_transport::{
    ClientId, ConnectionId, DisconnectReason, Endpoint, TransportEvents, USER_DATA_BYTES,
};

use crate::{AccountId, SessionId};

/// The join token format this module writes and reads.
pub const JOIN_TOKEN_VERSION: u8 = 1;
/// A join token's length, at the start of `user_data`.
pub const JOIN_TOKEN_BYTES: usize = 64;
/// A join key's length, and a key file's.
pub const JOIN_KEY_BYTES: usize = 32;
/// The tag's length.
pub const JOIN_TAG_BYTES: usize = 16;
/// The key id the services use until join keys rotate (ONLN-04's Still open).
pub const JOIN_KEY_ID: u8 = 1;

const DERIVE_CONTEXT: &str = "eucalyptus online join v1";
const SIGNED_BYTES: usize = 48;

/// The services' master join key.
///
/// Never logged, printed, returned, audited or exported. Only a derived `SessionJoinKey` leaves
/// the service, and only to the dedicated server that hosts that session.
#[derive(Clone)]
pub struct JoinKey {
    key_id: u8,
    bytes: [u8; JOIN_KEY_BYTES],
}

impl std::fmt::Debug for JoinKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JoinKey(..)")
    }
}

/// Wipes a key's bytes when it is dropped (ONLN-20), through `zeroize`, so the write is not
/// optimised away. In tests, `wipe_hook` sees the bytes after the wipe.
impl Drop for JoinKey {
    fn drop(&mut self) {
        self.bytes.zeroize();
        #[cfg(test)]
        wipe_hook::seen(&self.bytes);
    }
}

impl Drop for SessionJoinKey {
    fn drop(&mut self) {
        self.bytes.zeroize();
        #[cfg(test)]
        wipe_hook::seen(&self.bytes);
    }
}

/// The test-only hook (ONLN-20): the bytes each key on this thread held after its drop wiped
/// them.
#[cfg(test)]
pub(crate) mod wipe_hook {
    // The native-only tests (agones) use the rest.
    #![cfg_attr(target_family = "wasm", allow(dead_code))]
    use std::cell::RefCell;

    thread_local! {
        static SEEN: RefCell<Vec<[u8; super::JOIN_KEY_BYTES]>> = const { RefCell::new(Vec::new()) };
    }

    pub(crate) fn seen(bytes: &[u8; super::JOIN_KEY_BYTES]) {
        SEEN.with(|s| s.borrow_mut().push(*bytes));
    }

    pub(crate) fn take() -> Vec<[u8; super::JOIN_KEY_BYTES]> {
        SEEN.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    thread_local! {
        static NEEDLE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static HELD: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    /// Watches for `needle` (a key's hex) in the buffers wiped on this thread.
    pub(crate) fn watch(needle: &[u8]) {
        NEEDLE.with(|n| *n.borrow_mut() = needle.to_vec());
        HELD.with(|h| h.borrow_mut().clear());
    }

    /// Called at a wipe site just before it wipes `bytes`: records `site` when they hold the
    /// needle.
    pub(crate) fn wiping(site: &'static str, bytes: &[u8]) {
        let held = NEEDLE.with(|n| {
            let n = n.borrow();
            !n.is_empty() && bytes.windows(n.len()).any(|w| w == n.as_slice())
        });
        if held {
            HELD.with(|h| h.borrow_mut().push(site));
        }
    }

    /// The sites that wiped a buffer holding the needle since [`watch`], sorted, once each.
    pub(crate) fn held() -> Vec<&'static str> {
        let mut sites = HELD.with(|h| std::mem::take(&mut *h.borrow_mut()));
        sites.sort_unstable();
        sites.dedup();
        sites
    }
}

impl JoinKey {
    /// The key `bytes`, under `key_id`.
    pub fn from_bytes(key_id: u8, bytes: [u8; JOIN_KEY_BYTES]) -> Self {
        Self { key_id, bytes }
    }

    /// Reads a key file ([`read_key_file`]'s rules), under `key_id`.
    pub fn read(path: &Path, key_id: u8) -> Result<Self, KeyFileError> {
        Ok(Self::from_bytes(key_id, read_key_file(path)?))
    }

    pub fn key_id(&self) -> u8 {
        self.key_id
    }

    /// The key a dedicated server hosting `session` checks join tokens with.
    pub fn session_key(&self, session: SessionId) -> SessionJoinKey {
        let mut material = [0u8; JOIN_KEY_BYTES + 1 + 16];
        material[..JOIN_KEY_BYTES].copy_from_slice(&self.bytes);
        material[JOIN_KEY_BYTES] = self.key_id;
        material[JOIN_KEY_BYTES + 1..].copy_from_slice(&session.0.to_le_bytes());
        let key = SessionJoinKey {
            key_id: self.key_id,
            session,
            bytes: blake3::derive_key(DERIVE_CONTEXT, &material),
        };
        // The master key's copy (ONLN-20).
        material.zeroize();
        key
    }
}

/// One session's join key, derived from the master [`JoinKey`]. A dedicated server holds the key
/// of the session it hosts, and no other. `Debug` never shows it.
#[derive(Clone)]
pub struct SessionJoinKey {
    key_id: u8,
    session: SessionId,
    bytes: [u8; JOIN_KEY_BYTES],
}

impl std::fmt::Debug for SessionJoinKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionJoinKey(..)")
    }
}

impl SessionJoinKey {
    /// A session key as the fleet hands it to the server hosting `session` (ONLN-05).
    pub fn from_bytes(key_id: u8, session: SessionId, bytes: [u8; JOIN_KEY_BYTES]) -> Self {
        Self {
            key_id,
            session,
            bytes,
        }
    }

    pub fn key_id(&self) -> u8 {
        self.key_id
    }

    pub fn session(&self) -> SessionId {
        self.session
    }

    /// The key as 64 lowercase hex characters, for the `eucalyptus.dev/join-key` annotation of
    /// the allocation that hands it to the session's server (ONLN-05, R1), and nothing else:
    /// the services never log it, and the server reads it back with
    /// [`SessionJoinKey::from_bytes`]. Written into one allocation of exactly 64 bytes with no
    /// intermediate string (ONLN-20); the caller wipes it once used.
    pub fn annotation_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(2 * JOIN_KEY_BYTES);
        for b in self.bytes {
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 15)]));
        }
        out
    }

    fn tag(&self, signed: &[u8], client: ClientId) -> [u8; JOIN_TAG_BYTES] {
        let mut hasher = blake3::Hasher::new_keyed(&self.bytes);
        hasher.update(signed);
        hasher.update(&client.0.to_le_bytes());
        let hash = hasher.finalize();
        let mut tag = [0u8; JOIN_TAG_BYTES];
        tag.copy_from_slice(&hash.as_bytes()[..JOIN_TAG_BYTES]);
        tag
    }
}

/// What a join token says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JoinClaims {
    pub session: SessionId,
    pub account: AccountId,
    /// Unix seconds: the connect token's expiry.
    pub expires: u64,
}

/// Why a join token was refused. A server answers every refusal the same way, by closing the
/// connection; this says which for metrics and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, thiserror::Error)]
pub enum JoinError {
    #[error("the join token's version is not 1")]
    Version,
    #[error("the join token's key id is not this key's")]
    KeyId,
    #[error("the join token's reserved bytes or padding are not zero")]
    Padding,
    #[error("the join token's tag does not match")]
    Tag,
    #[error("the join token is for another session")]
    Session,
    #[error("the join token has expired")]
    Expired,
}

impl JoinError {
    /// Every refusal, in [`AdmitReport::refused`]'s order.
    pub const ALL: [JoinError; 6] = [
        JoinError::Version,
        JoinError::KeyId,
        JoinError::Padding,
        JoinError::Tag,
        JoinError::Session,
        JoinError::Expired,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

/// Seals and opens join tokens.
pub struct JoinToken;

impl JoinToken {
    /// The `user_data` for a connect token with client id `client` that expires at `expires`:
    /// the join token, then zeros.
    pub fn seal(
        key: &SessionJoinKey,
        account: AccountId,
        client: ClientId,
        expires: u64,
    ) -> [u8; USER_DATA_BYTES] {
        let mut out = [0u8; USER_DATA_BYTES];
        out[0] = JOIN_TOKEN_VERSION;
        out[1] = key.key_id;
        out[8..24].copy_from_slice(&key.session.0.to_le_bytes());
        out[24..40].copy_from_slice(&account.0.to_le_bytes());
        out[40..48].copy_from_slice(&expires.to_le_bytes());
        let tag = key.tag(&out[..SIGNED_BYTES], client);
        out[SIGNED_BYTES..JOIN_TOKEN_BYTES].copy_from_slice(&tag);
        out
    }

    /// Checks the join token in `user_data` for the connection `client` at `now_s`. Every
    /// refusal is an error, never a panic. The tag is compared in constant time. A token is
    /// expired from its expiry second on (`now_s >= expires`), the boundary transport uses.
    pub fn open(
        key: &SessionJoinKey,
        user_data: &[u8; USER_DATA_BYTES],
        client: ClientId,
        now_s: u64,
    ) -> Result<JoinClaims, JoinError> {
        if user_data[0] != JOIN_TOKEN_VERSION {
            return Err(JoinError::Version);
        }
        if user_data[1] != key.key_id {
            return Err(JoinError::KeyId);
        }
        if user_data[2..8]
            .iter()
            .chain(&user_data[JOIN_TOKEN_BYTES..])
            .any(|b| *b != 0)
        {
            return Err(JoinError::Padding);
        }
        let expected = key.tag(&user_data[..SIGNED_BYTES], client);
        if !tags_equal(&expected, &user_data[SIGNED_BYTES..JOIN_TOKEN_BYTES]) {
            return Err(JoinError::Tag);
        }
        let u128_at =
            |at: usize| u128::from_le_bytes(user_data[at..at + 16].try_into().expect("16 bytes"));
        let claims = JoinClaims {
            session: SessionId(u128_at(8)),
            account: AccountId(u128_at(24)),
            expires: u64::from_le_bytes(user_data[40..48].try_into().expect("8 bytes")),
        };
        if claims.session != key.session {
            return Err(JoinError::Session);
        }
        if now_s >= claims.expires {
            return Err(JoinError::Expired);
        }
        Ok(claims)
    }
}

/// Compares two tags in constant time. A truncated tag cannot use `blake3::Hash`'s constant-time
/// `==`, so this ORs the XOR of every byte pair together, hides the result from the optimiser
/// with `black_box` so it cannot exit early, and compares it to zero once. A length mismatch is
/// not secret.
fn tags_equal(a: &[u8; JOIN_TAG_BYTES], b: &[u8]) -> bool {
    if b.len() != JOIN_TAG_BYTES {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// What [`JoinGate::admit_events`] did with one poll's events, for metrics. It holds counts
/// only: never an account id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdmitReport {
    /// Connections admitted.
    pub admitted: u32,
    /// Connections refused, by reason in [`JoinError::ALL`]'s order.
    pub refused: [u32; 6],
    /// Older connections closed because their account connected again.
    pub replaced: u32,
    /// Messages removed because their connection was not admitted.
    pub dropped_messages: u32,
}

impl AdmitReport {
    /// Connections refused for `reason`.
    pub fn refusals(&self, reason: JoinError) -> u32 {
        self.refused[reason.index()]
    }

    /// Connections refused for any reason.
    pub fn refused_total(&self) -> u32 {
        self.refused.iter().sum()
    }
}

/// The check a dedicated server runs on every connection transport accepted: it admits a
/// connection only with a join token for its session, keeps one live connection per account,
/// and removes everything a connection it has not admitted sent before the game sees it.
///
/// It never logs an account id at info level or above and never sends one to telemetry, which
/// uses the telemetry id (the online-services spec's 2026-11-02 Resolution).
pub struct JoinGate {
    session: SessionId,
    key: SessionJoinKey,
    admitted: BTreeMap<ConnectionId, AccountId>,
    by_account: BTreeMap<AccountId, ConnectionId>,
    /// Admitted connections the gate closed, whose disconnect the game still sees.
    closing: BTreeSet<ConnectionId>,
}

impl std::fmt::Debug for JoinGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinGate")
            .field("admitted", &self.admitted.len())
            .finish_non_exhaustive()
    }
}

impl JoinGate {
    /// A gate for `session`, checking with that session's key.
    pub fn new(session: SessionId, key: SessionJoinKey) -> JoinGate {
        JoinGate {
            session,
            key,
            admitted: BTreeMap::new(),
            by_account: BTreeMap::new(),
            closing: BTreeSet::new(),
        }
    }

    /// Runs the gate on the events of one `endpoint.poll`, at `now_s` (Unix seconds), before the
    /// game reads them:
    ///
    /// - each new connection is opened with [`JoinToken::open`] against its `user_data` and
    ///   client id; one that is refused is disconnected (`Closed`) and removed from
    ///   `events.connected`;
    /// - an account that connects again keeps only the newest connection: the older one is
    ///   disconnected;
    /// - every message, ack and loss of a connection the gate has not admitted is removed;
    /// - disconnects are passed on only for connections the game saw connect, and forgotten.
    pub fn admit_events(
        &mut self,
        endpoint: &mut Endpoint,
        events: &mut TransportEvents,
        now_s: u64,
    ) -> AdmitReport {
        let mut report = AdmitReport::default();
        let mut connected = Vec::with_capacity(events.connected.len());
        for &id in &events.connected {
            let opened = match endpoint.connection(id) {
                Some(conn) => JoinToken::open(&self.key, conn.user_data(), conn.client_id(), now_s)
                    .and_then(|claims| {
                        if claims.session == self.session {
                            Ok(claims)
                        } else {
                            Err(JoinError::Session)
                        }
                    }),
                None => continue,
            };
            match opened {
                Ok(claims) => {
                    if let Some(old) = self.by_account.insert(claims.account, id)
                        && old != id
                    {
                        self.admitted.remove(&old);
                        // The game hears of `old`'s disconnect only if it saw `old` connect:
                        // one admitted earlier in this poll never reaches it (ONLN-23).
                        let seen_now = connected.contains(&old);
                        if !seen_now {
                            self.closing.insert(old);
                        }
                        endpoint.disconnect(old, DisconnectReason::Closed);
                        connected.retain(|c| *c != old);
                        report.replaced += 1;
                    }
                    self.admitted.insert(id, claims.account);
                    connected.push(id);
                    report.admitted += 1;
                }
                Err(reason) => {
                    endpoint.disconnect(id, DisconnectReason::Closed);
                    report.refused[reason.index()] += 1;
                }
            }
        }
        events.connected = connected;

        let before = events.messages.len();
        events
            .messages
            .retain(|m| self.admitted.contains_key(&m.connection));
        report.dropped_messages = (before - events.messages.len()) as u32;
        events.acked.retain(|(c, _)| self.admitted.contains_key(c));
        events.lost.retain(|(c, _)| self.admitted.contains_key(c));

        let admitted = &mut self.admitted;
        let by_account = &mut self.by_account;
        let closing = &mut self.closing;
        events.disconnected.retain(|(id, _)| {
            if let Some(account) = admitted.remove(id) {
                if by_account.get(&account) == Some(id) {
                    by_account.remove(&account);
                }
                true
            } else {
                closing.remove(id)
            }
        });
        report
    }

    /// The account an admitted connection is.
    pub fn account(&self, connection: ConnectionId) -> Option<AccountId> {
        self.admitted.get(&connection).copied()
    }

    /// Connections admitted and still live.
    pub fn admitted(&self) -> usize {
        self.admitted.len()
    }
}

/// A key file that could not be used. It names the path and what is wrong, never the bytes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("key file {0}")]
pub struct KeyFileError(pub String);

/// Reads a key file: exactly 32 raw bytes. A symlink is refused and, on Unix, so is a file any
/// group or other bit can reach (ONLN-02's dev key rules). The file is opened once, the rules are
/// checked on the open file, and at most 33 bytes are read (ONLN-22): on Unix, a path swapped for
/// another file or a symlink between the first look and the open is refused, because the open
/// file's device and inode must be the ones the first look saw.
pub fn read_key_file(path: &Path) -> Result<[u8; JOIN_KEY_BYTES], KeyFileError> {
    read_key_file_with(path, || {})
}

/// [`read_key_file`], calling `between` after the first look and before the open, so a test can
/// swap the file there.
fn read_key_file_with(
    path: &Path,
    between: impl FnOnce(),
) -> Result<[u8; JOIN_KEY_BYTES], KeyFileError> {
    let fail = |what: &str| KeyFileError(format!("{}: {what}", path.display()));
    let first = std::fs::symlink_metadata(path).map_err(|err| fail(&err.to_string()))?;
    if first.file_type().is_symlink() {
        return Err(fail("is a symlink"));
    }
    // A FIFO or device would block the open or never end; refuse it before opening (ONLN-25).
    if !first.is_file() {
        return Err(fail("is not a regular file"));
    }
    between();
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        // FILE_FLAG_OPEN_REPARSE_POINT: open a symlink swapped in after the first look as the
        // link itself, so its metadata says so and it is refused below (ONLN-25).
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000);
    }
    // O_NONBLOCK | O_NOFOLLOW: a FIFO swapped in after the first look opens without waiting
    // for a writer, and a symlink fails to open; the checks below refuse the FIFO (ONLN-25
    // review). The values come from libc, since they differ between architectures.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(|err| {
        // O_NOFOLLOW refuses a symlink swapped in after the first look (ELOOP); say what happened.
        let swapped = std::fs::symlink_metadata(path).is_ok_and(|now| now.file_type().is_symlink());
        fail(&if swapped {
            "changed while it was opened".to_owned()
        } else {
            err.to_string()
        })
    })?;
    let meta = file.metadata().map_err(|err| fail(&err.to_string()))?;
    // The first look saw a regular file, so anything else now was swapped in. A FIFO made at the
    // same path can reuse the removed file's inode, so the type is checked as well as dev and inode.
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(fail("changed while it was opened"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if (meta.dev(), meta.ino()) != (first.dev(), first.ino()) {
            return Err(fail("changed while it was opened"));
        }
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(fail("others can read it; it must be mode 0600"));
        }
    }
    // `take` bounds the read to the capacity, so the buffer never moves; it is wiped once the
    // key is copied out (ONLN-20).
    let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(JOIN_KEY_BYTES + 1));
    file.take(JOIN_KEY_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| fail(&err.to_string()))?;
    bytes
        .as_slice()
        .try_into()
        .map_err(|_| fail("is not 32 bytes"))
}

/// Writes 32 new random bytes to `path`, which must not exist: created atomically and, on
/// Unix, with mode 0600 from the start. Its directory is created if missing. Dev keys only.
#[cfg(feature = "tools")]
pub fn create_key_file(path: &Path) -> Result<[u8; JOIN_KEY_BYTES], KeyFileError> {
    use std::io::Write;
    let fail = |err: &dyn std::fmt::Display| KeyFileError(format!("{}: {err}", path.display()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| fail(&e))?;
    }
    let mut key = [0u8; JOIN_KEY_BYTES];
    // A key is secret randomness by design; nothing on the tick reads it.
    #[allow(clippy::disallowed_methods)]
    getrandom::fill(&mut key).map_err(|e| fail(&format!("random: {e}")))?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| fail(&e))?;
    file.write_all(&key).map_err(|e| fail(&e))?;
    file.sync_all().map_err(|e| fail(&e))?;
    Ok(key)
}

/// Reads the key file at `path`, or creates it when there is none. Dev keys only.
#[cfg(feature = "tools")]
pub fn read_or_create_key_file(path: &Path) -> Result<[u8; JOIN_KEY_BYTES], KeyFileError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => read_key_file(path),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => create_key_file(path),
        Err(err) => Err(KeyFileError(format!("{}: {err}", path.display()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_700_000_000;

    fn master() -> JoinKey {
        JoinKey::from_bytes(JOIN_KEY_ID, [0x42; 32])
    }

    fn key() -> SessionJoinKey {
        master().session_key(SessionId(0x5e55))
    }

    fn sealed() -> [u8; USER_DATA_BYTES] {
        JoinToken::seal(&key(), AccountId(0xacc), ClientId(77), NOW + 30)
    }

    #[cfg(not(target_family = "wasm"))]
    /// ONLN-20: a drop wipes a key's bytes, the master key's, a session key's and a clone's,
    /// checked through the test-only hook; the hex for the annotation is the key's, in one
    /// allocation of 64 bytes.
    #[test]
    fn a_drop_wipes_a_key_s_bytes() {
        wipe_hook::take();
        let master = JoinKey::from_bytes(JOIN_KEY_ID, [0x42; 32]);
        let session = master.session_key(SessionId(9));
        let copy = session.clone();
        let hex = session.annotation_hex();
        assert_eq!((hex.len(), hex.capacity()), (64, 64));
        let back = crate::agones::key_from_annotations(
            Some("00000000000000000000000000000009"),
            Some("1"),
            Some(&hex),
        );
        assert!(back.is_some_and(|k| k.bytes == session.bytes));
        assert_eq!(wipe_hook::take(), [[0u8; 32]], "the key read back");
        drop(master);
        drop(session);
        drop(copy);
        assert_eq!(wipe_hook::take(), [[0u8; 32]; 3]);
    }

    #[test]
    fn a_join_token_opens_with_its_key_and_connection() {
        let claims = JoinToken::open(&key(), &sealed(), ClientId(77), NOW).unwrap();
        assert_eq!(
            claims,
            JoinClaims {
                session: SessionId(0x5e55),
                account: AccountId(0xacc),
                expires: NOW + 30,
            }
        );
        assert!(sealed()[JOIN_TOKEN_BYTES..].iter().all(|b| *b == 0));
    }

    #[test]
    fn the_layout_and_derivation_are_r1_byte_for_byte() {
        // An independent reading of R1, from the review's text.
        let session = SessionId(0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10);
        let mut material = vec![0x42u8; 32];
        material.push(JOIN_KEY_ID);
        material.extend_from_slice(&session.0.to_le_bytes());
        let session_key = blake3::derive_key("eucalyptus online join v1", &material);
        let token = JoinToken::seal(
            &master().session_key(session),
            AccountId(9),
            ClientId(0x1122_3344_5566_7788),
            1234,
        );
        assert_eq!(token[0], 1);
        assert_eq!(token[1], JOIN_KEY_ID);
        assert_eq!(&token[2..8], &[0; 6]);
        assert_eq!(&token[8..24], &session.0.to_le_bytes());
        assert_eq!(&token[24..40], &9u128.to_le_bytes());
        assert_eq!(&token[40..48], &1234u64.to_le_bytes());
        let mut input = token[..48].to_vec();
        input.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        let tag = blake3::keyed_hash(&session_key, &input);
        assert_eq!(&token[48..64], &tag.as_bytes()[..16]);
    }

    #[test]
    fn a_join_token_refuses_another_key_connection_session_or_expiry() {
        let token = sealed();
        let other_master =
            JoinKey::from_bytes(JOIN_KEY_ID, [0x43; 32]).session_key(SessionId(0x5e55));
        assert_eq!(
            JoinToken::open(&other_master, &token, ClientId(77), NOW),
            Err(JoinError::Tag)
        );
        assert_eq!(
            JoinToken::open(&key(), &token, ClientId(78), NOW),
            Err(JoinError::Tag)
        );
        assert_eq!(
            JoinToken::open(&key(), &token, ClientId(77), NOW + 30),
            Err(JoinError::Expired)
        );
        assert!(JoinToken::open(&key(), &token, ClientId(77), NOW + 29).is_ok());
    }

    #[test]
    fn a_session_key_never_verifies_another_sessions_token() {
        let other = master().session_key(SessionId(0x5e56));
        assert_eq!(
            JoinToken::open(&other, &sealed(), ClientId(77), NOW),
            Err(JoinError::Tag)
        );
        // Even a key that claims the token's session, but was derived for another, fails.
        let forged = SessionJoinKey::from_bytes(JOIN_KEY_ID, SessionId(0x5e55), other.bytes);
        assert_eq!(
            JoinToken::open(&forged, &sealed(), ClientId(77), NOW),
            Err(JoinError::Tag)
        );
    }

    #[test]
    fn a_wrong_key_id_never_verifies() {
        let other_id =
            JoinKey::from_bytes(JOIN_KEY_ID + 1, [0x42; 32]).session_key(SessionId(0x5e55));
        assert_eq!(
            JoinToken::open(&other_id, &sealed(), ClientId(77), NOW),
            Err(JoinError::KeyId)
        );
        // The same bytes under another id derive another key: the tag fails too.
        let mut token = sealed();
        token[1] = JOIN_KEY_ID + 1;
        assert_eq!(
            JoinToken::open(&other_id, &token, ClientId(77), NOW),
            Err(JoinError::Tag)
        );
    }

    #[test]
    fn a_flipped_byte_never_verifies() {
        let token = sealed();
        for i in 0..USER_DATA_BYTES {
            for bit in 0..8 {
                let mut bad = token;
                bad[i] ^= 1 << bit;
                assert!(
                    JoinToken::open(&key(), &bad, ClientId(77), NOW).is_err(),
                    "byte {i} bit {bit}"
                );
            }
        }
        let mut bad = token;
        bad[1] ^= 1;
        assert_eq!(
            JoinToken::open(&key(), &bad, ClientId(77), NOW),
            Err(JoinError::KeyId)
        );
        let mut bad = token;
        bad[200] = 1;
        assert_eq!(
            JoinToken::open(&key(), &bad, ClientId(77), NOW),
            Err(JoinError::Padding)
        );
    }

    #[test]
    fn tags_compare_whole() {
        let a = [7u8; JOIN_TAG_BYTES];
        assert!(tags_equal(&a, &a));
        for i in 0..JOIN_TAG_BYTES {
            let mut b = a;
            b[i] ^= 0x80;
            assert!(!tags_equal(&a, &b));
        }
        assert!(!tags_equal(&a, &a[..15]));
    }

    #[test]
    fn the_key_never_prints() {
        let master = master();
        let session = master.session_key(SessionId(1));
        let gate = JoinGate::new(SessionId(1), session.clone());
        for text in [
            format!("{master:?}"),
            format!("{session:?}"),
            format!("{gate:?}"),
        ] {
            assert!(!text.contains("42") && !text.contains("66"), "{text}");
            for b in [master.bytes, session.bytes] {
                assert!(!text.contains(&format!("{:?}", &b[..4])), "{text}");
            }
        }
        assert_eq!(format!("{master:?}"), "JoinKey(..)");
        assert_eq!(format!("{session:?}"), "SessionJoinKey(..)");
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc_online_keys_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_mode(path: &Path, bytes: &[u8], mode: u32) {
        std::fs::write(path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let _ = mode;
    }

    #[test]
    fn key_files_follow_the_dev_key_rules() {
        let dir = temp("rules");
        let good = dir.join("good.key");
        write_mode(&good, &[9; 32], 0o600);
        assert_eq!(read_key_file(&good).unwrap(), [9; 32]);
        let short = dir.join("short.key");
        write_mode(&short, &[9; 31], 0o600);
        let long = dir.join("long.key");
        write_mode(&long, &[9; 33], 0o600);
        for bad in [&short, &long] {
            let err = read_key_file(bad).unwrap_err();
            assert!(err.0.contains("is not 32 bytes"), "{err}");
            assert!(!err.0.contains("9, 9"));
        }
        #[cfg(unix)]
        {
            for mode in [0o640, 0o604, 0o660, 0o644] {
                let open = dir.join(format!("open-{mode:o}.key"));
                write_mode(&open, &[9; 32], mode);
                assert!(read_key_file(&open).unwrap_err().0.contains("mode 0600"));
            }
            let link = dir.join("link.key");
            std::os::unix::fs::symlink(&good, &link).unwrap();
            assert!(read_key_file(&link).unwrap_err().0.contains("symlink"));
        }
        assert!(read_key_file(&dir.join("missing.key")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_oversized_key_file_is_refused_after_a_bounded_read() {
        let dir = temp("oversized");
        let big = dir.join("big.key");
        write_mode(&big, &vec![7; 1 << 20], 0o600);
        let err = read_key_file(&big).unwrap_err();
        assert!(err.0.contains("is not 32 bytes"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_swapped_in_after_the_check_is_refused() {
        let dir = temp("swap");
        let key = dir.join("swap.key");
        let open = dir.join("open.key");
        write_mode(&open, &[5; 32], 0o644);
        // A symlink to a file others can read, swapped in after the first look.
        write_mode(&key, &[9; 32], 0o600);
        let err = read_key_file_with(&key, || {
            std::fs::remove_file(&key).unwrap();
            std::os::unix::fs::symlink(&open, &key).unwrap();
        })
        .unwrap_err();
        assert!(err.0.contains("changed while it was opened"), "{err}");
        // A private regular file swapped in is refused too: it is not the file that was checked.
        std::fs::remove_file(&key).unwrap();
        write_mode(&key, &[9; 32], 0o600);
        let other = dir.join("other.key");
        write_mode(&other, &[6; 32], 0o600);
        let err = read_key_file_with(&key, || std::fs::rename(&other, &key).unwrap()).unwrap_err();
        assert!(err.0.contains("changed while it was opened"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// ONLN-25: a FIFO at the key path is refused without blocking the open.
    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_key_path_is_refused_without_blocking() {
        let dir = temp("fifo");
        let fifo = dir.join("join.key");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("mkfifo is not available; skipped");
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let _ = tx.send(read_key_file(&path));
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("reading a FIFO key path blocked");
        assert!(got.unwrap_err().0.contains("not a regular file"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// ONLN-25 review: a FIFO swapped in after the first look does not block the open, and is
    /// refused.
    #[cfg(unix)]
    #[test]
    fn a_fifo_swapped_in_after_the_check_is_refused_without_blocking() {
        let dir = temp("fifo_swap");
        let key = dir.join("join.key");
        write_mode(&key, &[9; 32], 0o600);
        let (tx, rx) = std::sync::mpsc::channel();
        let path = key.clone();
        std::thread::spawn(move || {
            let mut made = true;
            let got = read_key_file_with(&path, || {
                std::fs::remove_file(&path).unwrap();
                made = std::process::Command::new("mkfifo")
                    .arg(&path)
                    .status()
                    .is_ok_and(|s| s.success());
            });
            let _ = tx.send((made, got));
        });
        let (made, got) = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("opening a FIFO swapped in blocked");
        if made {
            let err = got.unwrap_err();
            assert!(err.0.contains("changed while it was opened"), "{err}");
        } else {
            eprintln!("mkfifo is not available; skipped");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// ONLN-25: on Windows a symlink swapped in after the first look is refused.
    #[cfg(windows)]
    #[test]
    fn a_symlink_swapped_in_after_the_check_is_refused_on_windows() {
        let dir = temp("swap_win");
        let key = dir.join("swap.key");
        let other = dir.join("other.key");
        write_mode(&key, &[9; 32], 0o600);
        write_mode(&other, &[5; 32], 0o600);
        let linked = std::cell::Cell::new(true);
        let err = read_key_file_with(&key, || {
            std::fs::remove_file(&key).unwrap();
            // Creating a symlink needs developer mode or admin rights on Windows.
            linked.set(std::os::windows::fs::symlink_file(&other, &key).is_ok());
        });
        if linked.get() {
            assert!(err.unwrap_err().0.contains("changed while it was opened"));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(feature = "tools")]
    #[test]
    fn a_created_key_file_is_private_and_never_overwritten() {
        let dir = temp("create");
        let path = dir.join("sub").join("join.key");
        let made = create_key_file(&path).unwrap();
        assert_eq!(read_key_file(&path).unwrap(), made);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(create_key_file(&path).is_err(), "create_new");
        assert_eq!(read_or_create_key_file(&path).unwrap(), made);
        let _ = std::fs::remove_dir_all(dir);
    }
}
