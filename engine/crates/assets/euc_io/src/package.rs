//! `.mpak` v2: the release package format, its writer and its reader. v1 packages still read.
//!
//! Layout (little-endian), as in the IO and streaming spec, "Data formats and schemas":
//!
//! ```text
//! 0      header, 4 KiB, zero padded
//! 4096   TOC, 32 B per asset, sorted by AssetId
//!        sub-resource table, 24 B per (asset, level)
//!        block table, 24 B per block
//!        path table: per TOC entry, u16 length + UTF-8 (0 = no path)
//!        dictionary table, 24 B per dictionary, then the dictionaries' bytes
//! align  data blocks, each 4 KiB aligned, at most 64 KiB decompressed
//! ```
//!
//! v2 (IO-05) compresses blocks with zstd through `euc_compress`. Each block names its codec,
//! and a block is stored `Raw` unless compressing it saves at least one 4 KiB unit, so
//! incompressible data costs no decode time. Each block is one zstd frame, decoded into exactly
//! its stated size. A block may use one of the package's dictionaries (`dict` is 1-based, 0 is
//! none). v1 packages, every block `Raw`, still read. Each block carries the low 32 bits of the
//! xxh3-64 hash of its stored bytes, and the header carries a blake3 root over the stored
//! blocks, so hashes are checked before anything is decompressed.
//! [`crate::sign_package`] signs the header, tables and that root with ed25519, and
//! [`crate::Vfs::mount_package_verified`] refuses a package whose signature or blocks do not
//! check.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use euc_asset_db::{write_atomic, AssetId, ContentHash};
use euc_compress::{BlockDecoder, DecoderDict, EncoderDict};
use euc_kernel::{JobDesc, JobSystem, TaskPriority};

use crate::file_reads::FileReads;
use crate::IoError;

pub const MAGIC: [u8; 4] = *b"MPAK";
/// The version the writer writes. Readers take [`OLDEST_VERSION`] to this.
pub const VERSION: u16 = 2;
pub const OLDEST_VERSION: u16 = 1;
pub const HEADER_SIZE: u64 = 4096;
/// Where the header's known fields end. Bytes from here to [`HEADER_SIZE`] are reserved: written
/// as zero, kept as read ([`PackageHeader::reserved`]) and covered by the signature (IO-23). A new
/// informational field may go there without a version bump; a field a reader must understand
/// also sets a [`REQUIRED_FLAGS`] bit.
pub const HEADER_FIELDS_END: u64 = 198;
pub const BLOCK_ALIGN: u64 = 4096;
pub const MAX_BLOCK: u32 = 64 * 1024;
const TOC_ENTRY: u64 = 32;
const SUB_ENTRY: u64 = 24;
const BLOCK_ENTRY: u64 = 24;
const DICT_ENTRY: u64 = 24;
/// The most dictionaries a package may hold, and the largest one.
pub const MAX_DICTS: u16 = 1024;
pub const MAX_DICT_BYTES: u32 = 1024 * 1024;
/// The highest zstd level a package is written at (`io.zstd_level`).
pub const MAX_ZSTD_LEVEL: u8 = euc_compress::MAX_LEVEL;
/// Header flag: the package has a path table.
pub const FLAG_PATHS: u16 = 1;
/// Header flag: the signature field is set.
pub const FLAG_SIGNED: u16 = 2;
/// Header flag: the data is laid out in range chunks of [`PackageHeader::range_chunk`] bytes,
/// counted from [`PackageHeader::data_off`], and no block crosses a chunk's end (APIPE-38), so a
/// reader over HTTP fetches the tables (`0..data_off`) and then whole chunks with range requests.
/// Informational: a reader that ignores it reads the package as before.
pub const FLAG_RANGE_CHUNKS: u16 = 4;
/// The smallest and largest range chunk: one largest block, and 64 MiB.
pub const MIN_RANGE_CHUNK: u32 = MAX_BLOCK;
pub const MAX_RANGE_CHUNK: u32 = 64 * 1024 * 1024;
/// Header flag: a block hash table follows the block table: each block's 32-byte blake3 over
/// its stored bytes, the leaves the Merkle root is made from (IO-22). Its place is fixed, right
/// after the block table, so no header field names it, and the signature covers it as it covers
/// every table. Informational: a reader that ignores it reads the package as before.
pub const FLAG_BLOCK_LEAVES: u16 = 8;
/// The bytes of one block's leaf in the block hash table.
pub const LEAF_ENTRY: u64 = 32;
/// The Merkle root's domain tag: the root is `blake3(field(MERKLE_TAG) || leaf 0 || ... ||
/// leaf n-1)`, each leaf the blake3 of a block's stored bytes.
const MERKLE_TAG: &[u8] = b"euc.mpak merkle v1";
/// The package digest's domain tag (IO-24): the digest is `blake3(field(DIGEST_TAG) ||
/// signed prefix || merkle root)`.
const DIGEST_TAG: &[u8] = b"euc.mpak digest v1";
/// Header flag bits 8 to 15 name features a reader must understand to mount the package; bits
/// 0 to 7 are informational and ignored when unknown. No required feature is defined yet.
pub const REQUIRED_FLAGS: u16 = 0xff00;

/// What pins one package (IO-24): `blake3(field("euc.mpak digest v1") || signed prefix || merkle
/// root)`, where the signed prefix is the hash a signature covers besides the root (the header
/// with [`FLAG_SIGNED`] set and the signature zeroed, then every byte from the header's end to
/// the data). It covers every header byte, every table, the block hash table, the path table,
/// the dictionaries and the root, so with the per-read leaf check it pins every byte decoded;
/// it leaves out only the signature and the signed flag, so a package has the same digest
/// before and after [`crate::sign_package`]. It is integrity, not authenticity: it needs no key.
/// [`PackageReader::digest`] computes it, and only for a package with a block hash table.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PackageDigest(pub [u8; 32]);

impl PackageDigest {
    /// 64 lowercase hex digits.
    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
        out
    }

    /// Reads exactly 64 lowercase hex digits; any other length, an uppercase digit or any other
    /// character is refused.
    pub fn from_hex(text: &str) -> Result<Self, IoError> {
        let bad = || {
            IoError::Package(format!(
                "{text:?} is not a package digest: it takes 64 lowercase hex digits"
            ))
        };
        let digit = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        let bytes = text.as_bytes();
        if bytes.len() != 64 {
            return Err(bad());
        }
        let mut out = [0u8; 32];
        for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
            out[i] = (digit(pair[0]).ok_or_else(bad)? << 4) | digit(pair[1]).ok_or_else(bad)?;
        }
        Ok(Self(out))
    }
}

impl std::fmt::Display for PackageDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl std::fmt::Debug for PackageDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PackageDigest({})", self.to_hex())
    }
}

/// Block codecs, by the id stored in each block. Ids 5 to 127 are kept for engine codecs and
/// 128 to 255 for platform and vendor codecs. This build decodes `Raw` and `Zstd`; a package
/// with any other block codec does not mount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Codec {
    Raw = 0,
    Lz4 = 1,
    Zstd = 2,
    GDeflate = 3,
    /// An Oodle-class commercial codec, as a plugin.
    Plugin = 4,
}

impl Codec {
    /// Whether this build decodes the codec with id `id`.
    pub fn readable(id: u8) -> bool {
        id == Self::Raw as u8 || id == Self::Zstd as u8
    }
}

/// When block hashes are checked (`io.verify_blocks`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VerifyMode {
    Never,
    /// Each block once, the first time it is read.
    #[default]
    FirstRead,
    /// Every read.
    Always,
}

/// A stable 32-bit code for an asset type name, stored in the TOC.
pub fn type_code(type_name: &str) -> u32 {
    xxhash_rust::xxh3::xxh3_64(type_name.as_bytes()) as u32
}

/// What decides compressed block bytes besides their input and level: the libzstd version and
/// the codec's parameters. Build ids hash it.
pub fn codec_fingerprint() -> u64 {
    euc_compress::fingerprint()
}

fn block_hash(bytes: &[u8]) -> u32 {
    xxhash_rust::xxh3::xxh3_64(bytes) as u32
}

/// The fixed-size package header.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageHeader {
    pub version: u16,
    pub flags: u16,
    pub asset_count: u32,
    pub sub_count: u32,
    pub block_count: u32,
    pub dict_count: u16,
    pub toc_off: u64,
    pub sub_off: u64,
    pub block_off: u64,
    pub dict_off: u64,
    pub data_off: u64,
    pub merkle_root: [u8; 32],
    pub signature: Vec<u8>,
    pub build_id: u128,
    pub platform: u32,
    pub names_off: u64,
    pub names_len: u64,
    /// The range chunk size when [`FLAG_RANGE_CHUNKS`] is set, else 0. Older writers leave it 0.
    pub range_chunk: u32,
    /// The reserved bytes [`HEADER_FIELDS_END`]..[`HEADER_SIZE`] as read: zero from every writer
    /// this build knows, kept so that re-serialising the header gives back the bytes it was
    /// parsed from and the signature covers them (IO-23). Empty means all zero.
    pub reserved: Vec<u8>,
}

impl PackageHeader {
    /// The bytes a reader fetches before any data: the header and every table, `0..data_off`.
    pub fn table_len(&self) -> u64 {
        self.data_off
    }

    /// The range chunk size, when the package is laid out in range chunks.
    pub fn range_chunks(&self) -> Option<u32> {
        (self.flags & FLAG_RANGE_CHUNKS != 0).then_some(self.range_chunk)
    }

    /// The chunks, by index from `data_off`, that hold the file bytes `offset..offset + len`.
    /// `None` when the package has no range chunks or the bytes lie before the data.
    pub fn chunks_for(&self, offset: u64, len: u64) -> Option<std::ops::Range<u64>> {
        let chunk = u64::from(self.range_chunks()?);
        let start = offset.checked_sub(self.data_off)?;
        let end = start.checked_add(len.max(1))?;
        Some(start / chunk..end.div_ceil(chunk))
    }

    /// The file bytes of chunk `index`, clipped to a file of `len` bytes.
    pub fn chunk_range(&self, index: u64, len: u64) -> Option<std::ops::Range<u64>> {
        let chunk = u64::from(self.range_chunks()?);
        let start = self.data_off.checked_add(index.checked_mul(chunk)?)?;
        (start < len).then(|| start..start.saturating_add(chunk).min(len))
    }

    /// Parses the fixed-size header from the first [`HEADER_SIZE`] bytes of a package, as a
    /// reader that fetches the header before the tables does.
    pub fn read(bytes: &[u8]) -> Result<Self, IoError> {
        Self::parse(bytes)
    }
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_SIZE as usize);
        out.extend(MAGIC);
        out.extend(self.version.to_le_bytes());
        out.extend(self.flags.to_le_bytes());
        out.extend(self.asset_count.to_le_bytes());
        out.extend(self.sub_count.to_le_bytes());
        out.extend(self.block_count.to_le_bytes());
        out.extend(self.dict_count.to_le_bytes());
        for value in [
            self.toc_off,
            self.sub_off,
            self.block_off,
            self.dict_off,
            self.data_off,
        ] {
            out.extend(value.to_le_bytes());
        }
        out.extend(self.merkle_root);
        let mut signature = [0u8; 64];
        let n = self.signature.len().min(64);
        signature[..n].copy_from_slice(&self.signature[..n]);
        out.extend(signature);
        out.extend(self.build_id.to_le_bytes());
        out.extend(self.platform.to_le_bytes());
        out.extend(self.names_off.to_le_bytes());
        out.extend(self.names_len.to_le_bytes());
        out.extend(self.range_chunk.to_le_bytes());
        debug_assert_eq!(out.len() as u64, HEADER_FIELDS_END);
        let reserved = (HEADER_SIZE - HEADER_FIELDS_END) as usize;
        out.extend(&self.reserved[..self.reserved.len().min(reserved)]);
        out.resize(HEADER_SIZE as usize, 0);
        out
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, IoError> {
        let mut r = Cursor::new(bytes);
        if r.take(4)? != MAGIC {
            return Err(IoError::Package("not an .mpak file".into()));
        }
        let version = r.u16()?;
        if !(OLDEST_VERSION..=VERSION).contains(&version) {
            return Err(IoError::Package(format!(
                "version {version}; this build reads {OLDEST_VERSION} to {VERSION}"
            )));
        }
        let flags = r.u16()?;
        if flags & REQUIRED_FLAGS != 0 {
            return Err(IoError::Unsupported(format!(
                "the package needs features this build lacks (flags {flags:#06x})"
            )));
        }
        let asset_count = r.u32()?;
        let sub_count = r.u32()?;
        let block_count = r.u32()?;
        let dict_count = r.u16()?;
        let toc_off = r.u64()?;
        let sub_off = r.u64()?;
        let block_off = r.u64()?;
        let dict_off = r.u64()?;
        let data_off = r.u64()?;
        let merkle_root: [u8; 32] = r.take(32)?.try_into().expect("32 bytes");
        let signature = r.take(64)?.to_vec();
        let build_id = u128::from_le_bytes(r.take(16)?.try_into().expect("16 bytes"));
        let platform = r.u32()?;
        let names_off = r.u64()?;
        let names_len = r.u64()?;
        let range_chunk = r.u32()?;
        let reserved = r.take((HEADER_SIZE - HEADER_FIELDS_END) as usize)?.to_vec();
        if flags & FLAG_RANGE_CHUNKS != 0
            && (!(MIN_RANGE_CHUNK..=MAX_RANGE_CHUNK).contains(&range_chunk)
                || !u64::from(range_chunk).is_multiple_of(BLOCK_ALIGN))
        {
            return Err(IoError::Package(format!(
                "range chunks of {range_chunk} bytes; a multiple of {BLOCK_ALIGN} from {MIN_RANGE_CHUNK} to {MAX_RANGE_CHUNK} is allowed"
            )));
        }
        Ok(Self {
            version,
            flags,
            asset_count,
            sub_count,
            block_count,
            dict_count,
            toc_off,
            sub_off,
            block_off,
            dict_off,
            data_off,
            merkle_root,
            signature,
            build_id,
            platform,
            names_off,
            names_len,
            range_chunk,
            reserved,
        })
    }
}

/// One TOC entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TocEntry {
    pub id: AssetId,
    pub type_code: u32,
    pub first_sub: u32,
    pub sub_count: u16,
    pub flags: u16,
}

/// One sub-resource: a level of an asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubEntry {
    pub first_block: u32,
    pub block_count: u32,
    pub size: u64,
    pub level: u8,
    pub codec: u8,
    pub dest_kind: u8,
}

/// One data block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockEntry {
    pub offset: u64,
    pub csize: u32,
    pub usize: u32,
    /// 1-based index into the dictionary table; 0 for none.
    pub dict: u16,
    pub codec: u8,
    /// Codec variants; 0 for every codec this build reads.
    pub codec_flags: u8,
    pub hash: u32,
}

/// One dictionary table entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DictEntry {
    pub offset: u64,
    pub size: u32,
    /// The zstd dictionary id from a trained dictionary's header; 0 for raw content.
    pub zstd_dict_id: u32,
    pub codec: u8,
    pub hash: u32,
}

/// An asset to write into a package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageAsset {
    pub id: AssetId,
    pub type_name: String,
    /// The content path loose reads use, so a package can answer path reads too.
    pub path: Option<String>,
    /// Data ordering from the cook (a world cell, or 0). Coarse levels of one locality sit
    /// together before finer ones.
    pub locality: u64,
    /// Level 0 is the coarsest. Most assets have one level.
    pub levels: Vec<Vec<u8>>,
}

/// What [`PackageWriter::write_to`] wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageSummary {
    pub assets: u32,
    pub blocks: u32,
    pub bytes: u64,
    pub merkle_root: ContentHash,
}

/// Builds an `.mpak`. The output depends only on the assets added and the compression set, not
/// on the order they were added in or on how many workers compress, so the same cook writes
/// byte-identical packages.
#[derive(Clone, Debug, Default)]
pub struct PackageWriter {
    build_id: u128,
    platform: u32,
    assets: BTreeMap<AssetId, PackageAsset>,
    zstd_level: u8,
    /// Dictionaries by asset type name.
    dictionaries: BTreeMap<String, Vec<u8>>,
    /// Range chunk size, or 0 for none ([`FLAG_RANGE_CHUNKS`]).
    range_chunk: u32,
    /// Write the block hash table ([`FLAG_BLOCK_LEAVES`], IO-22).
    block_leaves: bool,
}

impl PackageWriter {
    /// A writer that stores every block raw until [`Self::set_zstd_level`] says otherwise.
    pub fn new(build_id: u128, platform: u32) -> Self {
        Self {
            build_id,
            platform,
            ..Self::default()
        }
    }

    /// Compresses blocks with zstd at `level` (1 to 19); 0 stores every block raw.
    pub fn set_zstd_level(&mut self, level: u8) -> Result<(), IoError> {
        if level > MAX_ZSTD_LEVEL {
            return Err(IoError::Package(format!(
                "zstd level {level}; 0 to {MAX_ZSTD_LEVEL} are allowed"
            )));
        }
        self.zstd_level = level;
        Ok(())
    }

    pub fn zstd_level(&self) -> u8 {
        self.zstd_level
    }

    /// Lays the data out in range chunks of `bytes` (APIPE-38): no block crosses a chunk's end,
    /// so a reader over HTTP fetches whole chunks. 0 turns it off. `bytes` is a multiple of
    /// [`BLOCK_ALIGN`] from [`MIN_RANGE_CHUNK`] to [`MAX_RANGE_CHUNK`].
    pub fn set_range_chunk(&mut self, bytes: u32) -> Result<(), IoError> {
        if bytes != 0
            && (!(MIN_RANGE_CHUNK..=MAX_RANGE_CHUNK).contains(&bytes)
                || !u64::from(bytes).is_multiple_of(BLOCK_ALIGN))
        {
            return Err(IoError::Package(format!(
                "range chunks of {bytes} bytes; a multiple of {BLOCK_ALIGN} from {MIN_RANGE_CHUNK} to {MAX_RANGE_CHUNK} is allowed"
            )));
        }
        self.range_chunk = bytes;
        Ok(())
    }

    pub fn range_chunk(&self) -> u32 {
        self.range_chunk
    }

    /// Writes the block hash table after the block table ([`FLAG_BLOCK_LEAVES`], IO-22): each
    /// block's blake3, signed with the tables, so a reader that never holds the whole package
    /// can check each block it reads. The `web-client` cook turns it on.
    pub fn set_block_leaves(&mut self, on: bool) {
        self.block_leaves = on;
    }

    pub fn block_leaves(&self) -> bool {
        self.block_leaves
    }

    /// Compresses the blocks of every asset of `type_name` with `dictionary`: a trained zstd
    /// dictionary or raw content, at most 1 MiB. Dictionaries are kept only when blocks are
    /// compressed.
    pub fn set_dictionary(&mut self, type_name: &str, dictionary: Vec<u8>) -> Result<(), IoError> {
        if dictionary.is_empty() || dictionary.len() > MAX_DICT_BYTES as usize {
            return Err(IoError::Package(format!(
                "the {type_name} dictionary is {} bytes; 1 to {MAX_DICT_BYTES} are allowed",
                dictionary.len()
            )));
        }
        if !self.dictionaries.contains_key(type_name)
            && self.dictionaries.len() >= usize::from(MAX_DICTS)
        {
            return Err(IoError::Package("too many dictionaries".into()));
        }
        self.dictionaries.insert(type_name.to_string(), dictionary);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.assets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
    }

    pub fn add(&mut self, asset: PackageAsset) -> Result<(), IoError> {
        if asset.id == AssetId::NONE {
            return Err(IoError::Package("asset id is zero".into()));
        }
        if asset.levels.is_empty() || asset.levels.len() > usize::from(u8::MAX) + 1 {
            return Err(IoError::Package(format!(
                "asset {} has {} levels; 1 to 256 are allowed",
                asset.id,
                asset.levels.len()
            )));
        }
        if asset
            .path
            .as_ref()
            .is_some_and(|path| path.len() > usize::from(u16::MAX))
        {
            return Err(IoError::Package(format!(
                "asset {} has too long a path",
                asset.id
            )));
        }
        if self.assets.contains_key(&asset.id) {
            return Err(IoError::Package(format!(
                "asset {} is added twice",
                asset.id
            )));
        }
        self.assets.insert(asset.id, asset);
        Ok(())
    }

    /// The whole package as bytes, compressed on this thread.
    pub fn finish(self) -> Result<Vec<u8>, IoError> {
        self.finish_on(None)
    }

    /// The whole package as bytes, compressing blocks as jobs on `jobs` when given. The bytes
    /// are the same for any number of workers.
    pub fn finish_on(self, jobs: Option<&JobSystem>) -> Result<Vec<u8>, IoError> {
        let level = self.zstd_level;
        let range_chunk = u64::from(self.range_chunk);
        let dictionaries: Vec<(String, Vec<u8>)> = if level > 0 {
            self.dictionaries.into_iter().collect()
        } else {
            Vec::new()
        };
        let encoders = dictionaries
            .iter()
            .map(|(_, bytes)| EncoderDict::new(bytes, level))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| IoError::Package(err.to_string()))?;
        let assets: Vec<PackageAsset> = self.assets.into_values().collect();
        let too_many = |what: &str| IoError::Package(format!("too many {what} for one package"));
        let asset_count = u32::try_from(assets.len()).map_err(|_| too_many("assets"))?;

        // Data order: locality, then level (coarse first), then type, then id.
        let mut order: Vec<(u64, u8, u32, AssetId, usize)> = Vec::new();
        for asset in &assets {
            let code = type_code(&asset.type_name);
            for level in 0..asset.levels.len() {
                order.push((asset.locality, level as u8, code, asset.id, level));
            }
        }
        order.sort();
        let sub_count = u32::try_from(order.len()).map_err(|_| too_many("levels"))?;

        // Table sizes, then the data offset.
        let mut names = Vec::new();
        for asset in &assets {
            let path = asset.path.as_deref().unwrap_or("");
            names.extend((path.len() as u16).to_le_bytes());
            names.extend(path.as_bytes());
        }
        let block_total: u64 = order
            .iter()
            .map(|(_, _, _, id, level)| {
                let asset = &assets[assets.binary_search_by_key(id, |a| a.id).expect("id")];
                blocks_for(asset.levels[*level].len() as u64)
            })
            .sum();
        let block_count = u32::try_from(block_total).map_err(|_| too_many("blocks"))?;
        let toc_off = HEADER_SIZE;
        let sub_off = toc_off + u64::from(asset_count) * TOC_ENTRY;
        let block_off = sub_off + u64::from(sub_count) * SUB_ENTRY;
        let leaves_len = if self.block_leaves {
            u64::from(block_count) * LEAF_ENTRY
        } else {
            0
        };
        let names_off = block_off + u64::from(block_count) * BLOCK_ENTRY + leaves_len;
        let dict_off = names_off + names.len() as u64;
        let dict_bytes_off = dict_off + dictionaries.len() as u64 * DICT_ENTRY;
        let mut dict_table = Vec::with_capacity(dictionaries.len() * DICT_ENTRY as usize);
        let mut dict_data = Vec::new();
        for (_, bytes) in &dictionaries {
            dict_table.extend((dict_bytes_off + dict_data.len() as u64).to_le_bytes());
            dict_table.extend((bytes.len() as u32).to_le_bytes());
            dict_table.extend(euc_compress::dictionary_id(bytes).to_le_bytes());
            dict_table.extend([Codec::Zstd as u8, 0, 0, 0]);
            dict_table.extend(block_hash(bytes).to_le_bytes());
            dict_data.extend_from_slice(bytes);
        }
        let data_off = align(dict_bytes_off + dict_data.len() as u64);

        // Every block's stored bytes: compressed where that saves a 4 KiB unit, else raw.
        let mut pieces: Vec<(&[u8], u16)> = Vec::with_capacity(block_count as usize);
        for (_, _, _, id, index) in &order {
            let asset = &assets[assets.binary_search_by_key(id, |a| a.id).expect("id")];
            let dict = dictionaries
                .binary_search_by(|(name, _)| name.as_str().cmp(&asset.type_name))
                .map_or(0, |k| k as u16 + 1);
            let bytes = &asset.levels[*index];
            if bytes.is_empty() {
                pieces.push((&[], 0));
            }
            pieces.extend(bytes.chunks(MAX_BLOCK as usize).map(|chunk| (chunk, dict)));
        }
        let stored = compress_blocks(&pieces, level, &encoders, jobs)?;

        // Lay out the data blocks.
        let mut data: Vec<u8> = Vec::new();
        let mut blocks: Vec<BlockEntry> = Vec::with_capacity(block_count as usize);
        let mut leaves = ContentHash::hasher();
        leaves.field(MERKLE_TAG);
        let mut leaf_table = Vec::with_capacity(leaves_len as usize);
        // (asset id, level) -> (first block, block count, size)
        let mut placed: BTreeMap<(AssetId, u8), (u32, u32, u64)> = BTreeMap::new();
        for (_, mip, _, id, index) in &order {
            let asset = &assets[assets.binary_search_by_key(id, |a| a.id).expect("id")];
            let bytes = &asset.levels[*index];
            let first = blocks.len() as u32;
            let count = blocks_for(bytes.len() as u64) as usize;
            for _ in 0..count {
                let (chunk, dict) = pieces[blocks.len()];
                let (codec, dict, kept) = match &stored[blocks.len()] {
                    Some(frame) => (Codec::Zstd, dict, frame.as_slice()),
                    None => (Codec::Raw, 0, chunk),
                };
                let mut pad = align(data.len() as u64);
                // A block that would cross a range chunk's end starts the next chunk.
                if range_chunk > 0
                    && !kept.is_empty()
                    && pad / range_chunk != (pad + kept.len() as u64 - 1) / range_chunk
                {
                    pad = pad.div_ceil(range_chunk) * range_chunk;
                }
                data.resize(pad as usize, 0);
                blocks.push(BlockEntry {
                    offset: data_off + data.len() as u64,
                    csize: kept.len() as u32,
                    usize: chunk.len() as u32,
                    dict,
                    codec: codec as u8,
                    codec_flags: 0,
                    hash: block_hash(kept),
                });
                let leaf = ContentHash::of(kept).0;
                leaves.update(&leaf);
                if self.block_leaves {
                    leaf_table.extend_from_slice(&leaf);
                }
                data.extend_from_slice(kept);
            }
            placed.insert(
                (*id, *mip),
                (first, blocks.len() as u32 - first, bytes.len() as u64),
            );
        }
        let merkle_root = leaves.finish();

        // A level's codec is the one its blocks may use besides `Raw`.
        let level_codec = if level > 0 { Codec::Zstd } else { Codec::Raw };

        // Tables in TOC order.
        let mut toc = Vec::with_capacity((u64::from(asset_count) * TOC_ENTRY) as usize);
        let mut subs = Vec::with_capacity((u64::from(sub_count) * SUB_ENTRY) as usize);
        let mut sub_index = 0u32;
        for asset in &assets {
            toc.extend(asset.id.to_bytes());
            toc.extend(type_code(&asset.type_name).to_le_bytes());
            toc.extend(sub_index.to_le_bytes());
            toc.extend((asset.levels.len() as u16).to_le_bytes());
            toc.extend(0u16.to_le_bytes());
            toc.extend(0u32.to_le_bytes());
            for level in 0..asset.levels.len() {
                let (first, count, size) = placed[&(asset.id, level as u8)];
                subs.extend(first.to_le_bytes());
                subs.extend(count.to_le_bytes());
                subs.extend(size.to_le_bytes());
                subs.extend([level as u8, level_codec as u8, 0, 0, 0, 0, 0, 0]);
                sub_index += 1;
            }
        }
        let mut block_table = Vec::with_capacity(blocks.len() * BLOCK_ENTRY as usize);
        for block in &blocks {
            block_table.extend(block.offset.to_le_bytes());
            block_table.extend(block.csize.to_le_bytes());
            block_table.extend(block.usize.to_le_bytes());
            block_table.extend(block.dict.to_le_bytes());
            block_table.push(block.codec);
            block_table.push(block.codec_flags);
            block_table.extend(block.hash.to_le_bytes());
        }
        let header = PackageHeader {
            version: VERSION,
            flags: FLAG_PATHS
                | if range_chunk > 0 {
                    FLAG_RANGE_CHUNKS
                } else {
                    0
                }
                | if self.block_leaves {
                    FLAG_BLOCK_LEAVES
                } else {
                    0
                },
            asset_count,
            sub_count,
            block_count,
            dict_count: dictionaries.len() as u16,
            toc_off,
            sub_off,
            block_off,
            dict_off: if dictionaries.is_empty() { 0 } else { dict_off },
            data_off,
            merkle_root: merkle_root.0,
            signature: Vec::new(),
            build_id: self.build_id,
            platform: self.platform,
            names_off,
            names_len: names.len() as u64,
            range_chunk: self.range_chunk,
            reserved: Vec::new(),
        };
        let mut out = header.to_bytes();
        out.extend(toc);
        out.extend(subs);
        out.extend(block_table);
        out.extend(leaf_table);
        out.extend(names);
        out.extend(dict_table);
        out.extend(dict_data);
        out.resize(data_off as usize, 0);
        out.extend(data);
        Ok(out)
    }

    /// Writes the package atomically to `path`.
    pub fn write_to(self, path: &Path) -> Result<PackageSummary, IoError> {
        self.write_to_on(path, None)
    }

    /// Writes the package atomically to `path`, compressing on `jobs` when given.
    pub fn write_to_on(
        self,
        path: &Path,
        jobs: Option<&JobSystem>,
    ) -> Result<PackageSummary, IoError> {
        let assets = self.assets.len() as u32;
        let bytes = self.finish_on(jobs)?;
        let header = PackageHeader::parse(&bytes)?;
        write_atomic(path, &bytes).map_err(|err| IoError::Read {
            path: path.display().to_string(),
            message: err.to_string(),
        })?;
        Ok(PackageSummary {
            assets,
            blocks: header.block_count,
            bytes: bytes.len() as u64,
            merkle_root: ContentHash(header.merkle_root),
        })
    }
}

/// Compresses each piece at `level` with its dictionary (1-based; 0 for none). `None` keeps a
/// piece raw: level 0, an empty piece, or a frame that does not save a 4 KiB unit.
fn compress_blocks(
    pieces: &[(&[u8], u16)],
    level: u8,
    dictionaries: &[EncoderDict],
    jobs: Option<&JobSystem>,
) -> Result<Vec<Option<Vec<u8>>>, IoError> {
    let compress = |(chunk, dict): &(&[u8], u16)| -> Result<Option<Vec<u8>>, IoError> {
        if level == 0 || chunk.is_empty() {
            return Ok(None);
        }
        let dict = dict.checked_sub(1).map(|k| &dictionaries[usize::from(k)]);
        let mut frame = Vec::new();
        euc_compress::compress_zstd(chunk, level, dict, &mut frame)
            .map_err(|err| IoError::Package(err.to_string()))?;
        let saves = align(frame.len() as u64) < align(chunk.len() as u64);
        Ok(saves.then_some(frame))
    };
    let mut stored: Vec<Result<Option<Vec<u8>>, IoError>> =
        (0..pieces.len()).map(|_| Ok(None)).collect();
    match jobs {
        Some(jobs) if jobs.worker_count() > 0 => {
            // Groups of 16 blocks a job; results land in block order.
            jobs.scope(|scope| {
                for (inputs, outputs) in pieces.chunks(16).zip(stored.chunks_mut(16)) {
                    let compress = &compress;
                    scope.spawn(COMPRESS_JOB, move || {
                        for (input, output) in inputs.iter().zip(outputs) {
                            *output = compress(input);
                        }
                    });
                }
            });
        }
        _ => {
            for (input, output) in pieces.iter().zip(&mut stored) {
                *output = compress(input);
            }
        }
    }
    stored.into_iter().collect()
}

const COMPRESS_JOB: JobDesc = JobDesc {
    name: "euc.io.compress_blocks",
    priority: TaskPriority::Normal,
    // Packing runs when a package is written (cooking and tools), not while streaming, so it
    // is not charged to `Streaming` (IO-38).
    tag: euc_memory::MemTag::Untagged,
};

const DECODE_JOB: JobDesc = JobDesc {
    name: "euc.io.decode_blocks",
    priority: TaskPriority::High,
    // Decoding a level is streaming work (IO-38).
    tag: euc_memory::MemTag::Streaming,
};

fn blocks_for(len: u64) -> u64 {
    len.div_ceil(u64::from(MAX_BLOCK)).max(1)
}

fn align(offset: u64) -> u64 {
    offset.div_ceil(BLOCK_ALIGN) * BLOCK_ALIGN
}

enum Source {
    Memory(Arc<[u8]>),
    /// Fetched over HTTP range requests a chunk at a time (IO-17).
    Ranged(Arc<crate::ranged::RangedBytes>),
    /// Read through a pool of platform read queues (`io.backend`), at positions: no lock on
    /// the file and no shared seek position.
    File {
        file: Arc<std::fs::File>,
        reads: Arc<FileReads>,
    },
}

/// Information about one packaged asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackagedAsset {
    pub id: AssetId,
    pub type_code: u32,
    pub path: Option<String>,
    /// `(level, bytes)`, coarse first.
    pub levels: Vec<(u8, u64)>,
}

/// The result of [`PackageReader::verify_all`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageCheck {
    pub bad_blocks: Vec<u32>,
    pub merkle_ok: bool,
}

impl PackageCheck {
    pub fn ok(&self) -> bool {
        self.bad_blocks.is_empty() && self.merkle_ok
    }
}

/// A mounted `.mpak`. Tables are read and checked at open; data is read on demand.
///
/// Every count and offset in an untrusted package is checked against the file's length
/// before anything is allocated for it.
pub struct PackageReader {
    name: String,
    source: Source,
    len: u64,
    header: PackageHeader,
    toc: Vec<TocEntry>,
    subs: Vec<SubEntry>,
    blocks: Vec<BlockEntry>,
    paths: Vec<Option<String>>,
    by_path: BTreeMap<String, u32>,
    verify: VerifyMode,
    verified: Vec<AtomicBool>,
    dictionaries: Vec<DecoderDict>,
    /// Decoders kept between reads, so steady-state decoding reuses their contexts.
    decoders: Mutex<Vec<BlockDecoder>>,
    /// Each block's blake3, from the block hash table ([`FLAG_BLOCK_LEAVES`]), checked against
    /// the Merkle root at open.
    leaves: Option<Vec<[u8; 32]>>,
    /// Every read checks its blocks' blake3 against their leaves, whatever `io.verify_blocks`
    /// and the first-read bit say: a package with leaves (IO-22).
    leaf_reads: bool,
    /// The blake3 of the header (with [`FLAG_SIGNED`] set and the signature zeroed) and of the
    /// bytes `HEADER_SIZE..data_off` exactly as this reader parsed them, taken at open for a
    /// signed package (IO-25) and for any package with a block hash table, whose digest it
    /// makes (IO-24). The signature check hashes this, never a second read of the
    /// file, so a file changed after open cannot pass one set of tables to the parser and
    /// another to the check.
    signed_prefix: Option<[u8; 32]>,
}

impl std::fmt::Debug for PackageReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackageReader")
            .field("name", &self.name)
            .field("assets", &self.toc.len())
            .finish()
    }
}

impl PackageReader {
    /// Opens a package file, read with the portable backend. Only the header and tables are
    /// read now.
    pub fn open(path: &Path, verify: VerifyMode) -> Result<Self, IoError> {
        Self::open_with(path, verify, FileReads::portable())
    }

    /// Opens a package file whose data is read through `reads` (`io.backend`). Only the
    /// header and tables are read now.
    pub fn open_with(
        path: &Path,
        verify: VerifyMode,
        reads: Arc<FileReads>,
    ) -> Result<Self, IoError> {
        Self::open_inner(path, verify, reads, false)
    }

    /// Opens a package file to sign it: the digest the signature covers is taken from what
    /// open reads even though the package is not signed yet.
    pub(crate) fn open_to_sign(path: &Path) -> Result<Self, IoError> {
        Self::open_inner(path, VerifyMode::Never, FileReads::portable(), true)
    }

    fn open_inner(
        path: &Path,
        verify: VerifyMode,
        reads: Arc<FileReads>,
        to_sign: bool,
    ) -> Result<Self, IoError> {
        let name = path.display().to_string();
        let io = |err: std::io::Error| IoError::Read {
            path: name.clone(),
            message: err.to_string(),
        };
        let file = Arc::new(std::fs::File::open(path).map_err(io)?);
        let len = file.metadata().map_err(io)?.len();
        let read_at = |off: u64, n: u64| -> Result<Vec<u8>, IoError> {
            let mut bytes = reads.read_ranges(&file, &[(off, n)]).map_err(io)?;
            Ok(bytes.pop().unwrap_or_default())
        };
        if len < HEADER_SIZE {
            return Err(IoError::Package(format!("{name}: shorter than its header")));
        }
        let header = PackageHeader::parse(&read_at(0, HEADER_SIZE)?)?;
        let extents = Extents::check(&header, len, &name)?;
        let tables = read_at(header.toc_off, extents.tables_len)?;
        let leaves = read_at(extents.leaves_off, extents.leaves_len)?;
        let names = read_at(header.names_off, header.names_len)?;
        let dicts = match extents.dicts_len {
            0 => Vec::new(),
            n => read_at(header.dict_off, n)?,
        };
        let digest = if to_sign || header.flags & (FLAG_SIGNED | FLAG_BLOCK_LEAVES) != 0 {
            let parts = TableParts {
                tables: &tables,
                leaves: &leaves,
                names: &names,
                dicts: &dicts,
            };
            Some(signed_prefix(&header, &extents, parts, &mut |off, n| {
                read_at(off, n)
            })?)
        } else {
            None
        };
        let mut reader = Self::build(
            name,
            Source::File { file, reads },
            len,
            header,
            &tables,
            &leaves,
            &names,
            &dicts,
            verify,
        )?;
        reader.signed_prefix = digest;
        Ok(reader)
    }

    /// Reads a package held in memory.
    pub fn from_bytes(name: &str, bytes: Vec<u8>, verify: VerifyMode) -> Result<Self, IoError> {
        Self::from_shared(name, bytes.into(), verify)
    }

    /// Reads a package held in memory, shared rather than copied: a browser build's package,
    /// fetched whole (IO-16).
    pub fn from_shared(name: &str, bytes: Arc<[u8]>, verify: VerifyMode) -> Result<Self, IoError> {
        let len = bytes.len() as u64;
        if len < HEADER_SIZE {
            return Err(IoError::Package(format!("{name}: shorter than its header")));
        }
        let header = PackageHeader::parse(&bytes[..HEADER_SIZE as usize])?;
        let extents = Extents::check(&header, len, name)?;
        let tables =
            bytes[header.toc_off as usize..(header.toc_off + extents.tables_len) as usize].to_vec();
        let leaves = bytes
            [extents.leaves_off as usize..(extents.leaves_off + extents.leaves_len) as usize]
            .to_vec();
        let names = bytes
            [header.names_off as usize..(header.names_off + header.names_len) as usize]
            .to_vec();
        let dicts = match extents.dicts_len {
            0 => Vec::new(),
            n => bytes[header.dict_off as usize..(header.dict_off + n) as usize].to_vec(),
        };
        let digest = if header.flags & (FLAG_SIGNED | FLAG_BLOCK_LEAVES) != 0 {
            let parts = TableParts {
                tables: &tables,
                leaves: &leaves,
                names: &names,
                dicts: &dicts,
            };
            Some(signed_prefix(&header, &extents, parts, &mut |off, n| {
                Ok(bytes[off as usize..(off + n) as usize].to_vec())
            })?)
        } else {
            None
        };
        let mut reader = Self::build(
            name.to_string(),
            Source::Memory(bytes),
            len,
            header,
            &tables,
            &leaves,
            &names,
            &dicts,
            verify,
        )?;
        reader.signed_prefix = digest;
        Ok(reader)
    }

    /// Reads only the tables of a package `len` bytes long: `tables` is its first bytes, at
    /// least up to [`PackageHeader::table_len`]. Lookups and spans work ([`Self::level_span`]);
    /// any read of an asset's data fails, since its blocks are not here. A patcher uses it to
    /// find where a new package keeps the assets it wants first before the rest has arrived
    /// (PKG-06).
    pub fn from_tables(name: &str, len: u64, tables: Vec<u8>) -> Result<Self, IoError> {
        if (tables.len() as u64) < HEADER_SIZE {
            return Err(IoError::Package(format!("{name}: shorter than its header")));
        }
        let header = PackageHeader::parse(&tables[..HEADER_SIZE as usize])?;
        let extents = Extents::check(&header, len, name)?;
        if (tables.len() as u64) < header.table_len() {
            return Err(IoError::Package(format!(
                "{name}: its tables end at {}, and {} bytes are given",
                header.table_len(),
                tables.len()
            )));
        }
        let mut tables = tables;
        tables.truncate(header.table_len() as usize);
        let table_bytes = tables
            [header.toc_off as usize..(header.toc_off + extents.tables_len) as usize]
            .to_vec();
        // The block hash table sits in the tables too (IO-22), checked against the root.
        let leaves = tables
            [extents.leaves_off as usize..(extents.leaves_off + extents.leaves_len) as usize]
            .to_vec();
        let names = tables
            [header.names_off as usize..(header.names_off + header.names_len) as usize]
            .to_vec();
        let dicts = match extents.dicts_len {
            0 => Vec::new(),
            n => tables[header.dict_off as usize..(header.dict_off + n) as usize].to_vec(),
        };
        let digest = if header.flags & (FLAG_SIGNED | FLAG_BLOCK_LEAVES) != 0 {
            let parts = TableParts {
                tables: &table_bytes,
                leaves: &leaves,
                names: &names,
                dicts: &dicts,
            };
            Some(signed_prefix(&header, &extents, parts, &mut |off, n| {
                Ok(tables[off as usize..(off + n) as usize].to_vec())
            })?)
        } else {
            None
        };
        let mut reader = Self::build(
            name.to_string(),
            Source::Memory(tables.into()),
            len,
            header,
            &table_bytes,
            &leaves,
            &names,
            &dicts,
            VerifyMode::Never,
        )?;
        reader.signed_prefix = digest;
        Ok(reader)
    }

    /// Reads a package over HTTP range requests (IO-17): `bytes` holds its tables, and its
    /// blocks arrive a range chunk at a time. Every block's hash is checked on every read, so a
    /// refetched chunk is checked again whatever `io.verify_blocks` says. The hash is a 32-bit
    /// non-cryptographic one: it catches a broken fetch, not a forged block, so this reader is
    /// unverified (signed per-block hashes are IO-22).
    ///
    /// When `bytes` carries a pin ([`crate::ranged::RangedBytes::with_pin`], IO-24), the reader
    /// checks it once the leaves have been checked against the root and before it returns, from
    /// the tables already held: no chunk past them is fetched first, and a reader of another
    /// package is never returned.
    pub fn from_ranged(bytes: Arc<crate::ranged::RangedBytes>) -> Result<Self, IoError> {
        let pin = bytes.pin();
        let name = bytes.name().to_string();
        let len = bytes.len();
        let header = bytes.header().clone();
        let extents = Extents::check(&header, len, &name)?;
        let tables = bytes.bytes_at(header.toc_off, extents.tables_len)?;
        let leaves = bytes.bytes_at(extents.leaves_off, extents.leaves_len)?;
        let names = bytes.bytes_at(header.names_off, header.names_len)?;
        let dicts = match extents.dicts_len {
            0 => Vec::new(),
            n => bytes.bytes_at(header.dict_off, n)?,
        };
        let digest = if header.flags & (FLAG_SIGNED | FLAG_BLOCK_LEAVES) != 0 {
            let parts = TableParts {
                tables: &tables,
                leaves: &leaves,
                names: &names,
                dicts: &dicts,
            };
            Some(signed_prefix(&header, &extents, parts, &mut |off, n| {
                bytes.bytes_at(off, n)
            })?)
        } else {
            None
        };
        let mut reader = Self::build(
            name,
            Source::Ranged(bytes),
            len,
            header,
            &tables,
            &leaves,
            &names,
            &dicts,
            VerifyMode::Always,
        )?;
        reader.signed_prefix = digest;
        if let Some(pin) = pin {
            reader.check_pin(&pin)?;
        }
        Ok(reader)
    }

    /// The ranged source a package reads over HTTP, if it does.
    pub fn ranged(&self) -> Option<&Arc<crate::ranged::RangedBytes>> {
        match &self.source {
            Source::Ranged(bytes) => Some(bytes),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        name: String,
        source: Source,
        len: u64,
        header: PackageHeader,
        tables: &[u8],
        leaf_bytes: &[u8],
        names: &[u8],
        dicts: &[u8],
        verify: VerifyMode,
    ) -> Result<Self, IoError> {
        let bad = |what: String| IoError::Package(format!("{name}: {what}"));
        // The block hash table, checked against the root before anything else is read (IO-22):
        // with a signature over the root, every leaf is then signed too. For an unsigned
        // package this proves only that the table and the root agree.
        let leaves: Option<Vec<[u8; 32]>> = if header.flags & FLAG_BLOCK_LEAVES != 0 {
            if leaf_bytes.len() as u64 != u64::from(header.block_count) * LEAF_ENTRY {
                return Err(bad("the block hash table is short".into()));
            }
            let mut root = ContentHash::hasher();
            root.field(MERKLE_TAG);
            root.update(leaf_bytes);
            if root.finish().0 != header.merkle_root {
                return Err(bad(
                    "the block hash table does not match the Merkle root".into()
                ));
            }
            Some(leaf_bytes.as_chunks::<32>().0.to_vec())
        } else {
            None
        };
        let v1 = header.version == 1;
        let mut r = Cursor::new(tables);
        let mut toc = Vec::with_capacity(header.asset_count as usize);
        for _ in 0..header.asset_count {
            let id = AssetId::from_bytes(r.take(16)?.try_into().expect("16 bytes"));
            let entry = TocEntry {
                id,
                type_code: r.u32()?,
                first_sub: r.u32()?,
                sub_count: r.u16()?,
                flags: r.u16()?,
            };
            r.u32()?;
            if toc.last().is_some_and(|prev: &TocEntry| prev.id >= id) || id == AssetId::NONE {
                return Err(bad("the TOC is not sorted by id".into()));
            }
            let end = u64::from(entry.first_sub) + u64::from(entry.sub_count);
            if entry.sub_count == 0 || end > u64::from(header.sub_count) {
                return Err(bad(format!("asset {id} has a bad level range")));
            }
            toc.push(entry);
        }
        let mut subs = Vec::with_capacity(header.sub_count as usize);
        for _ in 0..header.sub_count {
            let entry = SubEntry {
                first_block: r.u32()?,
                block_count: r.u32()?,
                size: r.u64()?,
                level: r.u8()?,
                codec: r.u8()?,
                dest_kind: r.u8()?,
            };
            r.take(5)?;
            let end = u64::from(entry.first_block) + u64::from(entry.block_count);
            if entry.block_count == 0 || end > u64::from(header.block_count) {
                return Err(bad("a level has a bad block range".into()));
            }
            if !Codec::readable(entry.codec) || (v1 && entry.codec != Codec::Raw as u8) {
                return Err(IoError::Unsupported(format!(
                    "{name}: a level uses codec {}",
                    entry.codec
                )));
            }
            subs.push(entry);
        }
        let mut blocks: Vec<BlockEntry> = Vec::with_capacity(header.block_count as usize);
        // Blocks follow each other without overlapping, so the bytes a package can claim
        // are bounded by its length.
        let mut data_end = header.data_off;
        for index in 0..header.block_count {
            let entry = BlockEntry {
                offset: r.u64()?,
                csize: r.u32()?,
                usize: r.u32()?,
                dict: r.u16()?,
                codec: r.u8()?,
                codec_flags: r.u8()?,
                hash: r.u32()?,
            };
            if !Codec::readable(entry.codec) || (v1 && entry.codec != Codec::Raw as u8) {
                return Err(IoError::Unsupported(format!(
                    "{name}: block {index} uses codec {}; this build reads raw and zstd blocks",
                    entry.codec
                )));
            }
            if entry.codec_flags != 0 {
                return Err(IoError::Unsupported(format!(
                    "{name}: block {index} has codec flags {:#04x}",
                    entry.codec_flags
                )));
            }
            let sizes_ok = if entry.codec == Codec::Raw as u8 {
                entry.csize == entry.usize && entry.dict == 0
            } else {
                entry.csize > 0 && entry.csize < entry.usize && entry.dict <= header.dict_count
            };
            let end = entry.offset.checked_add(u64::from(entry.csize));
            // In a package laid out in range chunks, no block crosses a chunk's end.
            let crosses = header
                .chunks_for(entry.offset, u64::from(entry.csize))
                .is_some_and(|chunks| entry.csize > 0 && chunks.end - chunks.start > 1);
            if entry.usize > MAX_BLOCK
                || !sizes_ok
                || crosses
                || entry.offset < data_end
                || end.is_none_or(|end| end > len)
            {
                return Err(IoError::Corrupt {
                    package: name.clone(),
                    block: index,
                });
            }
            data_end = end.unwrap_or(len);
            blocks.push(entry);
        }
        for sub in &subs {
            let range = sub.first_block as usize..(sub.first_block + sub.block_count) as usize;
            let total: u64 = blocks[range.clone()]
                .iter()
                .map(|b| u64::from(b.usize))
                .sum();
            if total != sub.size {
                return Err(bad("a level's size does not match its blocks".into()));
            }
            if blocks[range]
                .iter()
                .any(|b| b.codec != Codec::Raw as u8 && b.codec != sub.codec)
            {
                return Err(bad("a block's codec is not its level's".into()));
            }
        }
        let dictionaries = read_dictionaries(&name, &header, dicts)?;
        let mut paths = Vec::with_capacity(toc.len());
        let mut by_path = BTreeMap::new();
        if header.flags & FLAG_PATHS != 0 {
            let mut r = Cursor::new(names);
            for index in 0..toc.len() {
                let n = r.u16()?;
                let text = std::str::from_utf8(r.take(usize::from(n))?)
                    .map_err(|_| bad("a path is not UTF-8".into()))?;
                if text.is_empty() {
                    paths.push(None);
                } else {
                    if by_path.insert(text.to_string(), index as u32).is_some() {
                        return Err(bad(format!("`{text}` is listed twice")));
                    }
                    paths.push(Some(text.to_string()));
                }
            }
        } else {
            paths.resize(toc.len(), None);
        }
        let verified = (0..blocks.len()).map(|_| AtomicBool::new(false)).collect();
        // With leaves, every read checks its block against its leaf (IO-22), from the flag
        // alone: over HTTP that is what makes a signed package's blocks authentic.
        let leaf_reads = leaves.is_some();
        Ok(Self {
            signed_prefix: None,
            leaves,
            leaf_reads,
            name,
            source,
            len,
            header,
            toc,
            subs,
            blocks,
            paths,
            by_path,
            verify,
            verified,
            dictionaries,
            decoders: Mutex::new(Vec::new()),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The digest a signature covers besides the Merkle root, taken at open from the bytes
    /// this reader parsed (IO-25); `None` for a package opened unsigned.
    pub(crate) fn signed_prefix(&self) -> Option<[u8; 32]> {
        self.signed_prefix
    }

    /// The package's digest (IO-24, [`PackageDigest`]), built from the bytes this reader parsed
    /// at open, never a second read. A package without a block hash table is refused: its root
    /// is not checked block by block on every read, so a pin would not pin its blocks.
    pub fn digest(&self) -> Result<PackageDigest, IoError> {
        let unpinnable = || {
            IoError::Package(format!(
                "{} has no block hash table, so it cannot be pinned: re-cook it",
                self.name
            ))
        };
        if self.leaves.is_none() || self.header.flags & FLAG_BLOCK_LEAVES == 0 {
            return Err(unpinnable());
        }
        let prefix = self.signed_prefix.ok_or_else(unpinnable)?;
        let mut hasher = ContentHash::hasher();
        hasher.field(DIGEST_TAG);
        hasher.update(&prefix);
        hasher.update(&self.header.merkle_root);
        Ok(PackageDigest(hasher.finish().0))
    }

    /// Checks that this is the package `expected` pins (IO-24): [`IoError::WrongPackage`],
    /// naming both digests and this package's build id, when it is another.
    pub fn check_pin(&self, expected: &PackageDigest) -> Result<(), IoError> {
        let found = self.digest()?;
        if found != *expected {
            return Err(IoError::WrongPackage {
                package: self.name.clone(),
                expected: expected.to_hex(),
                found: found.to_hex(),
                build_id: self.header.build_id,
            });
        }
        Ok(())
    }

    pub fn header(&self) -> &PackageHeader {
        &self.header
    }

    pub fn len_bytes(&self) -> u64 {
        self.len
    }

    pub fn asset_count(&self) -> usize {
        self.toc.len()
    }

    fn index_of(&self, id: AssetId) -> Option<usize> {
        self.toc.binary_search_by_key(&id, |entry| entry.id).ok()
    }

    pub fn contains(&self, id: AssetId) -> bool {
        self.index_of(id).is_some()
    }

    /// The id stored for a content path.
    pub fn lookup_path(&self, path: &str) -> Option<AssetId> {
        self.by_path
            .get(path)
            .map(|index| self.toc[*index as usize].id)
    }

    /// Every asset, in id order.
    pub fn assets(&self) -> impl Iterator<Item = PackagedAsset> + '_ {
        self.toc
            .iter()
            .enumerate()
            .map(|(index, entry)| PackagedAsset {
                id: entry.id,
                type_code: entry.type_code,
                path: self.paths[index].clone(),
                levels: self
                    .levels_of(entry)
                    .map(|sub| (sub.level, sub.size))
                    .collect(),
            })
    }

    /// The decoded size of each level of `id`, level 0 (the coarsest) first, when the package
    /// has it and its levels run from 0 without a gap.
    pub fn levels(&self, id: AssetId) -> Option<Vec<u64>> {
        let entry = &self.toc[self.index_of(id)?];
        let mut out = Vec::with_capacity(usize::from(entry.sub_count));
        for sub in self.levels_of(entry) {
            if usize::from(sub.level) != out.len() {
                return None;
            }
            out.push(sub.size);
        }
        Some(out)
    }

    fn levels_of<'a>(
        &'a self,
        entry: &TocEntry,
    ) -> impl Iterator<Item = &'a SubEntry> + 'a + use<'a> {
        let start = entry.first_sub as usize;
        self.subs[start..start + usize::from(entry.sub_count)].iter()
    }

    fn sub(&self, id: AssetId, level: u8) -> Result<&SubEntry, IoError> {
        let index = self.index_of(id).ok_or(IoError::AssetNotFound(id))?;
        self.levels_of(&self.toc[index])
            .find(|sub| sub.level == level)
            .ok_or(IoError::AssetNotFound(id))
    }

    /// The bytes of one level of an asset.
    pub fn read_level(&self, id: AssetId, level: u8) -> Result<Vec<u8>, IoError> {
        let sub = *self.sub(id, level)?;
        let stored = self.stored_blocks(sub.first_block, sub.block_count)?;
        let mut out = vec![0u8; sub.size as usize];
        let mut at = 0;
        for (index, bytes) in (sub.first_block..).zip(&stored) {
            let size = self.blocks[index as usize].usize as usize;
            self.decode_block(index, bytes, &mut out[at..at + size])?;
            at += size;
        }
        Ok(out)
    }

    /// The file bytes a level's blocks are stored in, first block's start to last block's end.
    pub fn level_span(&self, id: AssetId, level: u8) -> Result<std::ops::Range<u64>, IoError> {
        let sub = *self.sub(id, level)?;
        let first = &self.blocks[sub.first_block as usize];
        let last = &self.blocks[(sub.first_block + sub.block_count) as usize - 1];
        Ok(first.offset..last.offset + u64::from(last.csize))
    }

    /// The range chunks, by index, that a reader over HTTP fetches to read a level; `None` for a
    /// package without range chunks (APIPE-38).
    pub fn level_chunks(
        &self,
        id: AssetId,
        level: u8,
    ) -> Result<Option<std::ops::Range<u64>>, IoError> {
        let span = self.level_span(id, level)?;
        Ok(self.header.chunks_for(span.start, span.end - span.start))
    }

    /// How many blocks a level is stored in; 0 for a level the package lacks.
    pub fn level_block_count(&self, id: AssetId, level: u8) -> u32 {
        self.sub(id, level).map_or(0, |sub| sub.block_count)
    }

    /// [`Self::read_level`], with the blocks read and checked on this thread and decoded one
    /// block a job on `jobs` into one buffer. After a block fails the others stop before they
    /// start; the error is the lowest-numbered failing block's.
    pub fn read_level_on(
        &self,
        id: AssetId,
        level: u8,
        jobs: &JobSystem,
    ) -> Result<Vec<u8>, IoError> {
        let sub = *self.sub(id, level)?;
        let stored: Vec<(u32, Cow<'_, [u8]>)> = (sub.first_block..)
            .zip(self.stored_blocks(sub.first_block, sub.block_count)?)
            .collect();
        let refs: Vec<(u32, &[u8])> = stored.iter().map(|(i, b)| (*i, b.as_ref())).collect();
        let mut out = vec![0u8; sub.size as usize];
        self.decode_blocks(&refs, &mut out, Some((jobs, DECODE_JOB.priority)), &|| {
            false
        })?;
        Ok(out)
    }

    /// `len` bytes at `offset` of level 0, reading only the blocks that hold them.
    pub fn read_range(&self, id: AssetId, offset: u64, len: u64) -> Result<Vec<u8>, IoError> {
        let sub = *self.sub(id, 0)?;
        let end = offset
            .checked_add(len)
            .filter(|end| *end <= sub.size)
            .ok_or_else(|| IoError::Package(format!("range past the end of {id}")))?;
        // The blocks holding the range, read together: over HTTP their chunks are asked for,
        // kept and copied as one span (IO-21), so a range of many blocks is never dropped part
        // way through.
        let mut wanted = Vec::new();
        let mut at = 0u64;
        for index in sub.first_block..sub.first_block + sub.block_count {
            let size = u64::from(self.blocks[index as usize].usize);
            if at + size > offset && at < end {
                wanted.push((index, at, size));
            }
            at += size;
        }
        let mut out = Vec::with_capacity(len as usize);
        let Some(&(first, _, _)) = wanted.first() else {
            return Ok(out);
        };
        let stored = self.stored_blocks(first, wanted.len() as u32)?;
        for ((index, at, size), bytes) in wanted.into_iter().zip(&stored) {
            let mut block = vec![0u8; size as usize];
            self.decode_block(index, bytes, &mut block)?;
            let from = offset.saturating_sub(at) as usize;
            let to = (end - at).min(size) as usize;
            out.extend_from_slice(&block[from..to]);
        }
        Ok(out)
    }

    /// A block's stored bytes, before any decompression.
    fn raw_block(&self, index: u32) -> Result<Vec<u8>, IoError> {
        let block = self.blocks[index as usize];
        self.bytes_at(block.offset, u64::from(block.csize))
    }

    /// `len` bytes from `offset`, which the tables have already checked lie inside the file.
    pub(crate) fn bytes_at(&self, offset: u64, len: u64) -> Result<Vec<u8>, IoError> {
        match &self.source {
            Source::Memory(bytes) => {
                let start = offset as usize;
                bytes
                    .get(start..start + len as usize)
                    .map(<[u8]>::to_vec)
                    .ok_or_else(|| IoError::Package(format!("{}: read past the end", self.name)))
            }
            Source::File { .. } => Ok(self
                .file_ranges(&[(offset, len)])?
                .pop()
                .unwrap_or_default()),
            Source::Ranged(bytes) => bytes.bytes_at(offset, len),
        }
    }

    /// Reads byte ranges of a package file in one batch.
    fn file_ranges(&self, ranges: &[(u64, u64)]) -> Result<Vec<Vec<u8>>, IoError> {
        let Source::File { file, reads } = &self.source else {
            return Err(IoError::Package(format!("{}: not a file", self.name)));
        };
        reads
            .read_ranges(file, ranges)
            .map_err(|err| IoError::Read {
                path: self.name.clone(),
                message: err.to_string(),
            })
    }

    /// The backend a file package reads on; `None` for one held in memory.
    pub fn read_backend(&self) -> Option<euc_platform::ReadBackendKind> {
        match &self.source {
            Source::Memory(_) | Source::Ranged(_) => None,
            Source::File { reads, .. } => Some(reads.kind()),
        }
    }

    /// Decompresses block `index` from its checked stored bytes into `out`, which is exactly
    /// its decompressed size.
    fn decode_block(&self, index: u32, stored: &[u8], out: &mut [u8]) -> Result<(), IoError> {
        let block = self.blocks[index as usize];
        if block.codec == Codec::Raw as u8 {
            out.copy_from_slice(stored);
            return Ok(());
        }
        let corrupt = || IoError::Corrupt {
            package: self.name.clone(),
            block: index,
        };
        let dict = match block.dict {
            0 => None,
            k => Some(&self.dictionaries[usize::from(k) - 1]),
        };
        let mut decoder = match lock(&self.decoders).pop() {
            Some(decoder) => decoder,
            None => BlockDecoder::new().map_err(|err| IoError::Package(err.to_string()))?,
        };
        let result = decoder.decompress_zstd(stored, out, dict);
        lock(&self.decoders).push(decoder);
        result.map_err(|_| corrupt())
    }

    /// A block's stored bytes, with its hash checked as `io.verify_blocks` says.
    fn stored_block(&self, index: u32) -> Result<Cow<'_, [u8]>, IoError> {
        let block = self.blocks[index as usize];
        let bytes =
            match &self.source {
                // Borrowed from memory: nothing is copied before decompression.
                Source::Memory(bytes) => {
                    let start = block.offset as usize;
                    Cow::Borrowed(bytes.get(start..start + block.csize as usize).ok_or_else(
                        || IoError::Package(format!("{}: read past the end", self.name)),
                    )?)
                }
                Source::File { .. } | Source::Ranged(_) => Cow::Owned(self.raw_block(index)?),
            };
        self.check_block(index, bytes)
    }

    /// Blocks `first..first + count`'s stored bytes, hash-checked as `stored_block` checks
    /// them. A file package reads them all in one batch, so they are on the device together.
    fn stored_blocks(&self, first: u32, count: u32) -> Result<Vec<Cow<'_, [u8]>>, IoError> {
        let range = first..first + count;
        if let Source::Ranged(bytes) = &self.source {
            // Every chunk the blocks need is asked for at once, so one read fetches them
            // together, and the span is copied under one lock once all are in (IO-21): no chunk
            // of it is dropped between the check and the copy, whatever thread delivers.
            let start = self.blocks[first as usize].offset;
            let last = self.blocks[(first + count) as usize - 1];
            let span = bytes.bytes_at(start, last.offset + u64::from(last.csize) - start)?;
            return range
                .map(|index| {
                    let block = self.blocks[index as usize];
                    let from = (block.offset - start) as usize;
                    let stored = span[from..from + block.csize as usize].to_vec();
                    self.check_block(index, Cow::Owned(stored))
                })
                .collect();
        }
        if matches!(self.source, Source::Memory(_)) || count < 2 {
            return range.map(|index| self.stored_block(index)).collect();
        }
        let ranges: Vec<(u64, u64)> = range
            .clone()
            .map(|index| {
                let block = self.blocks[index as usize];
                (block.offset, u64::from(block.csize))
            })
            .collect();
        let bytes = self.file_ranges(&ranges)?;
        range
            .zip(bytes)
            .map(|(index, bytes)| self.check_block(index, Cow::Owned(bytes)))
            .collect()
    }

    /// Checks a block's stored bytes against its hash as `io.verify_blocks` says.
    fn check_block<'a>(&self, index: u32, bytes: Cow<'a, [u8]>) -> Result<Cow<'a, [u8]>, IoError> {
        let check = match self.verify {
            VerifyMode::Never => false,
            VerifyMode::Always => true,
            VerifyMode::FirstRead => !self.verified[index as usize].load(Ordering::Acquire),
        };
        let bad = || {
            if let Source::Ranged(ranged) = &self.source {
                // A bad fetch: drop its chunks, so a later read fetches and checks them again.
                let block = self.blocks[index as usize];
                ranged.forget(block.offset, u64::from(block.csize));
            }
            IoError::Corrupt {
                package: self.name.clone(),
                block: index,
            }
        };
        if check {
            if block_hash(&bytes) != self.blocks[index as usize].hash {
                return Err(bad());
            }
            if !self.leaf_reads {
                self.verified[index as usize].store(true, Ordering::Release);
            }
        }
        // The signed leaf, on every read and on these very bytes, before anything decodes
        // them (IO-22): the cheaper xxh3 above runs first.
        if self.leaf_reads {
            let leaf = self.leaves.as_ref().map(|leaves| leaves[index as usize]);
            if leaf != Some(ContentHash::of(&bytes).0) {
                return Err(bad());
            }
        }
        Ok(bytes)
    }

    /// The package's dictionaries.
    pub fn dictionary_count(&self) -> usize {
        self.dictionaries.len()
    }

    /// The block table, in data order.
    pub fn blocks(&self) -> &[BlockEntry] {
        &self.blocks
    }

    /// Each block's blake3 from the block hash table, when the package has one (IO-22).
    pub fn block_leaves(&self) -> Option<&[[u8; 32]]> {
        self.leaves.as_deref()
    }

    /// Checks every block hash and the blake3 root (`io.verify_package`). Hashes cover the
    /// stored bytes, so nothing is decompressed.
    pub fn verify_all(&self) -> Result<PackageCheck, IoError> {
        let mut check = PackageCheck::default();
        let mut leaves = ContentHash::hasher();
        leaves.field(MERKLE_TAG);
        for index in 0..self.blocks.len() as u32 {
            let bytes = self.raw_block(index)?;
            let leaf = ContentHash::of(&bytes).0;
            // With a block hash table, each block against its leaf too (IO-22).
            let leaf_bad = self
                .leaves
                .as_ref()
                .is_some_and(|table| table[index as usize] != leaf);
            if block_hash(&bytes) != self.blocks[index as usize].hash || leaf_bad {
                check.bad_blocks.push(index);
            }
            leaves.update(&leaf);
        }
        check.merkle_ok = leaves.finish().0 == self.header.merkle_root;
        Ok(check)
    }
}

/// Table extents checked against the file length.
/// The table regions a reader parsed, in file order.
struct TableParts<'a> {
    tables: &'a [u8],
    leaves: &'a [u8],
    names: &'a [u8],
    dicts: &'a [u8],
}

/// The bytes of padding between table regions hashed at a time.
const GAP_PIECE: u64 = 1 << 20;

/// The blake3 a package's signature covers besides its root (IO-25): the header with
/// [`FLAG_SIGNED`] set and the signature zeroed, then `HEADER_SIZE..data_off`, built from the
/// table regions the reader parsed and the padding between them, which `gap` reads (nothing
/// parses padding, so where it comes from does not matter). The same bytes, in the same order,
/// as hashing `HEADER_SIZE..data_off` whole.
fn signed_prefix(
    header: &PackageHeader,
    extents: &Extents,
    parts: TableParts<'_>,
    gap: &mut dyn FnMut(u64, u64) -> Result<Vec<u8>, IoError>,
) -> Result<[u8; 32], IoError> {
    let mut signed = header.clone();
    signed.flags |= FLAG_SIGNED;
    signed.signature = Vec::new();
    let mut hasher = ContentHash::hasher();
    hasher.update(&signed.to_bytes());
    let mut padding = |hasher: &mut euc_asset_db::ContentHasher, from: u64, to: u64| {
        let mut at = from;
        while at < to {
            let n = (to - at).min(GAP_PIECE);
            hasher.update(&gap(at, n)?);
            at += n;
        }
        Ok::<(), IoError>(())
    };
    hasher.update(parts.tables);
    hasher.update(parts.leaves);
    let leaves_end = extents.leaves_off + extents.leaves_len;
    padding(&mut hasher, leaves_end, header.names_off)?;
    hasher.update(parts.names);
    let names_end = header.names_off + header.names_len;
    if extents.dicts_len > 0 {
        padding(&mut hasher, names_end, header.dict_off)?;
        hasher.update(parts.dicts);
    } else {
        padding(&mut hasher, names_end, header.data_off)?;
    }
    Ok(hasher.finish().0)
}

struct Extents {
    tables_len: u64,
    /// The block hash table ([`FLAG_BLOCK_LEAVES`]): right after the block table, 32 bytes a
    /// block; 0 bytes without the flag.
    leaves_off: u64,
    leaves_len: u64,
    /// The dictionary table and the dictionaries' bytes, from `dict_off` to the data.
    dicts_len: u64,
}

impl Extents {
    fn check(header: &PackageHeader, len: u64, name: &str) -> Result<Self, IoError> {
        let bad = |what: &str| IoError::Package(format!("{name}: {what}"));
        let toc_len = u64::from(header.asset_count) * TOC_ENTRY;
        let sub_len = u64::from(header.sub_count) * SUB_ENTRY;
        let block_len = u64::from(header.block_count) * BLOCK_ENTRY;
        if header.toc_off != HEADER_SIZE
            || header.sub_off != header.toc_off + toc_len
            || header.block_off != header.sub_off + sub_len
        {
            return Err(bad("table offsets do not follow each other"));
        }
        let tables_end = header.block_off + block_len;
        let leaves_len = if header.flags & FLAG_BLOCK_LEAVES != 0 {
            if header.version < 2 {
                return Err(bad("a block hash table in a version 1 package"));
            }
            u64::from(header.block_count) * LEAF_ENTRY
        } else {
            0
        };
        let leaves_end = tables_end
            .checked_add(leaves_len)
            .ok_or_else(|| bad("the block hash table overflows"))?;
        let names_end = header
            .names_off
            .checked_add(header.names_len)
            .ok_or_else(|| bad("path table overflows"))?;
        if tables_end > len || names_end > len || header.data_off > len {
            return Err(bad("tables run past the end of the file"));
        }
        if header.names_off < tables_end || header.data_off < names_end {
            return Err(bad("tables overlap"));
        }
        if leaves_end > header.names_off {
            return Err(bad("the block hash table runs into the path table"));
        }
        let dicts_len = if header.dict_count == 0 {
            // Version 1 never read the field; version 2 writes 0 with no dictionaries.
            if header.version >= 2 && header.dict_off != 0 {
                return Err(bad("a dictionary offset with no dictionaries"));
            }
            0
        } else {
            if header.version == 1 || header.dict_count > MAX_DICTS {
                return Err(bad("bad dictionary count"));
            }
            let table_end = header
                .dict_off
                .checked_add(u64::from(header.dict_count) * DICT_ENTRY)
                .ok_or_else(|| bad("dictionary table overflows"))?;
            if header.dict_off < names_end || table_end > header.data_off {
                return Err(bad("the dictionary table is out of place"));
            }
            header.data_off - header.dict_off
        };
        // The region is read whole before any block is checked, so it is bounded by what the
        // table can describe: each entry and its dictionary, and the padding before the data.
        let most = u64::from(header.dict_count) * (DICT_ENTRY + u64::from(MAX_DICT_BYTES))
            + (BLOCK_ALIGN - 1);
        if header.dict_count > 0 && dicts_len > most {
            return Err(bad("dictionaries run too long"));
        }
        Ok(Self {
            tables_len: tables_end - header.toc_off,
            leaves_off: tables_end,
            leaves_len,
            dicts_len,
        })
    }
}

/// Reads the dictionary table and prepares each dictionary. `region` runs from `dict_off` to
/// the data blocks.
fn read_dictionaries(
    name: &str,
    header: &PackageHeader,
    region: &[u8],
) -> Result<Vec<DecoderDict>, IoError> {
    let bad = |what: String| IoError::Package(format!("{name}: {what}"));
    let mut r = Cursor::new(region);
    let table_end = header.dict_off + u64::from(header.dict_count) * DICT_ENTRY;
    let mut out = Vec::with_capacity(usize::from(header.dict_count));
    for k in 0..header.dict_count {
        let entry = DictEntry {
            offset: r.u64()?,
            size: r.u32()?,
            zstd_dict_id: r.u32()?,
            codec: {
                let codec = r.u8()?;
                if r.take(3)? != [0, 0, 0] {
                    return Err(bad(format!("dictionary {k} has padding set")));
                }
                codec
            },
            hash: r.u32()?,
        };
        let end = entry.offset.checked_add(u64::from(entry.size));
        if entry.codec != Codec::Zstd as u8
            || entry.size == 0
            || entry.size > MAX_DICT_BYTES
            || entry.offset < table_end
            || end.is_none_or(|end| end > header.data_off)
        {
            return Err(bad(format!("dictionary {k} is out of place")));
        }
        let at = (entry.offset - header.dict_off) as usize;
        let bytes = &region[at..at + entry.size as usize];
        if block_hash(bytes) != entry.hash {
            return Err(bad(format!("dictionary {k} does not match its hash")));
        }
        out.push(DecoderDict::new(bytes).map_err(|err| bad(format!("dictionary {k}: {err}")))?);
    }
    Ok(out)
}

// ---------- Stored reads (IO-12) ----------

/// A mount's answer before decoding.
pub enum StoredRead {
    /// Final bytes: a loose file, a memory mount, or package blocks that are all raw.
    Ready(Vec<u8>),
    /// Package blocks, hash-checked and not yet decoded.
    Blocks(StoredBlocks),
}

impl StoredRead {
    /// The final bytes, decoding on the calling thread when needed.
    pub fn into_bytes(self) -> Result<Vec<u8>, IoError> {
        match self {
            StoredRead::Ready(bytes) => Ok(bytes),
            StoredRead::Blocks(blocks) => blocks.decode(),
        }
    }
}

/// Stored blocks and what decoding them needs, with the part of the decoded bytes the request
/// asked for. Owned and `'static`, so a job can take it. For a package held in memory the blocks
/// are borrowed from it through the reader's `Arc`, not copied.
pub struct StoredBlocks {
    reader: Arc<PackageReader>,
    /// Block indexes in order, with their stored bytes; `None` for a package in memory.
    blocks: Vec<(u32, Option<Vec<u8>>)>,
    /// The decoded size of every block together.
    total: u64,
    /// The request's part of the decoded bytes.
    cut: std::ops::Range<u64>,
    stored_len: u64,
}

impl std::fmt::Debug for StoredBlocks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredBlocks")
            .field("package", &self.reader.name)
            .field("blocks", &self.blocks.len())
            .field("stored_len", &self.stored_len)
            .field("decoded_len", &self.decoded_len())
            .finish()
    }
}

impl StoredBlocks {
    pub fn block_count(&self) -> u32 {
        self.blocks.len() as u32
    }

    pub fn stored_len(&self) -> u64 {
        self.stored_len
    }

    /// The request's bytes after decoding and cutting.
    pub fn decoded_len(&self) -> u64 {
        self.cut.end - self.cut.start
    }

    /// Decodes on the calling thread.
    pub fn decode(self) -> Result<Vec<u8>, IoError> {
        self.decode_on(None, &|| false)
    }

    /// Decodes into one buffer: inline, or with `jobs` one block a job at `priority`, the
    /// calling thread helping while it waits. Stops before the next block once `cancelled`
    /// says so, and is not asked again; after a failure it skips only higher-numbered blocks,
    /// so the error is always the lowest-numbered failing block's.
    pub(crate) fn decode_on(
        self,
        jobs: Option<(&JobSystem, TaskPriority)>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<u8>, IoError> {
        let mut out = vec![0u8; self.total as usize];
        let stored: Vec<(u32, &[u8])> = self
            .blocks
            .iter()
            .map(|(index, bytes)| {
                let bytes = match bytes {
                    Some(bytes) => Ok(bytes.as_slice()),
                    None => self.reader.memory_block(*index),
                };
                bytes.map(|bytes| (*index, bytes))
            })
            .collect::<Result<_, _>>()?;
        self.reader
            .decode_blocks(&stored, &mut out, jobs, cancelled)?;
        if self.cut.start == 0 && self.cut.end == self.total {
            return Ok(out);
        }
        out.truncate(self.cut.end as usize);
        out.drain(..self.cut.start as usize);
        Ok(out)
    }
}

impl PackageReader {
    /// The stored and decoded bytes of one level, from the tables checked at open.
    pub fn level_sizes(&self, id: AssetId, level: u8) -> Option<(u64, u64)> {
        let sub = *self.sub(id, level).ok()?;
        Some((self.stored_of(sub.first_block, sub.block_count), sub.size))
    }

    /// The stored bytes a range of level 0 reads, and its length.
    pub fn range_sizes(&self, id: AssetId, offset: u64, len: u64) -> Option<(u64, u64)> {
        let (first, count, _) = self.range_blocks(id, offset, len).ok()?;
        Some((self.stored_of(first, count), len))
    }

    fn stored_of(&self, first: u32, count: u32) -> u64 {
        self.blocks[first as usize..(first + count) as usize]
            .iter()
            .map(|block| u64::from(block.csize))
            .sum()
    }

    /// The blocks of level 0 that hold `[offset, offset + len)`, and where the range starts in
    /// the first of them.
    fn range_blocks(&self, id: AssetId, offset: u64, len: u64) -> Result<(u32, u32, u64), IoError> {
        let sub = *self.sub(id, 0)?;
        let end = offset
            .checked_add(len)
            .filter(|end| *end <= sub.size)
            .ok_or_else(|| IoError::Package(format!("range past the end of {id}")))?;
        let (mut first, mut count, mut skip, mut at) = (None, 0u32, 0u64, 0u64);
        for index in sub.first_block..sub.first_block + sub.block_count {
            let size = u64::from(self.blocks[index as usize].usize);
            if at + size > offset && at < end {
                if first.is_none() {
                    first = Some(index);
                    skip = offset - at;
                }
                count += 1;
            }
            at += size;
        }
        Ok((first.unwrap_or(sub.first_block), count, skip))
    }

    /// One level's blocks, read and hash-checked, not decoded.
    pub fn read_level_stored(
        self: &Arc<Self>,
        id: AssetId,
        level: u8,
    ) -> Result<StoredRead, IoError> {
        let sub = *self.sub(id, level)?;
        self.stored_read(sub.first_block, sub.block_count, 0, sub.size)
    }

    /// The blocks holding a range of level 0, read and hash-checked, not decoded.
    pub fn read_range_stored(
        self: &Arc<Self>,
        id: AssetId,
        offset: u64,
        len: u64,
    ) -> Result<StoredRead, IoError> {
        let (first, count, skip) = self.range_blocks(id, offset, len)?;
        self.stored_read(first, count, skip, len)
    }

    /// Reads blocks `first..first + count` and checks their hashes. All raw: the bytes are
    /// assembled and cut here, which is copying, not decoding.
    fn stored_read(
        self: &Arc<Self>,
        first: u32,
        count: u32,
        skip: u64,
        len: u64,
    ) -> Result<StoredRead, IoError> {
        let memory = matches!(self.source, Source::Memory(_));
        let mut blocks = Vec::with_capacity(count as usize);
        let mut total = 0u64;
        let mut raw = true;
        for (index, stored) in (first..).zip(self.stored_blocks(first, count)?) {
            let block = self.blocks[index as usize];
            raw &= block.codec == Codec::Raw as u8;
            total += u64::from(block.usize);
            blocks.push((index, (!memory).then(|| stored.into_owned())));
        }
        let cut = skip..skip + len;
        if raw {
            let mut out = Vec::with_capacity(len as usize);
            let mut at = 0u64;
            for (index, bytes) in &blocks {
                let bytes = match bytes {
                    Some(bytes) => bytes.as_slice(),
                    None => self.memory_block(*index)?,
                };
                let size = bytes.len() as u64;
                let from = cut.start.saturating_sub(at).min(size);
                let to = cut.end.saturating_sub(at).min(size);
                out.extend_from_slice(&bytes[from as usize..to as usize]);
                at += size;
            }
            return Ok(StoredRead::Ready(out));
        }
        Ok(StoredRead::Blocks(StoredBlocks {
            reader: Arc::clone(self),
            stored_len: self.stored_of(first, count),
            blocks,
            total,
            cut,
        }))
    }

    /// A block's stored bytes in a package held in memory.
    fn memory_block(&self, index: u32) -> Result<&[u8], IoError> {
        let block = self.blocks[index as usize];
        match &self.source {
            Source::Memory(bytes) => {
                let start = block.offset as usize;
                bytes
                    .get(start..start + block.csize as usize)
                    .ok_or_else(|| IoError::Package(format!("{}: read past the end", self.name)))
            }
            Source::File { .. } | Source::Ranged(_) => Err(IoError::Package(format!(
                "{}: block {index} is not in memory",
                self.name
            ))),
        }
    }

    /// Decodes checked stored blocks, in order, into `out`, which is exactly their decoded
    /// size: inline, or one block a job on `jobs` into disjoint slices of `out`.
    fn decode_blocks(
        &self,
        stored: &[(u32, &[u8])],
        out: &mut [u8],
        jobs: Option<(&JobSystem, TaskPriority)>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<(), IoError> {
        let mut slices = Vec::with_capacity(stored.len());
        let mut rest = out;
        for &(index, bytes) in stored {
            let (slice, tail) = rest.split_at_mut(self.blocks[index as usize].usize as usize);
            slices.push((index, bytes, slice));
            rest = tail;
        }
        // A block is skipped only once a lower-numbered block has failed, so the lowest failing
        // block always runs and its error is the one reported, whatever order jobs run in.
        let failed_at = AtomicU32::new(u32::MAX);
        let stopped = AtomicBool::new(false);
        let errors: Mutex<Vec<(u32, IoError)>> = Mutex::new(Vec::new());
        let decode = |index: u32, bytes: &[u8], slice: &mut [u8]| {
            if stopped.load(Ordering::Acquire) || failed_at.load(Ordering::Acquire) < index {
                return;
            }
            if cancelled() {
                stopped.store(true, Ordering::Release);
                return;
            }
            if let Err(err) = self.decode_block(index, bytes, slice) {
                failed_at.fetch_min(index, Ordering::AcqRel);
                lock(&errors).push((index, err));
            }
        };
        match jobs {
            Some((jobs, priority)) if slices.len() > 1 => {
                let desc = JobDesc {
                    priority,
                    ..DECODE_JOB
                };
                jobs.scope(|scope| {
                    for (index, bytes, slice) in slices {
                        let decode = &decode;
                        scope.spawn(desc, move || decode(index, bytes, slice));
                    }
                });
            }
            _ => {
                for (index, bytes, slice) in slices {
                    decode(index, bytes, slice);
                }
            }
        }
        // The lowest failing block's error; else a cancel.
        match lock(&errors).drain(..).min_by_key(|(index, _)| *index) {
            Some((_, err)) => Err(err),
            None if stopped.load(Ordering::Acquire) => Err(IoError::Cancelled),
            None => Ok(()),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Bounds-checked little-endian reads.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], IoError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| IoError::Package("truncated".into()))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, IoError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, IoError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2")))
    }

    fn u32(&mut self) -> Result<u32, IoError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }

    fn u64(&mut self) -> Result<u64, IoError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IO-23: nothing a writer knows goes past [`HEADER_FIELDS_END`], and a header re-serialises
    /// to the bytes it was parsed from, reserved bytes included.
    #[test]
    fn the_header_round_trips_its_reserved_bytes() {
        let header = PackageHeader {
            version: VERSION,
            flags: !REQUIRED_FLAGS,
            asset_count: u32::MAX,
            sub_count: u32::MAX,
            block_count: u32::MAX,
            dict_count: u16::MAX,
            toc_off: u64::MAX,
            sub_off: u64::MAX,
            block_off: u64::MAX,
            dict_off: u64::MAX,
            data_off: u64::MAX,
            merkle_root: [0xff; 32],
            signature: vec![0xff; 64],
            build_id: u128::MAX,
            platform: u32::MAX,
            names_off: u64::MAX,
            names_len: u64::MAX,
            range_chunk: MIN_RANGE_CHUNK,
            reserved: Vec::new(),
        };
        let bytes = header.to_bytes();
        assert_eq!(bytes.len() as u64, HEADER_SIZE);
        assert!(bytes[..HEADER_FIELDS_END as usize].ends_with(&MIN_RANGE_CHUNK.to_le_bytes()));
        assert!(bytes[HEADER_FIELDS_END as usize..].iter().all(|b| *b == 0));
        let mut raw = bytes.clone();
        raw[HEADER_FIELDS_END as usize] = 7;
        raw[HEADER_SIZE as usize - 1] = 9;
        let parsed = PackageHeader::parse(&raw).unwrap();
        assert_eq!(parsed.to_bytes(), raw);
    }

    fn asset(n: u128, path: &str, levels: Vec<Vec<u8>>) -> PackageAsset {
        PackageAsset {
            id: AssetId(n),
            type_name: "euc.data".into(),
            path: Some(path.into()),
            locality: 0,
            levels,
        }
    }

    fn sample() -> Vec<PackageAsset> {
        let big: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
        vec![
            asset(3, "c.bin", vec![b"coarse".to_vec(), big.clone()]),
            asset(1, "a.bin", vec![b"hello".to_vec()]),
            asset(2, "b.bin", vec![Vec::new()]),
        ]
    }

    fn pack(assets: Vec<PackageAsset>) -> Vec<u8> {
        let mut writer = PackageWriter::new(7, 1);
        for asset in assets {
            writer.add(asset).unwrap();
        }
        writer.finish().unwrap()
    }

    #[test]
    fn a_reader_over_only_the_tables_finds_spans_and_reads_no_data() {
        let bytes = pack(sample());
        let whole = PackageReader::from_bytes("t.mpak", bytes.clone(), VerifyMode::Always).unwrap();
        let table_len = whole.header().table_len() as usize;
        let len = bytes.len() as u64;
        let tables =
            PackageReader::from_tables("t.mpak", len, bytes[..table_len].to_vec()).unwrap();
        assert_eq!(tables.len_bytes(), len);
        assert_eq!(tables.asset_count(), 3);
        assert_eq!(tables.lookup_path("c.bin"), Some(AssetId(3)));
        for level in 0..2 {
            assert_eq!(
                tables.level_span(AssetId(3), level).unwrap(),
                whole.level_span(AssetId(3), level).unwrap()
            );
        }
        assert!(tables.read_level(AssetId(3), 1).is_err(), "no data is here");
        // Extra bytes past the tables are dropped; too few are refused.
        assert!(PackageReader::from_tables("t.mpak", len, bytes.clone()).is_ok());
        assert!(
            PackageReader::from_tables("t.mpak", len, bytes[..table_len - 1].to_vec()).is_err()
        );
        assert!(PackageReader::from_tables("t.mpak", 10, bytes[..table_len].to_vec()).is_err());
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_cancel_stops_the_decode_before_its_next_block() {
        let mut writer = PackageWriter::new(7, 1);
        writer.set_zstd_level(3).unwrap();
        let big: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
        writer.add(asset(1, "a.bin", vec![big])).unwrap();
        let bytes = writer.finish().unwrap();
        let reader =
            Arc::new(PackageReader::from_bytes("t.mpak", bytes, VerifyMode::Always).unwrap());
        let Ok(StoredRead::Blocks(blocks)) = reader.read_level_stored(AssetId(1), 0) else {
            panic!("a compressed level");
        };
        assert!(blocks.block_count() >= 3);
        // Not cancelled for the first block, cancelled from the second on.
        let asked = AtomicU32::new(0);
        let cancelled = || asked.fetch_add(1, Ordering::SeqCst) >= 1;
        assert_eq!(blocks.decode_on(None, &cancelled), Err(IoError::Cancelled));
        assert_eq!(
            asked.load(Ordering::SeqCst),
            2,
            "not asked again after the cancel"
        );
    }

    /// Assets whose sizes put blocks across 64 KiB boundaries if nothing stops them.
    fn uneven() -> Vec<PackageAsset> {
        (1..40u128)
            .map(|n| {
                let len = (n as usize * 7_919) % 150_000 + 1;
                let bytes = (0..len)
                    .map(|k| ((k * 31 + n as usize) % 253) as u8)
                    .collect();
                let mut asset = asset(n, &format!("{n}.bin"), vec![bytes]);
                asset.locality = (n % 3) as u64;
                asset
            })
            .collect()
    }

    fn pack_chunked(assets: Vec<PackageAsset>, chunk: u32, zstd: u8) -> Vec<u8> {
        let mut writer = PackageWriter::new(7, 1);
        writer.set_zstd_level(zstd).unwrap();
        writer.set_range_chunk(chunk).unwrap();
        for asset in assets {
            writer.add(asset).unwrap();
        }
        writer.finish().unwrap()
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn range_chunked_packages_keep_every_block_inside_one_chunk() {
        for (chunk, zstd) in [(MIN_RANGE_CHUNK, 0), (MIN_RANGE_CHUNK, 3), (1 << 20, 3)] {
            let bytes = pack_chunked(uneven(), chunk, zstd);
            assert_eq!(bytes, pack_chunked(uneven(), chunk, zstd), "byte-identical");
            let reader =
                PackageReader::from_bytes("t.mpak", bytes.clone(), VerifyMode::Always).unwrap();
            let header = reader.header();
            assert_eq!(header.range_chunks(), Some(chunk));
            assert_ne!(header.flags & FLAG_RANGE_CHUNKS, 0);
            for block in reader.blocks() {
                let chunks = header
                    .chunks_for(block.offset, u64::from(block.csize))
                    .unwrap();
                assert_eq!(chunks.end - chunks.start, 1, "{block:?} crosses a chunk");
            }
            let plain = PackageReader::from_bytes(
                "p.mpak",
                {
                    let mut writer = PackageWriter::new(7, 1);
                    writer.set_zstd_level(zstd).unwrap();
                    for asset in uneven() {
                        writer.add(asset).unwrap();
                    }
                    writer.finish().unwrap()
                },
                VerifyMode::Always,
            )
            .unwrap();
            assert_eq!(plain.header().range_chunks(), None);
            for asset in uneven() {
                assert_eq!(
                    reader.read_level(asset.id, 0).unwrap(),
                    plain.read_level(asset.id, 0).unwrap()
                );
            }
            // The padding costs at most one largest block a chunk.
            let chunks = (bytes.len() as u64 - header.data_off).div_ceil(u64::from(chunk));
            let plain_len = plain.len_bytes();
            assert!(bytes.len() as u64 <= plain_len + chunks * u64::from(MAX_BLOCK));
        }
    }

    /// A reader over HTTP holds the tables and only the chunks a level needs, and reads it.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn the_tables_and_a_levels_chunks_are_enough_to_read_it() {
        let bytes = pack_chunked(uneven(), MIN_RANGE_CHUNK, 3);
        let header = PackageHeader::read(&bytes[..HEADER_SIZE as usize]).unwrap();
        let full = PackageReader::from_bytes("t.mpak", bytes.clone(), VerifyMode::Always).unwrap();
        let mut fetched = 0;
        for asset in uneven() {
            let mut sparse = vec![0u8; bytes.len()];
            let tables = header.table_len() as usize;
            sparse[..tables].copy_from_slice(&bytes[..tables]);
            let chunks = full.level_chunks(asset.id, 0).unwrap().unwrap();
            for index in chunks.clone() {
                let range = header.chunk_range(index, bytes.len() as u64).unwrap();
                let range = range.start as usize..range.end as usize;
                sparse[range.clone()].copy_from_slice(&bytes[range]);
            }
            fetched += chunks.end - chunks.start;
            let reader = PackageReader::from_bytes("s.mpak", sparse, VerifyMode::Always).unwrap();
            assert_eq!(
                reader.read_level(asset.id, 0).unwrap(),
                full.read_level(asset.id, 0).unwrap()
            );
        }
        assert!(fetched > 0);
        assert_eq!(header.chunk_range(u64::MAX / 2, bytes.len() as u64), None);
    }

    #[test]
    fn range_chunk_sizes_and_layouts_are_checked() {
        let mut writer = PackageWriter::new(7, 1);
        for bad in [1, 4096, MIN_RANGE_CHUNK + 1, MAX_RANGE_CHUNK + 4096] {
            assert!(writer.set_range_chunk(bad).is_err(), "{bad}");
        }
        writer.set_range_chunk(0).unwrap();
        writer.set_range_chunk(MIN_RANGE_CHUNK).unwrap();
        // The header's range chunk field sits after the path table's length.
        const FLAGS: usize = 6;
        const CHUNK: usize = 194;
        let chunked = pack_chunked(sample(), MIN_RANGE_CHUNK, 0);
        assert_eq!(
            u32::from_le_bytes(chunked[CHUNK..CHUNK + 4].try_into().unwrap()),
            MIN_RANGE_CHUNK
        );
        for bad in [100, MIN_RANGE_CHUNK + 1, MAX_RANGE_CHUNK + 4096] {
            let mut tiny = chunked.clone();
            tiny[CHUNK..CHUNK + 4].copy_from_slice(&bad.to_le_bytes());
            assert!(
                matches!(
                    PackageReader::from_bytes("t.mpak", tiny, VerifyMode::Always),
                    Err(IoError::Package(_))
                ),
                "{bad}"
            );
        }
        // A plain package that claims range chunks it does not keep is corrupt.
        let mut claimed = pack(sample());
        let flags = u16::from_le_bytes([claimed[FLAGS], claimed[FLAGS + 1]]) | FLAG_RANGE_CHUNKS;
        claimed[FLAGS..FLAGS + 2].copy_from_slice(&flags.to_le_bytes());
        claimed[CHUNK..CHUNK + 4].copy_from_slice(&MIN_RANGE_CHUNK.to_le_bytes());
        assert!(matches!(
            PackageReader::from_bytes("t.mpak", claimed, VerifyMode::Always),
            Err(IoError::Corrupt { .. })
        ));
    }

    #[test]
    fn packages_round_trip_and_are_byte_identical() {
        let bytes = pack(sample());
        let mut reversed = sample();
        reversed.reverse();
        assert_eq!(bytes, pack(reversed), "insertion order does not matter");
        let reader = PackageReader::from_bytes("t.mpak", bytes, VerifyMode::Always).unwrap();
        assert_eq!(reader.asset_count(), 3);
        assert_eq!(reader.read_level(AssetId(1), 0).unwrap(), b"hello");
        assert_eq!(reader.read_level(AssetId(2), 0).unwrap(), b"");
        assert_eq!(reader.read_level(AssetId(3), 0).unwrap(), b"coarse");
        let big = reader.read_level(AssetId(3), 1).unwrap();
        assert_eq!(big.len(), 200_000);
        assert_eq!(big[150_000], (150_000u32 % 251) as u8);
        assert_eq!(
            reader.read_range(AssetId(3), 0, 6).unwrap(),
            b"coarse",
            "ranges read level 0"
        );
        assert_eq!(reader.lookup_path("a.bin"), Some(AssetId(1)));
        assert!(reader.verify_all().unwrap().ok());
        assert!(matches!(
            reader.read_level(AssetId(9), 0),
            Err(IoError::AssetNotFound(_))
        ));
        let listed: Vec<_> = reader.assets().map(|a| (a.id.0, a.levels.len())).collect();
        assert_eq!(listed, [(1, 1), (2, 1), (3, 2)]);
        for block in &reader.blocks {
            assert_eq!(block.offset % BLOCK_ALIGN, 0, "blocks are 4 KiB aligned");
            assert!(block.csize <= MAX_BLOCK);
        }
    }

    #[test]
    fn coarse_levels_come_first_in_the_data() {
        let reader = PackageReader::from_bytes("t", pack(sample()), VerifyMode::Never).unwrap();
        let first_of = |id, level| {
            let sub = reader.sub(AssetId(id), level).unwrap();
            reader.blocks[sub.first_block as usize].offset
        };
        assert!(first_of(3, 0) < first_of(3, 1));
        assert!(first_of(1, 0) < first_of(3, 1));
    }

    #[test]
    fn corrupt_blocks_are_reported() {
        let mut bytes = pack(sample());
        let reader = PackageReader::from_bytes("t", bytes.clone(), VerifyMode::Never).unwrap();
        let sub = *reader.sub(AssetId(1), 0).unwrap();
        let block = reader.blocks[sub.first_block as usize];
        bytes[block.offset as usize] ^= 0xff;
        let reader = PackageReader::from_bytes("t", bytes.clone(), VerifyMode::FirstRead).unwrap();
        assert_eq!(
            reader.read_level(AssetId(1), 0),
            Err(IoError::Corrupt {
                package: "t".into(),
                block: sub.first_block
            })
        );
        let check = reader.verify_all().unwrap();
        assert_eq!(check.bad_blocks, [sub.first_block]);
        assert!(!check.merkle_ok);
        let lax = PackageReader::from_bytes("t", bytes, VerifyMode::Never).unwrap();
        assert!(lax.read_level(AssetId(1), 0).is_ok(), "Never skips hashes");
    }

    #[test]
    fn hostile_headers_are_rejected_without_allocating() {
        let good = pack(sample());
        assert!(PackageReader::from_bytes("t", b"MPAK".to_vec(), VerifyMode::Never).is_err());
        for (at, value) in [
            (8usize, u32::MAX), // asset count
            (12, u32::MAX),     // sub count
            (16, u32::MAX),     // block count
        ] {
            let mut bytes = good.clone();
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(
                PackageReader::from_bytes("t", bytes, VerifyMode::Never).is_err(),
                "field at {at}"
            );
        }
        let mut bytes = good.clone();
        bytes[54..62].copy_from_slice(&u64::MAX.to_le_bytes()); // data offset
        assert!(PackageReader::from_bytes("t", bytes, VerifyMode::Never).is_err());
        let mut bytes = good.clone();
        bytes[4] = 9; // version
        assert!(PackageReader::from_bytes("t", bytes, VerifyMode::Never).is_err());
        // A block pointing past the end.
        let reader = PackageReader::from_bytes("t", good.clone(), VerifyMode::Never).unwrap();
        let block_off = reader.header.block_off as usize;
        let mut bytes = good.clone();
        bytes[block_off..block_off + 8].copy_from_slice(&(u64::MAX - 2).to_le_bytes());
        assert!(PackageReader::from_bytes("t", bytes, VerifyMode::Never).is_err());
        // Truncation anywhere errors.
        for cut in [100, 4096, 4200, good.len() - 1] {
            assert!(
                PackageReader::from_bytes("t", good[..cut].to_vec(), VerifyMode::Never)
                    .and_then(|r| r.read_level(AssetId(3), 1))
                    .is_err()
            );
        }
    }

    /// A package with the block hash table (IO-22), its zstd blocks compressible.
    fn pack_leaves(assets: Vec<PackageAsset>) -> Vec<u8> {
        let mut writer = PackageWriter::new(7, 1);
        writer.set_zstd_level(3).unwrap();
        writer.set_block_leaves(true);
        for asset in assets {
            writer.add(asset).unwrap();
        }
        writer.finish().unwrap()
    }

    fn reheader(bytes: &[u8], change: impl FnOnce(&mut PackageHeader)) -> Vec<u8> {
        let mut header = PackageHeader::read(&bytes[..HEADER_SIZE as usize]).unwrap();
        change(&mut header);
        let mut out = header.to_bytes();
        out.extend_from_slice(&bytes[HEADER_SIZE as usize..]);
        out
    }

    fn open_error(bytes: Vec<u8>) -> String {
        match PackageReader::from_bytes("t", bytes, VerifyMode::Never) {
            Ok(_) => panic!("opened"),
            Err(err) => err.to_string(),
        }
    }

    /// C10: a package without leaves keeps the bytes it had before IO-22.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_package_without_leaves_keeps_its_bytes() {
        let bytes = pack(sample());
        assert_eq!(
            ContentHash::of(&bytes).to_string(),
            "b3:d7bb4b9f66f9c7330cfc8438496605e75a63b61ce7b687ee50250d9c5867bdc6",
        );
        let reader = PackageReader::from_bytes("t", bytes, VerifyMode::Always).unwrap();
        assert!(reader.block_leaves().is_none());
    }

    /// IO-22: the leaves sit right after the block table, hash to the Merkle root, and a reader
    /// opens and reads the package; a leaf that does not is refused at open.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn the_block_hash_table_sits_after_the_block_table_and_makes_the_root() {
        let bytes = pack_leaves(sample());
        let reader = PackageReader::from_bytes("t", bytes.clone(), VerifyMode::Always).unwrap();
        let header = reader.header().clone();
        assert_ne!(header.flags & FLAG_BLOCK_LEAVES, 0);
        let leaves_off = header.block_off + u64::from(header.block_count) * BLOCK_ENTRY;
        assert_eq!(
            header.names_off,
            leaves_off + u64::from(header.block_count) * LEAF_ENTRY
        );
        let leaves = reader.block_leaves().unwrap();
        assert_eq!(leaves.len(), header.block_count as usize);
        for (index, block) in reader.blocks().iter().enumerate() {
            let stored =
                &bytes[block.offset as usize..(block.offset + u64::from(block.csize)) as usize];
            assert_eq!(leaves[index], ContentHash::of(stored).0);
        }
        assert!(reader.verify_all().unwrap().ok());
        assert_eq!(reader.read_level(AssetId(1), 0).unwrap(), b"hello");
        assert_eq!(reader.read_level(AssetId(3), 1).unwrap().len(), 200_000);
        // The same assets without leaves make the same root: the root does not change.
        let plain = PackageReader::from_bytes("t", pack(sample()), VerifyMode::Never).unwrap();
        let mut zstd = PackageWriter::new(7, 1);
        zstd.set_zstd_level(3).unwrap();
        for asset in sample() {
            zstd.add(asset).unwrap();
        }
        let zstd =
            PackageReader::from_bytes("t", zstd.finish().unwrap(), VerifyMode::Never).unwrap();
        assert_eq!(zstd.header().merkle_root, header.merkle_root);
        assert!(plain.block_leaves().is_none());

        // A changed leaf no longer makes the root.
        let mut bad = bytes.clone();
        bad[leaves_off as usize + 40] ^= 1;
        assert!(open_error(bad).contains("the block hash table does not match the Merkle root"));
    }

    /// C2: a hostile block hash table is refused before it is read.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn hostile_block_hash_tables_are_refused() {
        let good = pack_leaves(sample());
        let header = PackageHeader::read(&good[..HEADER_SIZE as usize]).unwrap();
        let leaves_off = header.block_off + u64::from(header.block_count) * BLOCK_ENTRY;
        // The flag on version 1.
        let error = open_error(reheader(&good, |h| h.version = 1));
        assert!(error.contains("version 1"), "{error}");
        // The path table starting inside the leaves.
        let error = open_error(reheader(&good, |h| h.names_off = leaves_off + 16));
        assert!(error.contains("block hash table runs into"), "{error}");
        // The path table far past the end.
        assert!(PackageReader::from_bytes(
            "t",
            reheader(&good, |h| h.names_off = u64::MAX - 8),
            VerifyMode::Never
        )
        .is_err());
        // More blocks than the tables hold leaves for: the leaves would run past the path
        // table and the data.
        assert!(PackageReader::from_bytes(
            "t",
            reheader(&good, |h| h.block_count += 1000),
            VerifyMode::Never
        )
        .is_err());
        assert!(PackageReader::from_bytes(
            "t",
            reheader(&good, |h| h.block_count = u32::MAX),
            VerifyMode::Never
        )
        .is_err());
        // The flag set on a package that has no leaves: the path table is where the leaves
        // would be, so it is refused, and its signature would not match anyway.
        let error = open_error(reheader(&pack(sample()), |h| h.flags |= FLAG_BLOCK_LEAVES));
        assert!(error.contains("block hash table"), "{error}");
        // No blocks at all: the root is the tag alone, and it opens.
        let empty = PackageWriter::new(1, 0);
        let mut empty = empty;
        empty.set_block_leaves(true);
        let empty = empty.finish().unwrap();
        let reader = PackageReader::from_bytes("t", empty, VerifyMode::Always).unwrap();
        assert_eq!(reader.header().block_count, 0);
        assert_eq!(reader.block_leaves().unwrap().len(), 0);
    }

    /// A reader over only the tables reads the block hash table too, checked against the root
    /// as any other open checks it: a changed leaf is refused (IO-22 with PKG-06).
    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_reader_over_only_the_tables_checks_its_leaves() {
        let bytes = pack_leaves(sample());
        let whole = PackageReader::from_bytes("t", bytes.clone(), VerifyMode::Always).unwrap();
        let header = whole.header().clone();
        let table_len = header.table_len() as usize;
        let len = bytes.len() as u64;
        let tables = PackageReader::from_tables("t", len, bytes[..table_len].to_vec()).unwrap();
        assert!(tables
            .block_leaves()
            .is_some_and(|leaves| !leaves.is_empty()));
        assert_eq!(tables.block_leaves(), whole.block_leaves());
        let extents = Extents::check(&header, len, "t").unwrap();
        assert!(extents.leaves_len > 0);
        let mut bad = bytes[..table_len].to_vec();
        bad[extents.leaves_off as usize] ^= 0x01;
        let Err(err) = PackageReader::from_tables("t", len, bad) else {
            panic!("a changed leaf opened");
        };
        assert!(err.to_string().contains("Merkle root"), "{err}");
    }

    /// C11: a block changed with its xxh3 rewritten to match passes the 32-bit check, so the
    /// leaf is what refuses it, before the zstd decoder runs; `verify_all` names it too.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_block_whose_xxh3_was_rewritten_fails_its_leaf_before_it_decodes() {
        let good = pack_leaves(sample());
        let reader = PackageReader::from_bytes("t", good.clone(), VerifyMode::Never).unwrap();
        let (index, block) = reader
            .blocks()
            .iter()
            .enumerate()
            .find(|(_, block)| block.codec == Codec::Zstd as u8)
            .map(|(index, block)| (index, *block))
            .expect("a zstd block");
        let header = reader.header().clone();
        let mut bad = good.clone();
        // The zstd frame's magic: a decoder would fail on it with a decode error.
        bad[block.offset as usize] ^= 0xff;
        let stored =
            bad[block.offset as usize..(block.offset + u64::from(block.csize)) as usize].to_vec();
        let stored = stored.as_slice();
        let hash_at = (header.block_off + index as u64 * BLOCK_ENTRY + 20) as usize;
        let rewritten = block_hash(stored).to_le_bytes();
        bad[hash_at..hash_at + 4].copy_from_slice(&rewritten);
        for mode in [VerifyMode::Never, VerifyMode::FirstRead, VerifyMode::Always] {
            let reader = PackageReader::from_bytes("t", bad.clone(), mode).unwrap();
            assert_eq!(
                reader.blocks()[index].hash,
                block_hash(stored),
                "xxh3 matches"
            );
            let err = reader.read_level(AssetId(3), 1).unwrap_err();
            assert!(
                matches!(err, IoError::Corrupt { block, .. } if block == index as u32),
                "{mode:?}: {err}"
            );
            // Every read, not the first only.
            assert!(matches!(
                reader.read_level(AssetId(3), 1),
                Err(IoError::Corrupt { .. })
            ));
            let check = reader.verify_all().unwrap();
            assert_eq!(check.bad_blocks, vec![index as u32]);
        }
        // The leaf refuses the stored bytes, before any decoder sees them: the stored read
        // (what the decoder is then given) fails...
        for mode in [VerifyMode::Never, VerifyMode::FirstRead, VerifyMode::Always] {
            let reader = PackageReader::from_bytes("t", bad.clone(), mode).unwrap();
            for _ in 0..3 {
                assert!(matches!(
                    reader.stored_block(index as u32),
                    Err(IoError::Corrupt { .. })
                ));
            }
        }
        // ...where without leaves the same forgery passes the 32-bit check and is handed on to
        // be decoded.
        let plain = older_reader(&bad);
        assert_eq!(&*plain.stored_block(index as u32).unwrap(), stored);
    }

    /// C11: a reader that does not know bit 3, as a build before IO-22 reads, reads every asset
    /// of a package with leaves: every offset it uses is in the header.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_reader_that_ignores_the_leaves_flag_reads_the_package() {
        // Signed, so the older reader's signature check runs over the same message.
        struct Key(ed25519_dalek::SigningKey);
        impl crate::PackageSigner for Key {
            fn public_key(&self) -> [u8; 32] {
                self.0.verifying_key().to_bytes()
            }
            fn sign(&self, message: &[u8]) -> [u8; 64] {
                use ed25519_dalek::Signer;
                self.0.sign(message).to_bytes()
            }
        }
        let key = Key(ed25519_dalek::SigningKey::from_bytes(&[5; 32]));
        let dir = std::env::temp_dir().join(format!("euc_io_leaves_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("leaves.mpak");
        std::fs::write(&path, pack_leaves(sample())).unwrap();
        crate::sign_package(&path, &key).unwrap();
        let good = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let trusted = crate::VerifyingKey::from_bytes(key.public_key()).unwrap();
        let reader = older_reader(&good);
        crate::verify_package_signature(&reader, &trusted).unwrap();
        use crate::PackageSigner;
        assert!(reader.block_leaves().is_none());
        assert_ne!(reader.header().flags & FLAG_BLOCK_LEAVES, 0, "kept as read");
        assert_eq!(reader.read_level(AssetId(1), 0).unwrap(), b"hello");
        assert_eq!(reader.read_level(AssetId(2), 0).unwrap(), b"");
        assert_eq!(reader.read_level(AssetId(3), 0).unwrap(), b"coarse");
        assert_eq!(reader.read_level(AssetId(3), 1).unwrap().len(), 200_000);
        assert!(reader.verify_all().unwrap().ok());
    }

    /// A reader built as a build before IO-22 builds one: bit 3 unknown, so no leaves are
    /// parsed, and the header kept as read.
    fn older_reader(bytes: &[u8]) -> PackageReader {
        let header = PackageHeader::read(&bytes[..HEADER_SIZE as usize]).unwrap();
        let mut masked = header.clone();
        masked.flags &= !FLAG_BLOCK_LEAVES;
        let extents = Extents::check(&masked, bytes.len() as u64, "t").unwrap();
        let at = |off: u64, len: u64| bytes[off as usize..(off + len) as usize].to_vec();
        let mut reader = PackageReader::build(
            "t".into(),
            Source::Memory(bytes.to_vec().into()),
            bytes.len() as u64,
            masked,
            &at(header.toc_off, extents.tables_len),
            &[],
            &at(header.names_off, header.names_len),
            &at(header.dict_off, extents.dicts_len),
            VerifyMode::Always,
        )
        .unwrap();
        // As a build before IO-25 hashed it: the header, then `HEADER_SIZE..data_off` whole.
        let mut signed = header.clone();
        signed.flags |= FLAG_SIGNED;
        signed.signature = Vec::new();
        let mut prefix = signed.to_bytes();
        prefix.extend_from_slice(&bytes[HEADER_SIZE as usize..header.data_off as usize]);
        reader.signed_prefix = Some(ContentHash::of(&prefix).0);
        reader.header = header;
        reader
    }

    #[test]
    fn writer_refuses_bad_assets() {
        let mut writer = PackageWriter::new(0, 0);
        assert!(writer.add(asset(0, "x", vec![vec![1]])).is_err());
        assert!(writer.add(asset(1, "x", Vec::new())).is_err());
        writer.add(asset(1, "x", vec![vec![1]])).unwrap();
        assert!(writer.add(asset(1, "y", vec![vec![1]])).is_err());
        let mut dup = PackageWriter::new(0, 0);
        dup.add(asset(1, "same", vec![vec![1]])).unwrap();
        dup.add(asset(2, "same", vec![vec![2]])).unwrap();
        let bytes = dup.finish().unwrap();
        assert!(
            PackageReader::from_bytes("t", bytes, VerifyMode::Never).is_err(),
            "two assets with one path"
        );
    }

    #[test]
    fn files_open_and_read_on_demand() {
        let dir = std::env::temp_dir().join(format!("euc_io_pkg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("base.mpak");
        let mut writer = PackageWriter::new(1, 0);
        for asset in sample() {
            writer.add(asset).unwrap();
        }
        let summary = writer.write_to(&path).unwrap();
        assert_eq!(summary.assets, 3);
        let reader = PackageReader::open(&path, VerifyMode::FirstRead).unwrap();
        assert_eq!(reader.read_level(AssetId(1), 0).unwrap(), b"hello");
        assert_eq!(reader.read_level(AssetId(3), 1).unwrap().len(), 200_000);
        assert_eq!(
            ContentHash(reader.header().merkle_root),
            summary.merkle_root
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A package with leaves, paths and a dictionary, for the digest sweep (IO-24).
    fn pack_pinned() -> Vec<u8> {
        let mut writer = PackageWriter::new(0x24, 1);
        writer.set_zstd_level(3).unwrap();
        writer.set_block_leaves(true);
        let dict: Vec<u8> = (0..2048u32).map(|n| (n * 7 % 61) as u8).collect();
        writer.set_dictionary("euc.data", dict).unwrap();
        for asset in sample() {
            writer.add(asset).unwrap();
        }
        writer.finish().unwrap()
    }

    fn digest_of(bytes: &[u8]) -> Result<PackageDigest, IoError> {
        PackageReader::from_bytes("t", bytes.to_vec(), VerifyMode::Never)?.digest()
    }

    /// IO-24: a digest is 64 lowercase hex digits, and nothing else reads as one.
    #[test]
    fn a_package_digest_is_64_lowercase_hex_digits() {
        let digest = PackageDigest(std::array::from_fn(|i| (i * 37) as u8));
        let hex = digest.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(hex, digest.to_string());
        assert!(hex.starts_with("00254a6f"), "{hex}");
        assert_eq!(PackageDigest::from_hex(&hex).unwrap(), digest);
        for bad in [
            String::new(),
            hex[..63].to_string(),
            hex[..32].to_string(),
            format!("{hex}0"),
            hex.to_uppercase(),
            format!("{}g", &hex[..63]),
            format!(" {}", &hex[..63]),
        ] {
            assert!(PackageDigest::from_hex(&bad).is_err(), "{bad:?}");
        }
    }

    /// IO-24: every header byte (`build_id` and the reserved bytes 198 and 4095 among them), the
    /// TOC, the level and block tables, a leaf, the path table and a dictionary byte change the
    /// digest, or the package no longer opens. The signature and the signed flag do not.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn every_header_and_table_byte_changes_the_digest() {
        let bytes = pack_pinned();
        let header = PackageHeader::read(&bytes[..HEADER_SIZE as usize]).unwrap();
        assert_ne!(header.dict_count, 0);
        let base = digest_of(&bytes).unwrap();
        let leaves_off = header.block_off + u64::from(header.block_count) * BLOCK_ENTRY;
        let dict_bytes = header.dict_off + u64::from(header.dict_count) * DICT_ENTRY + 10;
        let mut opened_and_changed = 0;
        let mut positions: Vec<(&str, u64)> = vec![
            ("the version", 4),
            ("the asset count", 8),
            ("the toc offset", 20),
            ("the merkle root", 62),
            ("build_id", 158),
            ("build_id's last byte", 173),
            ("the platform", 174),
            ("the range chunk", 194),
            ("reserved byte 198", HEADER_FIELDS_END),
            ("reserved byte 4095", HEADER_SIZE - 1),
            ("the toc", HEADER_SIZE),
            ("a toc entry's type", HEADER_SIZE + 16),
            ("the level table", header.sub_off + 8),
            ("the block table", header.block_off + 20),
            ("a leaf", leaves_off + 33),
            ("the path table", header.names_off + 2),
            ("the dictionary table", header.dict_off + 20),
            ("a dictionary byte", dict_bytes),
        ];
        // Every padding byte before the data counts too.
        positions.push(("the padding before the data", header.data_off - 1));
        for (what, at) in positions {
            let mut changed = bytes.clone();
            changed[at as usize] ^= 1;
            // Else it no longer opens (or no longer has leaves).
            if let Ok(digest) = digest_of(&changed) {
                assert_ne!(digest, base, "{what} (byte {at}) did not change the digest");
                opened_and_changed += 1;
            }
        }
        // The header, a table and the paths change it while the package still opens: a digest
        // without one of them would pass here.
        assert!(opened_and_changed >= 8, "{opened_and_changed}");
        for (what, at) in [
            ("build_id", 158usize),
            ("the path table", header.names_off as usize + 2),
        ] {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            assert!(digest_of(&changed).is_ok(), "{what} still opens");
        }
        // The signature and the signed flag are left out.
        let mut signed = bytes.clone();
        signed[94..158].fill(0x5a);
        assert_eq!(digest_of(&signed).unwrap(), base);
        signed[6] |= FLAG_SIGNED as u8;
        assert_eq!(digest_of(&signed).unwrap(), base);
    }

    /// IO-24: a package without leaves has no digest, and no pin check passes it.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_package_without_leaves_cannot_be_pinned() {
        let plain =
            PackageReader::from_bytes("plain.mpak", pack(sample()), VerifyMode::Never).unwrap();
        let err = plain.digest().unwrap_err().to_string();
        assert!(
            err.contains("plain.mpak has no block hash table, so it cannot be pinned: re-cook it"),
            "{err}"
        );
        let err = plain
            .check_pin(&PackageDigest([0; 32]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("cannot be pinned"), "{err}");
        // Signed before IO-22, without leaves: its signed prefix is taken, but it still has no
        // digest.
        let mut old = pack(sample());
        old[6] |= FLAG_SIGNED as u8;
        old[94..158].fill(0x5a);
        let old = PackageReader::from_bytes("old.mpak", old, VerifyMode::Never).unwrap();
        assert!(old.signed_prefix().is_some());
        let err = old.digest().unwrap_err().to_string();
        assert!(err.contains("old.mpak has no block hash table"), "{err}");
        // Its leaves flag cleared, a package with leaves is refused the same way.
        let mut cleared = pack_pinned();
        cleared[6] &= !(FLAG_BLOCK_LEAVES as u8);
        let err = digest_of(&cleared).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains("cannot be pinned"), "{err}");
    }

    /// IO-24: the pin check passes the pinned package and names both digests and the build
    /// of any other.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn the_pin_check_names_both_digests_and_the_build() {
        let bytes = pack_pinned();
        let reader = PackageReader::from_bytes("c.mpak", bytes.clone(), VerifyMode::Never).unwrap();
        let digest = reader.digest().unwrap();
        reader.check_pin(&digest).unwrap();
        // From a file, the same digest.
        let dir = std::env::temp_dir().join(format!("euc_io_digest_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.mpak");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            PackageReader::open(&path, VerifyMode::Never)
                .unwrap()
                .digest()
                .unwrap(),
            digest
        );
        let tables = bytes[..reader.header().table_len() as usize].to_vec();
        let only = PackageReader::from_tables("c.mpak", bytes.len() as u64, tables).unwrap();
        assert_eq!(only.digest().unwrap(), digest);
        let _ = std::fs::remove_dir_all(&dir);
        let mut other = digest;
        other.0[0] ^= 1;
        let err = reader.check_pin(&other).unwrap_err();
        match &err {
            IoError::WrongPackage {
                package,
                expected,
                found,
                build_id,
            } => {
                assert_eq!(package, "c.mpak");
                assert_eq!(*expected, other.to_hex());
                assert_eq!(*found, digest.to_hex());
                assert_eq!(*build_id, 0x24);
            }
            err => panic!("{err}"),
        }
        let text = err.to_string();
        assert!(
            text.contains(&format!("build `{:032x}`", 0x24)) && text.contains("the page pins"),
            "{text}"
        );
    }
}
