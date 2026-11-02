//! Dev sign-in (ONLN-02, `tools` only): the `dev` platform's tokens, minted by tools and dev
//! clients and checked by the services with the same code. A dev key is 32 random bytes
//! generated on the developer's machine, in a file only they can read; the repository holds
//! none.
//!
//! Token format v1, integers little-endian:
//!
//! ```text
//! token   = 0x01 || name_len:u8 || name || expires_s:u64 || tag[32]
//! name    = 1..=64 bytes of [A-Za-z0-9._-]
//! tag     = blake3::keyed_hash(sub_key, every byte before the tag)
//! sub_key = blake3::derive_key("eucalyptus online dev sign-in v1", dev_key)
//! ```
//!
//! A token can be replayed until it expires, as a platform ticket can: there is no replay
//! cache, because dev sign-in exists only in `tools` builds that listen on loopback.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The token format this module writes and reads.
pub const DEV_TOKEN_VERSION: u8 = 1;
/// The longest dev name.
pub const DEV_NAME_MAX: usize = 64;
/// How far ahead of now a dev token may expire.
pub const DEV_TOKEN_MAX_LIFE_S: u64 = 60 * 60;
/// The key file's length: 32 raw bytes.
pub const DEV_KEY_BYTES: usize = 32;

const SUB_KEY_CONTEXT: &str = "eucalyptus online dev sign-in v1";
const TAG_BYTES: usize = 32;

/// A dev sign-in key. `Debug` never shows it.
#[derive(Clone)]
pub struct DevKey([u8; DEV_KEY_BYTES]);

impl std::fmt::Debug for DevKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DevKey(..)")
    }
}

/// Why a dev key or token was refused. A service answers every token refusal with one
/// `Unauthenticated` message; this says which for tools and tests.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DevError {
    #[error("the dev name must be 1 to 64 bytes of A-Z, a-z, 0-9, '.', '_' or '-'")]
    BadName,
    #[error("the dev token is malformed")]
    Malformed,
    #[error("the dev token has expired")]
    Expired,
    #[error("the dev token expires too far ahead")]
    TooFarAhead,
    #[error("the dev token's tag does not match this key")]
    BadTag,
    #[error("dev key file {0}")]
    KeyFile(String),
}

impl DevKey {
    /// A new random key.
    pub fn generate() -> Result<Self, DevError> {
        let mut key = [0u8; DEV_KEY_BYTES];
        getrandom::fill(&mut key).map_err(|err| DevError::KeyFile(format!("random: {err}")))?;
        Ok(Self(key))
    }

    /// Reads the key at `path`: exactly 32 bytes. On Unix a symlink, or a file any group or
    /// other bit can reach, is refused.
    pub fn read(path: &Path) -> Result<Self, DevError> {
        let fail = |what: &str| DevError::KeyFile(format!("{}: {what}", path.display()));
        let meta = std::fs::symlink_metadata(path).map_err(|err| fail(&err.to_string()))?;
        if meta.file_type().is_symlink() {
            return Err(fail("is a symlink"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(fail("others can read it; it must be mode 0600"));
            }
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|mut f| f.read_to_end(&mut bytes))
            .map_err(|err| fail(&err.to_string()))?;
        let key: [u8; DEV_KEY_BYTES] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| fail("is not 32 bytes"))?;
        Ok(Self(key))
    }

    /// Writes a new random key to `path`, which must not exist: created atomically and, on
    /// Unix, with mode 0600 from the start. Its directory is created if missing.
    pub fn create(path: &Path) -> Result<Self, DevError> {
        let fail = |err: std::io::Error| DevError::KeyFile(format!("{}: {err}", path.display()));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(fail)?;
        }
        let key = Self::generate()?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(fail)?;
        file.write_all(&key.0).map_err(fail)?;
        file.sync_all().map_err(fail)?;
        Ok(key)
    }

    /// Reads the key at `path`, or creates it when there is none.
    pub fn read_or_create(path: &Path) -> Result<Self, DevError> {
        match std::fs::symlink_metadata(path) {
            Ok(_) => Self::read(path),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::create(path),
            Err(err) => Err(DevError::KeyFile(format!("{}: {err}", path.display()))),
        }
    }

    fn sub_key(&self) -> [u8; 32] {
        blake3::derive_key(SUB_KEY_CONTEXT, &self.0)
    }
}

/// Where the dev key lives by default: in the user's own config directory, never a shared temp
/// directory another local user could plant a file in.
pub fn default_key_path() -> Result<PathBuf, DevError> {
    euc_platform::known_dir("eucalyptus", euc_platform::KnownDir::Config)
        .map(|dir| dir.join("online").join("dev-sign-in.key"))
        .map_err(|err| DevError::KeyFile(err.to_string()))
}

fn name_ok(name: &[u8]) -> bool {
    (1..=DEV_NAME_MAX).contains(&name.len())
        && name
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A dev sign-in token for `name`, valid until `expires_s` (Unix seconds).
pub fn sign_in_token(key: &DevKey, name: &str, expires_s: u64) -> Result<Vec<u8>, DevError> {
    let name = name.as_bytes();
    if !name_ok(name) {
        return Err(DevError::BadName);
    }
    let mut token = Vec::with_capacity(2 + name.len() + 8 + TAG_BYTES);
    token.push(DEV_TOKEN_VERSION);
    token.push(name.len() as u8);
    token.extend_from_slice(name);
    token.extend_from_slice(&expires_s.to_le_bytes());
    let tag = blake3::keyed_hash(&key.sub_key(), &token);
    token.extend_from_slice(tag.as_bytes());
    Ok(token)
}

/// Checks a dev sign-in token at `now_s` and returns its name. The tag is compared in constant
/// time; every refusal is an error, never a panic.
pub fn verify_sign_in_token(key: &DevKey, token: &[u8], now_s: u64) -> Result<String, DevError> {
    let (&version, rest) = token.split_first().ok_or(DevError::Malformed)?;
    let (&len, rest) = rest.split_first().ok_or(DevError::Malformed)?;
    let len = usize::from(len);
    if version != DEV_TOKEN_VERSION || rest.len() != len + 8 + TAG_BYTES {
        return Err(DevError::Malformed);
    }
    let name = &rest[..len];
    if !name_ok(name) {
        return Err(DevError::BadName);
    }
    let expires_s = u64::from_le_bytes(rest[len..len + 8].try_into().expect("8 bytes"));
    let signed = &token[..token.len() - TAG_BYTES];
    let tag: [u8; TAG_BYTES] = token[token.len() - TAG_BYTES..]
        .try_into()
        .expect("32 bytes");
    // blake3::Hash's equality is constant time.
    if blake3::keyed_hash(&key.sub_key(), signed) != blake3::Hash::from_bytes(tag) {
        return Err(DevError::BadTag);
    }
    if expires_s < now_s {
        return Err(DevError::Expired);
    }
    if expires_s > now_s.saturating_add(DEV_TOKEN_MAX_LIFE_S) {
        return Err(DevError::TooFarAhead);
    }
    Ok(String::from_utf8(name.to_vec()).expect("checked ASCII"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_round_trips_and_every_refusal_is_an_error() {
        let key = DevKey::generate().unwrap();
        let other = DevKey::generate().unwrap();
        let now = 1_700_000_000;
        let token = sign_in_token(&key, "alice.dev-1", now + 60).unwrap();
        assert_eq!(
            verify_sign_in_token(&key, &token, now).unwrap(),
            "alice.dev-1"
        );
        assert_eq!(
            verify_sign_in_token(&other, &token, now),
            Err(DevError::BadTag)
        );
        assert_eq!(
            verify_sign_in_token(&key, &token, now + 61),
            Err(DevError::Expired)
        );
        let far = sign_in_token(&key, "alice", now + DEV_TOKEN_MAX_LIFE_S + 1).unwrap();
        assert_eq!(
            verify_sign_in_token(&key, &far, now),
            Err(DevError::TooFarAhead)
        );
        for bad in ["", "a b", "x\n", &"a".repeat(65), "é"] {
            assert_eq!(sign_in_token(&key, bad, now), Err(DevError::BadName));
        }
        // Every byte flipped, and every truncation: refused, never a panic.
        for i in 0..token.len() {
            let mut b = token.clone();
            b[i] ^= 0x20;
            assert!(verify_sign_in_token(&key, &b, now).is_err(), "byte {i}");
            assert!(verify_sign_in_token(&key, &token[..i], now).is_err());
        }
        assert!(!format!("{key:?}").contains(&format!("{:?}", key.0)));
    }
}
