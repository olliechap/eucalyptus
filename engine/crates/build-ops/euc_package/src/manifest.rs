//! `PackageManifest`: what one installable product contains, written the same way every time.
//!
//! The manifest is RON (`manifest.mpman`). Its `manifest_hash` is blake3 over the file's bytes
//! with that field's value replaced by zeros, so the hash checks the exact bytes on disk and
//! does not depend on how a later `ron` release would format the same struct.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::digest::{hex_decode, hex_encode};
use crate::target::PlatformTarget;
use crate::{Digest, PackageError};

/// File name of the manifest at the package root.
pub const MANIFEST_FILE: &str = "manifest.mpman";
/// File name of the detached manifest signature at the package root.
pub const SIGNATURE_FILE: &str = "manifest.sig";
/// File name of the client's build manifest for anti-cheat at the package root (PKG-13): an
/// unlisted sidecar written after the manifest is sealed, so the build id does not depend on it.
/// The same name as `euc_anticheat::integrity::INTEGRITY_FILE`.
pub const INTEGRITY_FILE: &str = "integrity.ron";
/// Manifest layout version. Readers refuse other values.
pub const MANIFEST_FORMAT: u32 = 2;
/// The pinned content-defined chunking algorithm (`fastcdc` crate, `v2020` module).
pub const CDC_ALGORITHM: &str = "fastcdc-v2020";

/// The build a package came from. Derived from the package contents unless CI supplies one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct BuildId(pub u128);

impl BuildId {
    /// The first 16 bytes of a digest.
    pub fn from_digest(digest: Digest) -> Self {
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest.0[..16]);
        Self(u128::from_be_bytes(bytes))
    }

    pub fn to_hex(self) -> String {
        hex_encode(&self.0.to_be_bytes())
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        let bytes: [u8; 16] = hex_decode(text)?.try_into().ok()?;
        Some(Self(u128::from_be_bytes(bytes)))
    }
}

impl fmt::Display for BuildId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for BuildId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BuildId({})", self.to_hex())
    }
}

impl Serialize for BuildId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for BuildId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::from_hex(&text)
            .ok_or_else(|| serde::de::Error::custom("expected 32 lower-case hex digits"))
    }
}

/// Content-defined chunking parameters. Part of the manifest, so a change to the algorithm or
/// the sizes is visible and every chunk can be traced to the cut that made it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChunkParams {
    pub algorithm: String,
    pub min: u32,
    pub avg: u32,
    pub max: u32,
}

impl ChunkParams {
    /// The spec's default average, 128 KiB (`package.chunk_avg_kib`).
    pub const DEFAULT_AVG_KIB: u32 = 128;

    /// FastCDC v2020 with `avg_kib` as the average and the spec's 1:4:16 spread
    /// (32, 128 and 512 KiB by default).
    pub fn from_avg_kib(avg_kib: u32) -> Result<Self, PackageError> {
        if !(32..=512).contains(&avg_kib) {
            return Err(PackageError::Invalid(format!(
                "chunk average {avg_kib} KiB is outside 32 to 512 KiB"
            )));
        }
        let avg = avg_kib * 1024;
        Ok(Self {
            algorithm: CDC_ALGORITHM.into(),
            min: avg / 4,
            avg,
            max: avg * 4,
        })
    }
}

impl Default for ChunkParams {
    fn default() -> Self {
        Self::from_avg_kib(Self::DEFAULT_AVG_KIB).expect("default chunk size is in range")
    }
}

/// One chunk of a file: its blake3 hash and length. Written as `"<hex>:<size>"` so a manifest
/// with many chunks stays one line per chunk.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ChunkRef {
    pub hash: Digest,
    pub size: u32,
}

impl Serialize for ChunkRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("{}:{}", self.hash.to_hex(), self.size))
    }
}

impl<'de> Deserialize<'de> for ChunkRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let parsed = text.split_once(':').and_then(|(hash, size)| {
            Some(ChunkRef {
                hash: Digest::from_hex(hash)?,
                size: size.parse().ok().filter(|size| *size > 0)?,
            })
        });
        parsed.ok_or_else(|| serde::de::Error::custom("expected \"<hex hash>:<size>\""))
    }
}

/// What a file is for. Patch planning and verification read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FileRole {
    /// The game binary.
    Executable,
    /// Files beside the binary: shared libraries and loose runtime data.
    Runtime,
    /// Cooked loose content.
    Content,
    /// A `.mpak` content package.
    Package,
    /// The cooked runtime asset registry (`.mreg`).
    Registry,
    /// The materials PSO payload.
    Pso,
    /// `NOTICES.txt` and `notices.json`.
    Notices,
    /// Platform bundle metadata, such as a macOS `Info.plist`.
    Bundle,
}

/// One file of the install image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackagedFile {
    /// Relative to the package root, `/`-separated.
    pub path: String,
    pub size: u64,
    pub hash: Digest,
    pub role: FileRole,
    pub executable: bool,
    /// FastCDC chunks in file order. Their sizes add up to `size`.
    pub chunks: Vec<ChunkRef>,
}

/// A `.mpak`'s Merkle root over its blocks, as io-streaming wrote it, and whether packaging
/// signed it. `verify_install` checks the package through this root (manifest format 2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpakRoot {
    pub path: String,
    pub root: Digest,
    pub signed: bool,
    /// The bytes before the package's data: its header and tables (io-streaming's
    /// `PackageHeader::table_len`). A patch fetches them in its `Boot` phase, so a client can
    /// read the new package's tables before its data arrives (PKG-06). Absent from manifests
    /// written before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_len: Option<u64>,
}

/// A `.mpak` package and where it mounts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpakEntry {
    pub path: String,
    /// blake3 of the whole `.mpak` file.
    pub hash: Digest,
    /// Higher wins. Matches io-streaming's mount stack: patch over DLC over base.
    pub mount_priority: i32,
    /// Opaque; online services interprets it.
    pub entitlement: Option<String>,
}

impl MpakEntry {
    /// io-streaming's mount priority for base packages.
    pub const BASE_PRIORITY: i32 = 50;
    /// io-streaming's mount priority for DLC and live content.
    pub const DLC_PRIORITY: i32 = 90;
    /// io-streaming's mount priority for patch overlays.
    pub const PATCH_PRIORITY: i32 = 100;
}

/// The materials cook's PSO payload, shipped beside the game. Opaque here: packaging hashes and
/// copies it, and the warm-up hands each manifest entry to the pipeline cache.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PsoPayloadRef {
    /// Payload folder, relative to the package root.
    pub dir: String,
    /// The PSO manifest file (`pso_manifest.ron`), relative to the package root.
    pub manifest: String,
    /// blake3 over the payload's file list and file hashes.
    pub hash: Digest,
    /// Entries in the PSO manifest.
    pub entries: u32,
    /// The installer or first launch must run the PSO warm-up.
    pub prewarm: bool,
}

/// Where the notices files are and what they cover.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticesRef {
    pub text: String,
    pub json: String,
    pub crates: u32,
    pub assets: u32,
}

/// What a package did about its binary's symbols (TELE-06).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolsRecord {
    /// Published to the symbol store under the binary's GNU build-id (hex) before the binary
    /// was stripped. A crash report from this build names the same id.
    Published { id: String },
    /// Shipped stripped with nothing published (`--no-symbols`): its crashes cannot be read.
    Declined,
    /// The target's binaries are not ELF files, the only kind the publish step reads.
    Unsupported,
}

/// One installable product for one platform.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageManifest {
    pub format: u32,
    pub product: String,
    pub version: String,
    pub build_id: BuildId,
    /// Build profile name, such as `client-ship` or `release`.
    pub profile: String,
    /// A shipping package: dev keys may not sign it, and installers refuse dev signatures.
    pub shipping: bool,
    pub target: PlatformTarget,
    pub cdc: ChunkParams,
    /// Path of the game binary.
    pub executable: String,
    /// Every file of the image except the manifest and its signature, sorted by path.
    pub files: Vec<PackagedFile>,
    pub mpaks: Vec<MpakEntry>,
    /// Each `.mpak`'s Merkle root, by path. Format 1 manifests have none.
    #[serde(default)]
    pub mpak_roots: Vec<MpakRoot>,
    /// The cooked runtime registry (`.mreg`), when the cook made one.
    pub registry: Option<Digest>,
    pub pso_payload: Option<PsoPayloadRef>,
    pub notices: NoticesRef,
    /// What was done about the executable's symbols. Absent from a dev package that chose
    /// nothing and from manifests written before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols: Option<SymbolsRecord>,
    /// blake3 of this file's bytes with this value written as zeros.
    pub manifest_hash: Digest,
}

const HASH_FIELD: &str = "manifest_hash: \"";

impl PackageManifest {
    /// Fills in `manifest_hash` and returns the canonical bytes. The same manifest always
    /// gives the same bytes.
    pub fn seal(&mut self) -> Result<Vec<u8>, PackageError> {
        self.validate()?;
        self.manifest_hash = Digest::ZERO;
        let zeroed = self.to_ron()?;
        self.manifest_hash = Digest::of(zeroed.as_bytes());
        let sealed = self.to_ron()?;
        debug_assert_eq!(sealed.len(), zeroed.len());
        Ok(sealed.into_bytes())
    }

    /// Reads a manifest and checks its hash against the bytes. A changed byte anywhere is
    /// [`PackageError::HashMismatch`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PackageError> {
        let text =
            std::str::from_utf8(bytes).map_err(|err| PackageError::format(MANIFEST_FILE, err))?;
        let manifest: Self =
            ron::from_str(text).map_err(|err| PackageError::format(MANIFEST_FILE, err))?;
        if !(1..=MANIFEST_FORMAT).contains(&manifest.format) {
            return Err(PackageError::format(
                MANIFEST_FILE,
                format!("format {} is not {MANIFEST_FORMAT}", manifest.format),
            ));
        }
        let field = format!("{HASH_FIELD}{}\"", manifest.manifest_hash.to_hex());
        if text.matches(&field).count() != 1 {
            return Err(PackageError::HashMismatch);
        }
        let zeroed = text.replacen(&field, &format!("{HASH_FIELD}{}\"", "0".repeat(64)), 1);
        if Digest::of(zeroed.as_bytes()) != manifest.manifest_hash {
            return Err(PackageError::HashMismatch);
        }
        manifest.validate()?;
        Ok(manifest)
    }

    /// The manifest as RON, with whatever `manifest_hash` holds now.
    pub fn to_ron(&self) -> Result<String, PackageError> {
        let config = ron::ser::PrettyConfig::new()
            .new_line("\n")
            .indentor("    ")
            .struct_names(false)
            .separate_tuple_members(false)
            .enumerate_arrays(false)
            .compact_arrays(false);
        let mut text = ron::ser::to_string_pretty(self, config)
            .map_err(|err| PackageError::format(MANIFEST_FILE, err))?;
        text.push('\n');
        Ok(text)
    }

    pub fn file(&self, path: &str) -> Option<&PackagedFile> {
        self.files
            .binary_search_by(|file| file.path.as_str().cmp(path))
            .ok()
            .map(|index| &self.files[index])
    }

    /// Bytes of every file in the image.
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    /// Structural checks: safe sorted paths, and every reference names a file of the right role.
    pub fn validate(&self) -> Result<(), PackageError> {
        let invalid = |message: String| Err(PackageError::Invalid(message));
        check_name("product", &self.product)?;
        check_name("version", &self.version)?;
        if self.profile.is_empty() || self.profile.contains(['"', '\n']) {
            return invalid(format!("profile {:?} is not a profile name", self.profile));
        }
        for pair in self.files.windows(2) {
            if pair[0].path >= pair[1].path {
                return invalid(format!(
                    "files are not sorted and unique at {}",
                    pair[1].path
                ));
            }
        }
        for file in &self.files {
            check_rel_path(&file.path)?;
            if file.path == MANIFEST_FILE || file.path == SIGNATURE_FILE {
                return invalid(format!("{} is reserved for the manifest", file.path));
            }
            if file.path == INTEGRITY_FILE {
                return invalid(format!(
                    "{} is reserved for the client's anti-cheat build manifest (PKG-13)",
                    file.path
                ));
            }
            let chunked: u64 = file.chunks.iter().map(|chunk| u64::from(chunk.size)).sum();
            if chunked != file.size {
                return invalid(format!("{}: chunks do not add up to the size", file.path));
            }
        }
        let role_of = |path: &str, role: FileRole| match self.file(path) {
            Some(file) if file.role == role => Ok(file),
            _ => Err(PackageError::Invalid(format!(
                "{path} is not a {role:?} file of the package"
            ))),
        };
        let exe = role_of(&self.executable, FileRole::Executable)?;
        if !exe.executable {
            return invalid(format!("{} is not marked executable", exe.path));
        }
        for pair in self.mpaks.windows(2) {
            if pair[0].path >= pair[1].path {
                return invalid("mpaks are not sorted and unique".into());
            }
        }
        for mpak in &self.mpaks {
            if role_of(&mpak.path, FileRole::Package)?.hash != mpak.hash {
                return invalid(format!("{}: hash differs from its file", mpak.path));
            }
        }
        for pair in self.mpak_roots.windows(2) {
            if pair[0].path >= pair[1].path {
                return invalid("mpak roots are not sorted and unique".into());
            }
        }
        for root in &self.mpak_roots {
            if !self.mpaks.iter().any(|mpak| mpak.path == root.path) {
                return invalid(format!("{}: a Merkle root for no listed mpak", root.path));
            }
            if let Some(table_len) = root.table_len
                && self
                    .file(&root.path)
                    .is_none_or(|file| table_len > file.size)
            {
                return invalid(format!("{}: its tables run past the file", root.path));
            }
        }
        if let Some(registry) = self.registry
            && !self
                .files
                .iter()
                .any(|file| file.role == FileRole::Registry && file.hash == registry)
        {
            return invalid("the registry hash names no registry file".into());
        }
        if let Some(pso) = &self.pso_payload {
            check_rel_path(&pso.dir)?;
            role_of(&pso.manifest, FileRole::Pso)?;
            if !pso.manifest.starts_with(&format!("{}/", pso.dir)) {
                return invalid("the PSO manifest is outside its payload folder".into());
            }
        }
        role_of(&self.notices.text, FileRole::Notices)?;
        role_of(&self.notices.json, FileRole::Notices)?;
        Ok(())
    }
}

/// A product or version name: letters, digits, `.`, `_`, `-` and `+`, at most 64 characters.
pub(crate) fn check_name(what: &str, text: &str) -> Result<(), PackageError> {
    let ok = !text.is_empty()
        && text.len() <= 64
        && !text.starts_with(['.', '-'])
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'));
    if ok {
        Ok(())
    } else {
        Err(PackageError::Invalid(format!(
            "{what} {text:?} must be letters, digits, '.', '_', '-' or '+'"
        )))
    }
}

/// A package path: relative, `/`-separated, no `.` or `..`, no empty segment, no backslash,
/// drive colon, quote or control character.
pub(crate) fn check_rel_path(path: &str) -> Result<(), PackageError> {
    let bad = path.is_empty()
        || path.len() > 1024
        || path.starts_with('/')
        || path
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | ':' | '"'))
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if bad {
        Err(PackageError::BadPath(path.to_string()))
    } else {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::target::{Arch, PcOs, PcStore};

    pub(crate) fn file(path: &str, role: FileRole, bytes: &[u8]) -> PackagedFile {
        PackagedFile {
            path: path.into(),
            size: bytes.len() as u64,
            hash: Digest::of(bytes),
            role,
            executable: role == FileRole::Executable,
            chunks: if bytes.is_empty() {
                Vec::new()
            } else {
                vec![ChunkRef {
                    hash: Digest::of(bytes),
                    size: bytes.len() as u32,
                }]
            },
        }
    }

    pub(crate) fn sample() -> PackageManifest {
        let mut files = vec![
            file("NOTICES.txt", FileRole::Notices, b"notices"),
            file("notices.json", FileRole::Notices, b"{}"),
            file("game", FileRole::Executable, b"\x7fELF"),
            file("content/base.mpak", FileRole::Package, b"MPAK"),
            file("pso/pso_manifest.ron", FileRole::Pso, b"[]"),
        ];
        files.sort_by(|a, b| a.path.cmp(&b.path));
        PackageManifest {
            format: MANIFEST_FORMAT,
            product: "sample".into(),
            version: "1.2.3".into(),
            build_id: BuildId(0x0123_4567_89ab_cdef_0011_2233_4455_6677),
            profile: "release".into(),
            shipping: false,
            target: PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload),
            cdc: ChunkParams::default(),
            executable: "game".into(),
            files,
            mpaks: vec![MpakEntry {
                path: "content/base.mpak".into(),
                hash: Digest::of(b"MPAK"),
                mount_priority: MpakEntry::BASE_PRIORITY,
                entitlement: None,
            }],
            mpak_roots: Vec::new(),
            registry: None,
            pso_payload: Some(PsoPayloadRef {
                dir: "pso".into(),
                manifest: "pso/pso_manifest.ron".into(),
                hash: Digest::of(b"payload"),
                entries: 0,
                prewarm: true,
            }),
            notices: NoticesRef {
                text: "NOTICES.txt".into(),
                json: "notices.json".into(),
                crates: 0,
                assets: 0,
            },
            symbols: None,
            manifest_hash: Digest::ZERO,
        }
    }

    #[test]
    fn sealing_is_deterministic_and_round_trips() {
        let mut first = sample();
        let mut second = sample();
        let bytes = first.seal().unwrap();
        assert_eq!(bytes, second.seal().unwrap());
        assert!(!first.manifest_hash.is_zero());
        let read = PackageManifest::from_bytes(&bytes).unwrap();
        assert_eq!(read, first);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("algorithm: \"fastcdc-v2020\""));
        assert!(text.contains("target: Pc("));
        assert!(!text.contains('\r'));
    }

    #[test]
    fn any_changed_byte_is_a_hash_mismatch() {
        let bytes = sample().seal().unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let tampered = text.replace("version: \"1.2.3\"", "version: \"1.2.4\"");
        assert!(matches!(
            PackageManifest::from_bytes(tampered.as_bytes()),
            Err(PackageError::HashMismatch)
        ));
        let spaced = text.replacen("    ", "     ", 1);
        assert!(matches!(
            PackageManifest::from_bytes(spaced.as_bytes()),
            Err(PackageError::HashMismatch) | Err(PackageError::Format { .. })
        ));
        assert!(PackageManifest::from_bytes(b"not ron").is_err());
        assert!(PackageManifest::from_bytes(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn validation_rejects_unsafe_paths_and_dangling_references() {
        for bad in [
            "", "/abs", "a/../b", "a//b", "c:/x", "a\\b", "./a", "q\"uote",
        ] {
            assert!(check_rel_path(bad).is_err(), "{bad:?}");
        }
        check_rel_path("content/base.mpak").unwrap();
        let mut unsorted = sample();
        unsorted.files.swap(0, 1);
        assert!(unsorted.seal().is_err());
        let mut dangling = sample();
        dangling.executable = "missing".into();
        assert!(dangling.seal().is_err());
        let mut bad_name = sample();
        bad_name.product = "sample name".into();
        assert!(bad_name.seal().is_err());
        let mut bad_chunks = sample();
        bad_chunks.files[0].size += 1;
        assert!(bad_chunks.seal().is_err());
    }

    #[test]
    fn chunk_params_follow_the_spec_spread() {
        let params = ChunkParams::default();
        assert_eq!(
            (params.min, params.avg, params.max),
            (32 * 1024, 128 * 1024, 512 * 1024)
        );
        assert!(ChunkParams::from_avg_kib(16).is_err());
        assert!(ChunkParams::from_avg_kib(1024).is_err());
        let id = BuildId(42);
        assert_eq!(BuildId::from_hex(&id.to_hex()), Some(id));
    }

    #[test]
    fn old_manifest_still_verifies() {
        // A format 1 manifest, written before the Merkle roots, has no `mpak_roots` field.
        let mut manifest = sample();
        manifest.format = 1;
        let text = manifest.to_ron().unwrap();
        let text: String = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("mpak_roots:"))
            .map(|line| format!("{line}\n"))
            .collect();
        assert!(!text.contains("mpak_roots"));
        let hash = Digest::of(text.as_bytes());
        let zero = format!("{HASH_FIELD}{}\"", "0".repeat(64));
        assert!(text.contains(&zero));
        let sealed = text.replacen(&zero, &format!("{HASH_FIELD}{}\"", hash.to_hex()), 1);
        let read = PackageManifest::from_bytes(sealed.as_bytes()).unwrap();
        assert_eq!(read.format, 1);
        assert!(read.mpak_roots.is_empty());
        let newer = sealed.replacen(
            "format: 1,",
            &format!("format: {},", MANIFEST_FORMAT + 1),
            1,
        );
        assert!(PackageManifest::from_bytes(newer.as_bytes()).is_err());
    }

    #[test]
    fn a_root_for_no_listed_mpak_is_refused() {
        let mut manifest = sample();
        manifest.mpak_roots.push(MpakRoot {
            path: "content/missing.mpak".into(),
            root: Digest::ZERO,
            signed: false,
            table_len: None,
        });
        assert!(manifest.validate().is_err());
    }
}
