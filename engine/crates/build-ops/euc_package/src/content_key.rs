//! The content key a game's build carries (IO-37): the ed25519 public key its content package
//! must be signed with, compiled into the binary or wasm by the tool that signs the package.
//!
//! The tool gives the build [`CONTENT_KEY_ENV`], whose value is [`CONTENT_KEY_PREFIX`] and the
//! key in hex, and the game takes it with `euc_client::content_key!()`. The marker makes the key
//! findable in the finished program ([`find_content_keys`]), so a pack refuses a program that
//! trusts another key than the one that signs its content. Nothing reads the variable at run
//! time.

use euc_io::VerifyingKey;

use crate::digest::{hex_decode, hex_encode};
use crate::{PackageError, PublicKey};

/// The build variable that gives a game its content key. `euc_client::content_key!` reads it.
pub const CONTENT_KEY_ENV: &str = "EUC_CONTENT_KEY";
/// What the variable's value starts with; the public key follows, as 64 lowercase hex digits.
pub const CONTENT_KEY_PREFIX: &str = "euc-content-key:";
/// The hex digits after the prefix.
const KEY_DIGITS: usize = 64;

const fn is_key_digit(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

/// Whether `value` has the form of a [`CONTENT_KEY_ENV`] value, whether or not its digits name a
/// key. It is `const` so that a game's build fails on a malformed one.
pub const fn content_key_well_formed(value: &str) -> bool {
    let (value, prefix) = (value.as_bytes(), CONTENT_KEY_PREFIX.as_bytes());
    if value.len() != prefix.len() + KEY_DIGITS {
        return false;
    }
    let mut at = 0;
    while at < value.len() {
        let ok = if at < prefix.len() {
            value[at] == prefix[at]
        } else {
            is_key_digit(value[at])
        };
        if !ok {
            return false;
        }
        at += 1;
    }
    true
}

/// The [`CONTENT_KEY_ENV`] value that gives a build `key`.
pub fn content_key_value(key: &PublicKey) -> String {
    format!("{CONTENT_KEY_PREFIX}{}", hex_encode(key.as_bytes()))
}

/// The key in a [`CONTENT_KEY_ENV`] value. A malformed value, or one that is no valid key, is an
/// error, never "no key".
pub fn parse_content_key(value: &str) -> Result<VerifyingKey, PackageError> {
    let bad = |why: &str| PackageError::format("the content key", why);
    if !content_key_well_formed(value) {
        return Err(bad(&format!(
            "expected {CONTENT_KEY_PREFIX} and {KEY_DIGITS} lowercase hex digits"
        )));
    }
    let bytes: [u8; 32] = hex_decode(&value[CONTENT_KEY_PREFIX.len()..])
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| bad("its digits do not read"))?;
    VerifyingKey::from_bytes(bytes).map_err(|_| bad("it is not an ed25519 public key"))
}

#[cfg(feature = "tools")]
pub use tools::{
    find_content_keys, key_ids, pack_content_key, set_content_key, sign_content, value_of_key_file,
};

#[cfg(feature = "tools")]
mod tools {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::*;
    use crate::sign::SigningKey;
    use crate::verify::files_under;
    use crate::KeyKind;

    /// Every content key a finished program carries: the 64 lowercase hex digits after each
    /// [`CONTENT_KEY_PREFIX`] in it. What follows the digits is not looked at, since a program's
    /// strings are packed with nothing between them and the next may start with a hex digit. The
    /// bare prefix, which the client's parser holds, is not a key.
    pub fn find_content_keys(binary: &[u8]) -> BTreeSet<[u8; 32]> {
        let prefix = CONTENT_KEY_PREFIX.as_bytes();
        binary
            .windows(prefix.len() + KEY_DIGITS)
            .filter(|window| window.starts_with(prefix))
            .filter_map(|window| {
                let digits = std::str::from_utf8(&window[prefix.len()..]).ok()?;
                hex_decode(digits)?.try_into().ok()
            })
            .collect()
    }

    /// The ids of `keys`, for a message.
    pub fn key_ids(keys: &BTreeSet<[u8; 32]>) -> String {
        let ids: Vec<String> = keys
            .iter()
            .map(|key| crate::Digest::of(key).to_hex()[..16].to_string())
            .collect();
        ids.join(", ")
    }

    /// The content key a pack's own build carries: `key` when the content folder holds a `.mpak`,
    /// which the pack signs with it, else none, since a program with a key loads no loose content.
    pub fn pack_content_key(
        content: Option<&Path>,
        key: &PublicKey,
    ) -> Result<Option<String>, PackageError> {
        let Some(content) = content else {
            return Ok(None);
        };
        let packaged = files_under(content)?
            .iter()
            .any(|rel| Path::new(rel).extension().is_some_and(|ext| ext == "mpak"));
        Ok(packaged.then(|| content_key_value(key)))
    }

    /// Gives a game's build its content key, or takes the variable away, so one left in the
    /// environment decides nothing.
    pub fn set_content_key(build: &mut Command, value: Option<&str>) {
        match value {
            Some(value) => build.env(CONTENT_KEY_ENV, value),
            None => build.env_remove(CONTENT_KEY_ENV),
        };
    }

    /// The [`CONTENT_KEY_ENV`] value of the key in the file at `path`: a public key file, or a
    /// secret one, which must lie outside `project`.
    pub fn value_of_key_file(path: &Path, project: Option<&Path>) -> Result<String, PackageError> {
        let public = match PublicKey::load(path) {
            Ok(public) => public,
            Err(_) => SigningKey::load(path, project)?.public_key(),
        };
        Ok(content_key_value(&public))
    }

    /// Signs each of `packages` in place with the key in the file at `key`, which must lie
    /// outside `project`, and returns the key's id. Only the signature and the signed flag
    /// change, so a package's digest stays the same.
    pub fn sign_content(
        key: &Path,
        project: &Path,
        packages: &[PathBuf],
    ) -> Result<String, PackageError> {
        let key = SigningKey::load(key, Some(project))?;
        for package in packages {
            euc_io::sign_package(package, &key)
                .map_err(|err| PackageError::Invalid(format!("{}: {err}", package.display())))?;
        }
        Ok(key.public_key().key_id())
    }

    /// The one content key `binary` carries, `None` for none. Several, or one that is not a
    /// valid key, are refused: `what` names the program.
    pub(crate) fn the_content_key(
        what: &str,
        binary: &[u8],
    ) -> Result<Option<PublicKey>, PackageError> {
        let keys = find_content_keys(binary);
        if keys.len() > 1 {
            return Err(PackageError::Invalid(format!(
                "{what} carries more than one content key ({}): a game trusts one",
                key_ids(&keys)
            )));
        }
        keys.first()
            .map(|key| {
                // The kind is not in the program and nothing here asks it.
                PublicKey::from_bytes(KeyKind::Dev, *key).map_err(|err| {
                    PackageError::Invalid(format!(
                        "{what} carries a content key that is none: {err}"
                    ))
                })
            })
            .transpose()
    }
}
#[cfg(feature = "tools")]
pub(crate) use tools::the_content_key;

#[cfg(all(test, feature = "tools"))]
mod tests {
    use super::*;
    use crate::pack::tests::{mpak, temp_dir, test_key};
    use crate::sign::SigningKey;
    use crate::KeyKind;

    /// IO-37: a key is found whole wherever it lies in a program, once however often it is there;
    /// the bare prefix, a cut key and one in capitals are none.
    #[test]
    fn content_keys_are_found_whole_in_a_binary() {
        let one = test_key(KeyKind::Dev, "content-key-one").public_key();
        let two = test_key(KeyKind::Dev, "content-key-two").public_key();
        let value = content_key_value(&one);
        assert!(content_key_well_formed(&value));
        let key = parse_content_key(&value).unwrap();
        assert_eq!(key.as_bytes(), one.as_bytes());
        assert_eq!(key.id(), one.key_id(), "one id for a key everywhere");
        assert_eq!(value.len(), CONTENT_KEY_PREFIX.len() + 64);

        let found = |parts: &[&str]| find_content_keys(parts.concat().as_bytes());
        assert!(found(&["\0asm", CONTENT_KEY_PREFIX, "\0"]).is_empty());
        assert!(found(&[CONTENT_KEY_PREFIX, CONTENT_KEY_PREFIX]).is_empty());
        assert!(found(&["\0", &value[..value.len() - 1]]).is_empty());
        let capitals = value[CONTENT_KEY_PREFIX.len()..].to_uppercase();
        assert!(found(&[CONTENT_KEY_PREFIX, &capitals]).is_empty());
        // At the end, and packed against a next string that starts with hex digits.
        for tail in ["", "abc content", CONTENT_KEY_PREFIX] {
            let keys = found(&["\0asm", CONTENT_KEY_PREFIX, "x", &value, tail]);
            assert_eq!(keys.into_iter().collect::<Vec<_>>(), [*one.as_bytes()]);
        }
        let both = found(&[&value, "..", &content_key_value(&two), &value]);
        assert_eq!(both.len(), 2);
        let err = the_content_key(
            "game",
            format!("{value}{}", content_key_value(&two)).as_bytes(),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains(&one.key_id()) && err.contains(&two.key_id()),
            "{err}"
        );

        for bad in [
            String::new(),
            value[CONTENT_KEY_PREFIX.len()..].to_string(),
            format!("{value}0"),
            format!(" {value}"),
            value.to_uppercase(),
        ] {
            assert!(!content_key_well_formed(&bad), "{bad}");
            assert!(parse_content_key(&bad).is_err(), "{bad}");
        }
        // Well formed, but no point on the curve: an error, not "no key".
        let not_a_point = (0u8..=255)
            .map(|byte| [byte; 32])
            .find(|bytes| euc_io::VerifyingKey::from_bytes(*bytes).is_err())
            .unwrap();
        let bad = format!("{CONTENT_KEY_PREFIX}{}", hex_encode(&not_a_point));
        assert!(content_key_well_formed(&bad));
        assert!(parse_content_key(&bad).is_err());
        assert!(the_content_key("game", bad.as_bytes()).is_err());
    }

    /// IO-37: the pack's own build gets the pack's key when its content is packaged, and never
    /// one left in the environment.
    #[test]
    fn the_pack_build_sets_the_content_key() {
        let dir = temp_dir("content-key-build");
        let key = test_key(KeyKind::Dev, "pack-build").public_key();
        let env = |value: Option<&str>| {
            let mut build = std::process::Command::new("cargo");
            build.env(CONTENT_KEY_ENV, "stray");
            set_content_key(&mut build, value);
            build
                .get_envs()
                .find(|(name, _)| *name == CONTENT_KEY_ENV)
                .and_then(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()))
        };
        assert_eq!(pack_content_key(None, &key).unwrap(), None);
        std::fs::write(dir.join("readme.txt"), b"loose").unwrap();
        assert_eq!(pack_content_key(Some(&dir), &key).unwrap(), None);
        assert_eq!(env(None), None);
        std::fs::write(dir.join("content.mpak"), mpak(100, 1)).unwrap();
        let value = pack_content_key(Some(&dir), &key).unwrap();
        assert_eq!(value, Some(content_key_value(&key)));
        assert_eq!(env(value.as_deref()), value);
        assert!(pack_content_key(Some(&dir.join("missing")), &key).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// IO-37 C6: a content package is signed in place by a key outside the project only.
    #[test]
    fn signing_content_refuses_a_key_in_the_project() {
        let dir = temp_dir("sign-content");
        let project = dir.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let package = project.join("content.mpak");
        std::fs::write(&package, mpak(5_000, 2)).unwrap();
        let unsigned = std::fs::read(&package).unwrap();
        let digest = || {
            euc_io::PackageReader::open(&package, euc_io::VerifyMode::Never)
                .unwrap()
                .digest()
                .unwrap()
        };
        let before = digest();
        let key = SigningKey::generate(KeyKind::Dev).unwrap();
        let outside = dir.join("secrets/dev.key");
        key.save(&outside, Some(&project)).unwrap();
        let inside = project.join("dev.key");
        std::fs::copy(&outside, &inside).unwrap();
        let packages = [package.clone()];
        assert!(matches!(
            sign_content(&inside, &project, &packages),
            Err(PackageError::SecretInRepo(_))
        ));
        assert!(matches!(
            value_of_key_file(&inside, Some(&project)),
            Err(PackageError::SecretInRepo(_))
        ));
        assert_eq!(std::fs::read(&package).unwrap(), unsigned);

        let id = sign_content(&outside, &project, &packages).unwrap();
        assert_eq!(id, key.public_key().key_id());
        assert_eq!(digest(), before, "the digest leaves the signature out");
        euc_io::Vfs::new()
            .mount_package_verified(&package, &key.verifying_key())
            .unwrap();
        // The public half, which may lie in the project, gives the same value.
        let public = project.join("dev.key.pub");
        std::fs::copy(dir.join("secrets/dev.key.pub"), &public).unwrap();
        let value = content_key_value(&key.public_key());
        assert_eq!(value_of_key_file(&public, Some(&project)).unwrap(), value);
        assert_eq!(value_of_key_file(&outside, Some(&project)).unwrap(), value);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
