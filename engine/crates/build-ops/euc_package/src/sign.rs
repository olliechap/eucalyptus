//! ed25519 signatures over the manifest.
//!
//! The manifest lists every file with its blake3 hash, so one detached signature over the
//! manifest bytes (`manifest.sig`) covers the binary, the content and the notices. io-streaming
//! uses the same algorithm for `.mpak` Merkle roots.
//!
//! Secret keys are files outside the project (invariant 8: signing keys are not read from the
//! repo). Public keys are small RON files that may be committed. A key is marked `Dev` or
//! `Release`; dev keys cannot sign shipping packages, and strict verification refuses them.

use std::path::Path;

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::digest::{hex_decode, hex_encode};
use crate::{Digest, PackageError};

/// Signature algorithm name written into `manifest.sig`.
pub const SIGNATURE_ALGORITHM: &str = "ed25519";

/// Whether a key may sign shipping packages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyKind {
    /// For developer and test packages. Refused for shipping packages.
    Dev,
    /// For shipping packages. Lives in the studio's secret store.
    Release,
}

/// A public key someone trusts, with its kind.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PublicKey {
    pub kind: KeyKind,
    bytes: [u8; 32],
}

#[derive(Serialize, Deserialize)]
struct PublicKeyFile {
    kind: KeyKind,
    public_key: String,
}

/// `manifest.sig`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SignatureFile {
    algorithm: String,
    key_id: String,
    public_key: String,
    signature: String,
}

impl PublicKey {
    pub fn from_bytes(kind: KeyKind, bytes: [u8; 32]) -> Result<Self, PackageError> {
        VerifyingKey::from_bytes(&bytes).map_err(|err| PackageError::format("public key", err))?;
        Ok(Self { kind, bytes })
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.bytes
    }

    /// Short identifier: the first 16 hex digits of blake3 over the key.
    pub fn key_id(&self) -> String {
        Digest::of(&self.bytes).to_hex()[..16].to_string()
    }

    /// Reads a public key file (`<key>.pub`).
    pub fn load(path: &Path) -> Result<Self, PackageError> {
        let text = std::fs::read_to_string(path).map_err(|err| PackageError::io(path, err))?;
        Self::from_ron(&text).map_err(|err| match err {
            PackageError::Format { message, .. } => {
                PackageError::format(path.display().to_string(), message)
            }
            other => other,
        })
    }

    pub fn from_ron(text: &str) -> Result<Self, PackageError> {
        let file: PublicKeyFile =
            ron::from_str(text).map_err(|err| PackageError::format("public key", err))?;
        let bytes = hex_decode(&file.public_key)
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .ok_or_else(|| PackageError::format("public key", "expected 64 hex digits"))?;
        Self::from_bytes(file.kind, bytes)
    }

    pub fn to_ron(&self) -> String {
        format!(
            "// euc_package public key {}. Safe to share and commit.\n(\n    kind: {:?},\n    public_key: \"{}\",\n)\n",
            self.key_id(),
            self.kind,
            hex_encode(&self.bytes)
        )
    }
}

/// Checks `manifest.sig` against the manifest bytes with a trusted key. The key named inside
/// the signature file is only used to pick among `trusted`; it is never trusted by itself.
pub fn verify_signature(
    manifest_bytes: &[u8],
    signature_bytes: &[u8],
    trusted: &[PublicKey],
) -> Result<PublicKey, PackageError> {
    let bad = |why: &str| PackageError::BadSignature(format!("{}: {why}", crate::SIGNATURE_FILE));
    let text = std::str::from_utf8(signature_bytes).map_err(|_| bad("not UTF-8"))?;
    let file: SignatureFile = ron::from_str(text).map_err(|_| bad("does not read"))?;
    if file.algorithm != SIGNATURE_ALGORITHM {
        return Err(bad("unknown algorithm"));
    }
    let key = trusted
        .iter()
        .find(|key| hex_encode(&key.bytes) == file.public_key)
        .ok_or_else(|| bad(&format!("key {} is not trusted", file.key_id)))?;
    let signature: [u8; 64] = hex_decode(&file.signature)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| bad("signature is not 128 hex digits"))?;
    let verifying =
        VerifyingKey::from_bytes(&key.bytes).map_err(|_| bad("trusted key does not read"))?;
    verifying
        .verify_strict(manifest_bytes, &Signature::from_bytes(&signature))
        .map_err(|_| bad("does not match the manifest"))?;
    Ok(*key)
}

#[cfg(feature = "tools")]
pub(crate) use tools::refuse_inside;
#[cfg(feature = "tools")]
pub use tools::SigningKey;

#[cfg(feature = "tools")]
mod tools {
    use std::fmt;
    use std::path::{Path, PathBuf};

    use ed25519_dalek::Signer;
    use serde::{Deserialize, Serialize};

    use super::{KeyKind, PublicKey, SignatureFile, SIGNATURE_ALGORITHM};
    use crate::digest::{hex_decode, hex_encode};
    use crate::{PackageError, PackageManifest};

    /// A secret signing key, loaded from a file outside the project.
    pub struct SigningKey {
        kind: KeyKind,
        inner: ed25519_dalek::SigningKey,
    }

    #[derive(Serialize, Deserialize)]
    struct SecretKeyFile {
        kind: KeyKind,
        secret: String,
    }

    impl fmt::Debug for SigningKey {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("SigningKey")
                .field("kind", &self.kind)
                .field("key_id", &self.public_key().key_id())
                .finish_non_exhaustive()
        }
    }

    impl SigningKey {
        /// A new key from the operating system's random source.
        pub fn generate(kind: KeyKind) -> Result<Self, PackageError> {
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed).map_err(|err| PackageError::Tool {
                tool: "getrandom".into(),
                message: err.to_string(),
            })?;
            Ok(Self::from_seed(kind, seed))
        }

        /// A key from 32 secret bytes. Tests use fixed seeds; real keys come from
        /// [`SigningKey::generate`].
        pub fn from_seed(kind: KeyKind, seed: [u8; 32]) -> Self {
            Self {
                kind,
                inner: ed25519_dalek::SigningKey::from_bytes(&seed),
            }
        }

        pub fn kind(&self) -> KeyKind {
            self.kind
        }

        /// The key as io-streaming's `.mpak` verifier takes it.
        pub fn verifying_key(&self) -> euc_io::VerifyingKey {
            euc_io::VerifyingKey::from_bytes(self.inner.verifying_key().to_bytes())
                .expect("a signing key's public half is a valid point")
        }

        #[cfg(test)]
        pub(crate) fn inner_bytes(&self) -> &[u8; 32] {
            self.inner.as_bytes()
        }

        pub fn public_key(&self) -> PublicKey {
            PublicKey {
                kind: self.kind,
                bytes: self.inner.verifying_key().to_bytes(),
            }
        }

        /// Reads a secret key file. Refuses a file inside `project_root`.
        pub fn load(path: &Path, project_root: Option<&Path>) -> Result<Self, PackageError> {
            refuse_inside(path, project_root)?;
            let text = std::fs::read_to_string(path).map_err(|err| PackageError::io(path, err))?;
            let file: SecretKeyFile = ron::from_str(&text)
                .map_err(|_| PackageError::format(path.display().to_string(), "not a key file"))?;
            let seed: [u8; 32] = hex_decode(&file.secret)
                .and_then(|bytes| bytes.try_into().ok())
                .ok_or_else(|| {
                    PackageError::format(path.display().to_string(), "secret is not 64 hex digits")
                })?;
            Ok(Self::from_seed(file.kind, seed))
        }

        /// Writes the secret key to `path` (owner-only on Unix) and the public key beside it
        /// as `<path>.pub`. Refuses a path inside `project_root` and an existing file.
        pub fn save(&self, path: &Path, project_root: Option<&Path>) -> Result<(), PackageError> {
            refuse_inside(path, project_root)?;
            if path.exists() {
                return Err(PackageError::Invalid(format!(
                    "{} already exists; keys are never overwritten",
                    path.display()
                )));
            }
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
            }
            let secret = format!(
                "// euc_package secret key {}. Keep it out of the repo.\n(\n    kind: {:?},\n    secret: \"{}\",\n)\n",
                self.public_key().key_id(),
                self.kind,
                hex_encode(self.inner.as_bytes())
            );
            write_private(path, secret.as_bytes())?;
            let mut public = path.as_os_str().to_owned();
            public.push(".pub");
            let public = PathBuf::from(public);
            std::fs::write(&public, self.public_key().to_ron())
                .map_err(|err| PackageError::io(&public, err))
        }

        /// The detached signature file for `manifest_bytes`. Refuses a dev key for a
        /// shipping manifest.
        pub fn sign_manifest(
            &self,
            manifest: &PackageManifest,
            manifest_bytes: &[u8],
        ) -> Result<Vec<u8>, PackageError> {
            if manifest.shipping && self.kind == KeyKind::Dev {
                return Err(PackageError::DevKeyForShipping);
            }
            let public = self.public_key();
            let signature = self.inner.sign(manifest_bytes);
            let file = SignatureFile {
                algorithm: SIGNATURE_ALGORITHM.into(),
                key_id: public.key_id(),
                public_key: hex_encode(public.as_bytes()),
                signature: hex_encode(&signature.to_bytes()),
            };
            let config = ron::ser::PrettyConfig::new()
                .new_line("\n")
                .indentor("    ")
                .struct_names(false);
            let mut text = ron::ser::to_string_pretty(&file, config)
                .map_err(|err| PackageError::format(crate::SIGNATURE_FILE, err))?;
            text.push('\n');
            Ok(text.into_bytes())
        }
    }

    /// Signs `.mpak` Merkle roots with the same key as the manifest (io-streaming's
    /// [`euc_io::sign_package`]).
    impl euc_io::PackageSigner for SigningKey {
        fn public_key(&self) -> [u8; 32] {
            self.inner.verifying_key().to_bytes()
        }

        fn sign(&self, message: &[u8]) -> [u8; 64] {
            self.inner.sign(message).to_bytes()
        }
    }

    /// Fails when `path` resolves inside `root`. The key file may not exist yet, so a part that
    /// does not exist is taken as written. Both the path as the system walks it and a purely
    /// lexical reading (`..` removed first) must fall outside `root`. A `root` that does not exist
    /// is an error: nothing would be inside it.
    pub(crate) fn refuse_inside(path: &Path, root: Option<&Path>) -> Result<(), PackageError> {
        let Some(root) = root else {
            return Ok(());
        };
        let root = root
            .canonicalize()
            .map_err(|err| PackageError::io(root, err))?;
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|err| PackageError::io(path, err))?
                .join(path)
        };
        let walked = walk(&absolute);
        let lexical = walk(&normalize(&absolute));
        if walked.starts_with(&root) || lexical.starts_with(&root) {
            Err(PackageError::SecretInRepo(path.display().to_string()))
        } else {
            Ok(())
        }
    }

    /// `path` as the system walks it once its missing folders are made: links are followed part
    /// by part, so a `..` after one leaves the folder the link names.
    fn walk(path: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for part in path.components() {
            match part {
                std::path::Component::ParentDir => {
                    out.pop();
                }
                std::path::Component::CurDir => {}
                other => {
                    out.push(other);
                    if let Ok(found) = out.canonicalize() {
                        out = found;
                    }
                }
            }
        }
        out
    }

    /// Removes `.` and `..` components without touching the file system.
    fn normalize(path: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for part in path.components() {
            match part {
                std::path::Component::ParentDir => {
                    out.pop();
                }
                std::path::Component::CurDir => {}
                other => out.push(other),
            }
        }
        out
    }

    fn write_private(path: &Path, bytes: &[u8]) -> Result<(), PackageError> {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(path)
            .map_err(|err| PackageError::io(path, err))?;
        file.write_all(bytes)
            .map_err(|err| PackageError::io(path, err))
    }
}

#[cfg(all(test, feature = "tools"))]
mod tests {
    use super::*;
    use crate::manifest::tests::sample;

    fn test_key(kind: KeyKind, label: &str) -> SigningKey {
        // A key generated for this test only, never written into the repo.
        SigningKey::from_seed(kind, Digest::of(label.as_bytes()).0)
    }

    #[test]
    fn signature_verifies_and_tamper_fails() {
        let key = test_key(KeyKind::Dev, "sign-test");
        let mut manifest = sample();
        let bytes = manifest.seal().unwrap();
        let sig = key.sign_manifest(&manifest, &bytes).unwrap();
        let trusted = [key.public_key()];
        let used = verify_signature(&bytes, &sig, &trusted).unwrap();
        assert_eq!(used.kind, KeyKind::Dev);

        let mut flipped = bytes.clone();
        let last = flipped.len() - 3;
        flipped[last] ^= 1;
        assert!(matches!(
            verify_signature(&flipped, &sig, &trusted),
            Err(PackageError::BadSignature(_))
        ));
        let other = test_key(KeyKind::Dev, "someone-else");
        assert!(matches!(
            verify_signature(&bytes, &sig, &[other.public_key()]),
            Err(PackageError::BadSignature(_))
        ));
        let forged = String::from_utf8(sig.clone()).unwrap().replace(
            &hex_encode(key.public_key().as_bytes()),
            &hex_encode(other.public_key().as_bytes()),
        );
        assert!(verify_signature(&bytes, forged.as_bytes(), &[other.public_key()]).is_err());
        assert!(verify_signature(&bytes, b"garbage", &trusted).is_err());
    }

    #[test]
    fn dev_keys_cannot_sign_shipping_packages() {
        let mut manifest = sample();
        manifest.shipping = true;
        let bytes = manifest.seal().unwrap();
        assert!(matches!(
            test_key(KeyKind::Dev, "dev").sign_manifest(&manifest, &bytes),
            Err(PackageError::DevKeyForShipping)
        ));
        test_key(KeyKind::Release, "release")
            .sign_manifest(&manifest, &bytes)
            .unwrap();
    }

    #[test]
    fn keys_save_outside_the_project_only_and_load_back() {
        let dir = std::env::temp_dir().join(format!("euc-package-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let project = dir.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let key = SigningKey::generate(KeyKind::Dev).unwrap();
        assert!(matches!(
            key.save(&project.join("keys/dev.key"), Some(&project)),
            Err(PackageError::SecretInRepo(_))
        ));
        let sneaky = dir.join("elsewhere/missing/../../project/keys/dev.key");
        assert!(matches!(
            key.save(&sneaky, Some(&project)),
            Err(PackageError::SecretInRepo(_))
        ));
        assert!(!project.join("keys/dev.key").exists());
        // A missing folder and a `..` after a link into the project: the system makes the folder
        // and lands in the project, though neither the text nor any existing part says so.
        #[cfg(unix)]
        {
            std::fs::create_dir_all(project.join("sub")).unwrap();
            std::os::unix::fs::symlink(project.join("sub"), dir.join("link")).unwrap();
            assert!(matches!(
                key.save(&dir.join("link/../new/../keys/dev.key"), Some(&project)),
                Err(PackageError::SecretInRepo(_))
            ));
            assert!(!project.join("new").exists() && !project.join("keys").exists());
        }
        // A project that is not there holds nothing, so it cannot clear a key.
        assert!(key
            .save(&dir.join("secrets/typo.key"), Some(&dir.join("projcet")))
            .is_err());
        let outside = dir.join("secrets/dev.key");
        key.save(&outside, Some(&project)).unwrap();
        assert!(key.save(&outside, Some(&project)).is_err());
        let loaded = SigningKey::load(&outside, Some(&project)).unwrap();
        assert_eq!(loaded.public_key(), key.public_key());
        let public = PublicKey::load(&dir.join("secrets/dev.key.pub")).unwrap();
        assert_eq!(public, key.public_key());
        assert!(!format!("{loaded:?}").contains(&hex_encode(key.inner_bytes())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&outside).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::copy(&outside, project.join("dev.key")).unwrap();
        assert!(matches!(
            SigningKey::load(&project.join("dev.key"), Some(&project)),
            Err(PackageError::SecretInRepo(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
