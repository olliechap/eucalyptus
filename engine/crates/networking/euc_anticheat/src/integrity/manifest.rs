//! Build digests and the build manifest a server accepts (ACHT-06).
//!
//! A file's digest is plain blake3 of its raw bytes: the same value as the asset database's
//! `ContentHash::of` and `euc_package::Digest`, so packaging can fill a manifest from its
//! `PackageManifest` without hashing again. Domain separation applies only where a digest of
//! digests is built: the manifest id and the module set, each under its own blake3 `derive_key`
//! context. The RON text is never hashed, so line endings or a later `ron` release cannot change
//! an id.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The context of [`BuildManifest::manifest_digest`].
pub const MANIFEST_DIGEST_CONTEXT: &str = "eucalyptus anticheat 2026-11-02 build manifest v1";
/// The context of [`module_set_digest`].
pub const MODULE_SET_CONTEXT: &str = "eucalyptus anticheat 2026-11-02 module set v1";
/// The build manifest format this crate writes and the newest it reads.
pub const BUILD_MANIFEST_VERSION: u16 = 1;
/// The version of the fixed encoding [`BuildManifest::manifest_digest`] hashes.
const MANIFEST_ENCODING_VERSION: u32 = 1;

/// A blake3-256 digest anti-cheat compares: of one file, of a manifest or of a module set.
/// Its own type, so an asset `ContentHash` cannot be passed where a build digest is meant; a
/// file's digest has the same bytes as `ContentHash::of`, so converting one is
/// `BuildDigest(hash.0)` at the call site. Written as 64 lower-case hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct BuildDigest(pub [u8; 32]);

impl BuildDigest {
    /// All zeros. A client folds it into the module set for a listed module it cannot read, so
    /// its attestation mismatches instead of failing; no file's blake3 is all zeros in practice.
    pub const MISSING: Self = Self([0; 32]);

    /// blake3 of `bytes`, the digest of a file with these contents.
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        out
    }

    /// Reads 64 lower-case hex digits; anything else is `None`.
    pub fn from_hex(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (slot, [hi, lo]) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *slot = (nibble(*hi)? << 4) | nibble(*lo)?;
        }
        Some(Self(out))
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

impl fmt::Display for BuildDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for BuildDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BuildDigest({})", self.to_hex())
    }
}

impl Serialize for BuildDigest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for BuildDigest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::from_hex(&text)
            .ok_or_else(|| serde::de::Error::custom("expected 64 lower-case hex digits"))
    }
}

/// Why a build manifest was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("build manifest version {0} is newer than this reader ({BUILD_MANIFEST_VERSION})")]
    Newer(u16),
    #[error("build manifest version {0} is not one this reader reads ({BUILD_MANIFEST_VERSION})")]
    Unsupported(u16),
    #[error("build manifest: {0}")]
    Ron(String),
    #[error("build manifest: file name {name:?} is not a normalised package path: {why}")]
    BadName { name: String, why: &'static str },
    #[error("build manifest: modules are not sorted by name at {0:?}")]
    Unsorted(String),
    #[error("build manifest: {0:?} is listed twice")]
    Duplicate(String),
}

/// What a client platform package publishes so a server can check its clients: the executable
/// and the native modules it loads, each by name and file digest.
///
/// Names are relative to the package root (not to the executable's directory), with `/`
/// separators, and equal the package manifest's `PackagedFile::path` byte for byte. They are
/// compared and sorted as bytes, with no case folding or Unicode normalisation. Modules are
/// sorted by name with no duplicates, and the executable's name is not also a module's.
/// [`BuildManifest::new`] and [`BuildManifest::from_ron`] refuse anything else rather than fix
/// it, so every producer gives the same [`BuildManifest::manifest_digest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildManifest {
    pub version: u16,
    pub build_id: String,
    pub executable: (String, BuildDigest),
    pub modules: Vec<(String, BuildDigest)>,
}

/// What a manifest reader reads first, whatever the version.
#[derive(Deserialize)]
struct ManifestHeader {
    version: u16,
}

impl BuildManifest {
    /// A version-1 manifest, checked ([`BuildManifest::check`]). Unsorted modules are refused,
    /// not sorted.
    pub fn new(
        build_id: impl Into<String>,
        executable: (String, BuildDigest),
        modules: Vec<(String, BuildDigest)>,
    ) -> Result<Self, ManifestError> {
        let manifest = Self {
            version: BUILD_MANIFEST_VERSION,
            build_id: build_id.into(),
            executable,
            modules,
        };
        manifest.check()?;
        Ok(manifest)
    }

    /// Checks the version (only [`BUILD_MANIFEST_VERSION`] until a later reader exists), every
    /// name, and that modules are sorted with no duplicates.
    pub fn check(&self) -> Result<(), ManifestError> {
        if self.version > BUILD_MANIFEST_VERSION {
            return Err(ManifestError::Newer(self.version));
        }
        if self.version != BUILD_MANIFEST_VERSION {
            return Err(ManifestError::Unsupported(self.version));
        }
        check_name(&self.executable.0)?;
        for (name, _) in &self.modules {
            check_name(name)?;
            if *name == self.executable.0 {
                return Err(ManifestError::Duplicate(name.clone()));
            }
        }
        for pair in self.modules.windows(2) {
            match pair[0].0.as_bytes().cmp(pair[1].0.as_bytes()) {
                std::cmp::Ordering::Less => {}
                std::cmp::Ordering::Equal => {
                    return Err(ManifestError::Duplicate(pair[1].0.clone()))
                }
                std::cmp::Ordering::Greater => {
                    return Err(ManifestError::Unsorted(pair[1].0.clone()))
                }
            }
        }
        Ok(())
    }

    /// The manifest as RON. The host writes the file; this crate does no file IO.
    pub fn to_ron(&self) -> Result<String, ManifestError> {
        euc_reflect::to_ron(self).map_err(|err| ManifestError::Ron(err.to_string()))
    }

    /// Reads a manifest: refuses a newer version before reading the body, then checks it.
    pub fn from_ron(text: &str) -> Result<Self, ManifestError> {
        let header: ManifestHeader =
            euc_reflect::from_ron(text).map_err(|err| ManifestError::Ron(err.to_string()))?;
        if header.version > BUILD_MANIFEST_VERSION {
            return Err(ManifestError::Newer(header.version));
        }
        let manifest: Self =
            euc_reflect::from_ron(text).map_err(|err| ManifestError::Ron(err.to_string()))?;
        manifest.check()?;
        Ok(manifest)
    }

    /// The manifest id: blake3 in `derive_key` mode with [`MANIFEST_DIGEST_CONTEXT`] over a
    /// fixed encoding: `u32` LE encoding version (1); the `u64` LE length-prefixed UTF-8
    /// `build_id`; the length-prefixed executable name and its digest; the `u32` LE module
    /// count; and each module's length-prefixed name and digest in manifest order.
    pub fn manifest_digest(&self) -> BuildDigest {
        let mut hasher = blake3::Hasher::new_derive_key(MANIFEST_DIGEST_CONTEXT);
        hasher.update(&MANIFEST_ENCODING_VERSION.to_le_bytes());
        prefixed(&mut hasher, self.build_id.as_bytes());
        prefixed(&mut hasher, self.executable.0.as_bytes());
        hasher.update(&self.executable.1 .0);
        modules_into(&mut hasher, &self.modules);
        BuildDigest(*hasher.finalize().as_bytes())
    }

    /// The module-set digest a matching client attests ([`module_set_digest`]).
    pub fn module_digest(&self) -> BuildDigest {
        module_set_digest(&self.modules)
    }
}

/// The module-set digest: blake3 in `derive_key` mode with [`MODULE_SET_CONTEXT`] over the
/// `u32` LE module count and each module's `u64` LE length-prefixed name and digest, in the
/// order given. Names are included, so swapping two files' contents is a mismatch.
pub fn module_set_digest(modules: &[(String, BuildDigest)]) -> BuildDigest {
    let mut hasher = blake3::Hasher::new_derive_key(MODULE_SET_CONTEXT);
    modules_into(&mut hasher, modules);
    BuildDigest(*hasher.finalize().as_bytes())
}

fn modules_into(hasher: &mut blake3::Hasher, modules: &[(String, BuildDigest)]) {
    // A manifest never holds 4 billion modules; saturate rather than wrap if one ever did.
    let count = u32::try_from(modules.len()).unwrap_or(u32::MAX);
    hasher.update(&count.to_le_bytes());
    for (name, digest) in modules {
        prefixed(hasher, name.as_bytes());
        hasher.update(&digest.0);
    }
}

fn prefixed(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

/// A package path: non-empty, `/`-separated, relative, with no empty, `.` or `..` component,
/// no `\`, no NUL and no drive prefix.
fn check_name(name: &str) -> Result<(), ManifestError> {
    let bad = |why| {
        Err(ManifestError::BadName {
            name: name.to_owned(),
            why,
        })
    };
    let bytes = name.as_bytes();
    if bytes.is_empty() {
        return bad("empty");
    }
    if bytes[0] == b'/' {
        return bad("absolute");
    }
    if bytes.contains(&b'\\') {
        return bad("contains '\\'");
    }
    if bytes.contains(&0) {
        return bad("contains NUL");
    }
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return bad("drive prefix");
    }
    for component in name.split('/') {
        match component {
            "" => return bad("empty component"),
            "." | ".." => return bad("'.' or '..' component"),
            _ => {}
        }
    }
    Ok(())
}
