//! Source tiles on disk (TERR-20): a world's authored terrain as files a person keeps in
//! version control, one folder per level-0 cell, named `<x>_<y>`:
//!
//! - `height.r32f.zst`: the float heights.
//! - `weights.layers.zst`: the layer ids and one `u8` weight plane per layer.
//! - `holes.bits`: the hole flags, only for a tile that has them.
//! - `meta.ron`: `(version, cell, resolution, layers, procgen_source, last_stroke_hash,
//!   height_blake3, weights_blake3, holes_blake3)`.
//!
//! The bytes are a function of the tile alone, so two machines that save the same sources write
//! the same files. Little-endian throughout. The two `.zst` files share one layout:
//!
//! | Field | Type |
//! |---|---|
//! | magic `MTSH` (heights) or `MTSW` (weights) | `[u8; 4]` |
//! | version (1) | `u16` |
//! | resolution `n` (129 or 513) | `u16` |
//! | weights only: layer count `c`, then the layer ids | `u16`, `[u16; c]` |
//! | raw length | `u32` |
//! | block count | `u32` |
//! | each block's compressed size | `[u32; count]` |
//! | the blocks | zstd frames of 64 KiB of raw bytes each, the last shorter |
//!
//! The raw bytes of the heights are the `n * n` heights' `f32` bits split into byte planes (every
//! height's lowest byte, then every second byte, and so on), which compress far better than
//! the floats in order; of the weights, the `c` planes of `n * n` bytes one after another. Blocks
//! keep each frame's window within what [`euc_compress`] decodes, and are compressed at level
//! [`SOURCE_ZSTD_LEVEL`].
//!
//! `holes.bits` is the magic `MTSB`, the version, the resolution and the `(n - 1)²` flags as bits,
//! row-major, lowest bit first (both resolutions' flag counts are whole bytes).
//!
//! The reader checks every size before it allocates, refuses trailing bytes, and
//! checks that the meta agrees with the other files and with its folder's name.
//!
//! **Torn saves (TERR-31).** A save renames a cell's files one at a time, the meta last, so the
//! meta holds the BLAKE3 hash (64 lowercase hex digits) of each other file as written:
//! `holes_blake3` is `None` exactly when the cell has no `holes.bits`. The reader compares every
//! file with its hash before it decodes anything and refuses a cell that differs with
//! [`TerrainCookError::TornSource`], so a save that stopped after the heights, the weights or
//! the holes never opens as a mix of two saves. The hashes catch a crash, not a forger: anyone
//! who edits a file can edit its hash.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use euc_compress::{compress_zstd, zstd_frame_content_size, BlockDecoder};
use euc_terrain::TerrainLayerId;
use euc_world::{CellId, GridDesc};
use serde::Deserialize;

use crate::{SourceLayer, SourceSet, SourceTile, TerrainCookError};
use crate::{HERO_TILE_RESOLUTION, TILE_RESOLUTION};

/// The version every source tile file is written with, and the only one read.
pub const SOURCE_FILE_VERSION: u16 = 1;
/// Most layers one tile's weights file holds (8.4 MB of weights for a 513² tile).
pub const MAX_SOURCE_FILE_LAYERS: usize = 32;
/// The zstd level of the source tile files.
pub const SOURCE_ZSTD_LEVEL: u8 = 9;

pub const HEIGHT_FILE: &str = "height.r32f.zst";
pub const WEIGHTS_FILE: &str = "weights.layers.zst";
pub const HOLES_FILE: &str = "holes.bits";
pub const META_FILE: &str = "meta.ron";

const HEIGHT_MAGIC: [u8; 4] = *b"MTSH";
const WEIGHTS_MAGIC: [u8; 4] = *b"MTSW";
const HOLES_MAGIC: [u8; 4] = *b"MTSB";
/// Raw bytes per zstd block: a frame's window then stays within 64 KiB.
const BLOCK: usize = 64 * 1024;
/// The largest `meta.ron` read.
const MAX_META_BYTES: usize = 64 * 1024;
/// The longest procgen source name kept in a meta.
const MAX_PROCGEN_SOURCE: usize = 1024;

/// What a tile's `meta.ron` says besides its cell, resolution and layers.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SourceMeta {
    /// The procedural source the tile was first made from, if any: a name the project's tools
    /// understand. Kept as it is through open and save.
    pub procgen_source: Option<String>,
    /// The BLAKE3 hash, 64 lowercase hex digits, of the `MTED` edit log of the history the
    /// tile was last saved with ([`TerrainDocument::stroke_hash`](crate::TerrainDocument::stroke_hash)).
    pub last_stroke_hash: Option<String>,
}

/// One tile's four files as bytes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SourceTileFiles {
    pub height: Vec<u8>,
    pub weights: Vec<u8>,
    /// `None` for a tile with no hole flags (its `holes` is empty).
    pub holes: Option<Vec<u8>>,
    pub meta: String,
}

/// What a save wrote.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SaveReport {
    /// The cells at least one of whose files was written, ascending.
    pub written: Vec<CellId>,
    /// The cells whose files already held these bytes.
    pub unchanged: usize,
}

fn bad(file: &str, reason: impl Into<String>) -> TerrainCookError {
    TerrainCookError::SourceFile {
        path: file.to_string(),
        reason: reason.into(),
    }
}

/// The folder a cell's files are in: `<x>_<y>`.
pub fn source_cell_dir(cell: CellId) -> String {
    format!("{}_{}", cell.x(), cell.y())
}

/// The level-0, slab-0 cell a folder name names, if it is one.
fn parse_cell_dir(name: &str) -> Option<CellId> {
    let (x, y) = name.split_once('_')?;
    let digits = |s: &str| !s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(x)
        || !digits(y)
        || (x.len() > 1 && x.starts_with('0'))
        || (y.len() > 1 && y.starts_with('0'))
    {
        return None;
    }
    CellId::new(0, x.parse().ok()?, y.parse().ok()?, 0)
}

fn check_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Writes `tile` and `meta` as files. Refuses a tile with more than [`MAX_SOURCE_FILE_LAYERS`]
/// layers, a procgen source longer than 1,024 bytes or with a control character, and a stroke
/// hash that is not 64 lowercase hex digits. The tile itself is checked by [`SourceSet::new`].
pub fn encode_source_tile(
    tile: &SourceTile,
    meta: &SourceMeta,
) -> Result<SourceTileFiles, TerrainCookError> {
    let n = usize::from(tile.resolution);
    if tile.layers.len() > MAX_SOURCE_FILE_LAYERS {
        return Err(bad(
            WEIGHTS_FILE,
            format!(
                "{} layers, more than {MAX_SOURCE_FILE_LAYERS}",
                tile.layers.len()
            ),
        ));
    }
    if meta
        .procgen_source
        .as_deref()
        .is_some_and(|s| s.len() > MAX_PROCGEN_SOURCE || s.chars().any(char::is_control))
    {
        return Err(bad(
            META_FILE,
            "the procgen source is too long or has a control character",
        ));
    }
    if meta
        .last_stroke_hash
        .as_deref()
        .is_some_and(|h| !check_hash(h))
    {
        return Err(bad(
            META_FILE,
            "the stroke hash is not 64 lowercase hex digits",
        ));
    }
    if tile.heights.len() != n * n
        || tile.layers.iter().any(|l| l.weights.len() != n * n)
        || (!tile.holes.is_empty() && tile.holes.len() != (n - 1) * (n - 1))
    {
        return Err(bad(
            HEIGHT_FILE,
            "the tile's planes do not match its resolution",
        ));
    }

    let mut raw = vec![0u8; n * n * 4];
    for (i, h) in tile.heights.iter().enumerate() {
        for (b, byte) in h.to_bits().to_le_bytes().into_iter().enumerate() {
            raw[b * n * n + i] = byte;
        }
    }
    let mut height = header(HEIGHT_MAGIC, tile.resolution);
    blocks(HEIGHT_FILE, &raw, &mut height)?;

    let mut weights = header(WEIGHTS_MAGIC, tile.resolution);
    weights.extend_from_slice(&(tile.layers.len() as u16).to_le_bytes());
    for layer in &tile.layers {
        weights.extend_from_slice(&layer.id.0.to_le_bytes());
    }
    let raw: Vec<u8> = tile
        .layers
        .iter()
        .flat_map(|l| l.weights.iter().copied())
        .collect();
    blocks(WEIGHTS_FILE, &raw, &mut weights)?;

    let holes = (!tile.holes.is_empty()).then(|| {
        let mut out = header(HOLES_MAGIC, tile.resolution);
        let mut bits = vec![0u8; tile.holes.len().div_ceil(8)];
        for (i, _) in tile.holes.iter().enumerate().filter(|(_, cut)| **cut) {
            bits[i / 8] |= 1 << (i % 8);
        }
        out.extend_from_slice(&bits);
        out
    });

    let layers: Vec<String> = tile.layers.iter().map(|l| l.id.0.to_string()).collect();
    let text = |value: &Option<String>| match value {
        // Escaped as RON escapes a string.
        Some(s) => format!("Some({})", ron::to_string(s).unwrap_or_default()),
        None => "None".to_string(),
    };
    let holes_hash = holes.as_deref().map(file_hash);
    let meta = format!(
        "(\n    version: {SOURCE_FILE_VERSION},\n    cell: (x: {}, y: {}),\n    resolution: {},\n    layers: [{}],\n    procgen_source: {},\n    last_stroke_hash: {},\n    height_blake3: \"{}\",\n    weights_blake3: \"{}\",\n    holes_blake3: {},\n)\n",
        tile.cell.x(),
        tile.cell.y(),
        tile.resolution,
        layers.join(", "),
        text(&meta.procgen_source),
        text(&meta.last_stroke_hash),
        file_hash(&height),
        file_hash(&weights),
        text(&holes_hash),
    );
    Ok(SourceTileFiles {
        height,
        weights,
        holes,
        meta,
    })
}

/// The BLAKE3 hash of a file's bytes as 64 lowercase hex digits, as the meta holds it.
fn file_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn header(magic: [u8; 4], resolution: u16) -> Vec<u8> {
    let mut out = magic.to_vec();
    out.extend_from_slice(&SOURCE_FILE_VERSION.to_le_bytes());
    out.extend_from_slice(&resolution.to_le_bytes());
    out
}

/// Appends the raw length, the block table and the blocks of `raw`.
fn blocks(file: &str, raw: &[u8], out: &mut Vec<u8>) -> Result<(), TerrainCookError> {
    let mut frames = Vec::new();
    for chunk in raw.chunks(BLOCK) {
        let mut frame = Vec::new();
        compress_zstd(chunk, SOURCE_ZSTD_LEVEL, None, &mut frame)
            .map_err(|err| bad(file, format!("zstd: {err}")))?;
        frames.push(frame);
    }
    out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    out.extend_from_slice(&(frames.len() as u32).to_le_bytes());
    for frame in &frames {
        out.extend_from_slice(&(frame.len() as u32).to_le_bytes());
    }
    for frame in frames {
        out.extend_from_slice(&frame);
    }
    Ok(())
}

/// A cursor over a file's bytes that names the file in its errors.
struct Reader<'a> {
    file: &'static str,
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], TerrainCookError> {
        if self.bytes.len() < len {
            return Err(bad(self.file, "the file ends early"));
        }
        let (head, rest) = self.bytes.split_at(len);
        self.bytes = rest;
        Ok(head)
    }

    fn u16(&mut self) -> Result<u16, TerrainCookError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, TerrainCookError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The magic, version and resolution.
    fn header(&mut self, magic: [u8; 4]) -> Result<u16, TerrainCookError> {
        if self.take(4)? != magic {
            return Err(bad(self.file, "not this kind of source tile file"));
        }
        let version = self.u16()?;
        if version != SOURCE_FILE_VERSION {
            return Err(bad(
                self.file,
                format!("version {version}, not {SOURCE_FILE_VERSION}"),
            ));
        }
        let resolution = self.u16()?;
        if resolution != TILE_RESOLUTION && resolution != HERO_TILE_RESOLUTION {
            return Err(bad(self.file, "resolution is not 129 or 513"));
        }
        Ok(resolution)
    }

    /// The raw bytes, which must be `expected` long, from the block table and blocks that end
    /// the file.
    fn blocks(&mut self, expected: usize) -> Result<Vec<u8>, TerrainCookError> {
        let file = self.file;
        if self.u32()? as usize != expected {
            return Err(bad(file, "the raw length does not match the tile"));
        }
        let count = self.u32()? as usize;
        if count != expected.div_ceil(BLOCK) {
            return Err(bad(file, "the block count does not match the raw length"));
        }
        let mut sizes = Vec::with_capacity(count);
        for _ in 0..count {
            sizes.push(self.u32()? as usize);
        }
        if sizes.iter().try_fold(0usize, |sum, s| sum.checked_add(*s)) != Some(self.bytes.len()) {
            return Err(bad(
                file,
                "the blocks do not fill the rest of the file exactly",
            ));
        }
        let mut decoder = BlockDecoder::new().map_err(|err| bad(file, format!("zstd: {err}")))?;
        let mut raw = vec![0u8; expected];
        for (chunk, size) in raw.chunks_mut(BLOCK).zip(sizes) {
            let frame = self.take(size)?;
            match zstd_frame_content_size(frame) {
                Ok(content) if content == chunk.len() as u64 => {}
                Ok(_) => return Err(bad(file, "a block's size is not what its place needs")),
                Err(err) => return Err(bad(file, format!("a block is not a zstd frame: {err}"))),
            }
            decoder
                .decompress_zstd(frame, chunk, None)
                .map_err(|err| bad(file, format!("a block does not decode: {err}")))?;
        }
        Ok(raw)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetaCell {
    x: u32,
    y: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetaFile {
    version: u16,
    cell: MetaCell,
    resolution: u16,
    layers: Vec<u16>,
    procgen_source: Option<String>,
    last_stroke_hash: Option<String>,
    height_blake3: String,
    weights_blake3: String,
    holes_blake3: Option<String>,
}

/// Reads a tile's files. The tile is not checked against a grid; [`SourceSet::new`] does that.
/// Files that do not match the hashes in the meta are refused with
/// [`TerrainCookError::TornSource`] (naming the meta's cell and [`META_FILE`]) before anything
/// is decoded.
pub fn decode_source_tile(
    files: &SourceTileFiles,
) -> Result<(SourceTile, SourceMeta), TerrainCookError> {
    if files.meta.len() > MAX_META_BYTES {
        return Err(bad(META_FILE, "the file is larger than 64 KiB"));
    }
    let meta: MetaFile =
        ron::from_str(&files.meta).map_err(|err| bad(META_FILE, err.to_string()))?;
    if meta.version != SOURCE_FILE_VERSION {
        return Err(bad(
            META_FILE,
            format!("version {}, not {SOURCE_FILE_VERSION}", meta.version),
        ));
    }
    let cell = CellId::new(0, meta.cell.x, meta.cell.y, 0)
        .ok_or_else(|| bad(META_FILE, "the cell is not one a grid can hold"))?;
    if meta.layers.len() > MAX_SOURCE_FILE_LAYERS {
        return Err(bad(META_FILE, "more layers than a weights file holds"));
    }
    if meta
        .procgen_source
        .as_deref()
        .is_some_and(|s| s.len() > MAX_PROCGEN_SOURCE || s.chars().any(char::is_control))
    {
        return Err(bad(
            META_FILE,
            "the procgen source is too long or has a control character",
        ));
    }
    if meta
        .last_stroke_hash
        .as_deref()
        .is_some_and(|h| !check_hash(h))
    {
        return Err(bad(
            META_FILE,
            "the stroke hash is not 64 lowercase hex digits",
        ));
    }
    if !check_hash(&meta.height_blake3)
        || !check_hash(&meta.weights_blake3)
        || meta.holes_blake3.as_deref().is_some_and(|h| !check_hash(h))
    {
        return Err(bad(META_FILE, "a file hash is not 64 lowercase hex digits"));
    }
    // Every file against its hash, in the order a save writes them, before any is decoded.
    let mut torn = Vec::new();
    if file_hash(&files.height) != meta.height_blake3 {
        torn.push(HEIGHT_FILE);
    }
    if file_hash(&files.weights) != meta.weights_blake3 {
        torn.push(WEIGHTS_FILE);
    }
    if files.holes.as_deref().map(file_hash) != meta.holes_blake3 {
        torn.push(HOLES_FILE);
    }
    if !torn.is_empty() {
        return Err(TerrainCookError::TornSource {
            cell,
            path: META_FILE.to_string(),
            files: torn,
        });
    }

    let mut r = Reader {
        file: HEIGHT_FILE,
        bytes: &files.height,
    };
    let resolution = r.header(HEIGHT_MAGIC)?;
    if resolution != meta.resolution {
        return Err(bad(META_FILE, "the resolution does not match the heights"));
    }
    let n = usize::from(resolution);
    let raw = r.blocks(n * n * 4)?;
    let heights: Vec<f32> = (0..n * n)
        .map(|i| {
            f32::from_bits(u32::from_le_bytes(std::array::from_fn(|b| {
                raw[b * n * n + i]
            })))
        })
        .collect();

    let mut r = Reader {
        file: WEIGHTS_FILE,
        bytes: &files.weights,
    };
    if r.header(WEIGHTS_MAGIC)? != resolution {
        return Err(bad(
            WEIGHTS_FILE,
            "the resolution does not match the heights",
        ));
    }
    let count = usize::from(r.u16()?);
    if count > MAX_SOURCE_FILE_LAYERS {
        return Err(bad(
            WEIGHTS_FILE,
            format!("{count} layers, more than {MAX_SOURCE_FILE_LAYERS}"),
        ));
    }
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        ids.push(r.u16()?);
    }
    if ids != meta.layers {
        return Err(bad(META_FILE, "the layers do not match the weights file"));
    }
    let raw = r.blocks(count * n * n)?;
    let layers = ids
        .iter()
        .zip(raw.chunks_exact(n * n))
        .map(|(id, weights)| SourceLayer {
            id: TerrainLayerId(*id),
            weights: weights.to_vec(),
        })
        .collect();

    let holes = match &files.holes {
        None => Vec::new(),
        Some(bytes) => {
            let mut r = Reader {
                file: HOLES_FILE,
                bytes,
            };
            if r.header(HOLES_MAGIC)? != resolution {
                return Err(bad(HOLES_FILE, "the resolution does not match the heights"));
            }
            let flags = (n - 1) * (n - 1);
            let bits = r.take(flags.div_ceil(8))?;
            if !r.bytes.is_empty() {
                return Err(bad(HOLES_FILE, "bytes after the flags"));
            }
            (0..flags)
                .map(|i| bits[i / 8] & (1 << (i % 8)) != 0)
                .collect()
        }
    };

    Ok((
        SourceTile {
            cell,
            resolution,
            heights,
            layers,
            holes,
        },
        SourceMeta {
            procgen_source: meta.procgen_source,
            last_stroke_hash: meta.last_stroke_hash,
        },
    ))
}

fn io(path: &Path, err: std::io::Error) -> TerrainCookError {
    bad_path(path, err.to_string())
}

fn bad_path(path: &Path, reason: impl Into<String>) -> TerrainCookError {
    TerrainCookError::SourceFile {
        path: path.display().to_string(),
        reason: reason.into(),
    }
}

/// Reads a file, refusing one larger than `limit` before reading it.
fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, TerrainCookError> {
    let len = std::fs::metadata(path).map_err(|err| io(path, err))?.len();
    if len > limit {
        return Err(bad_path(
            path,
            format!("{len} bytes, more than a tile's file can be"),
        ));
    }
    std::fs::read(path).map_err(|err| io(path, err))
}

/// The most bytes a `.zst` file of `raw` bytes can take: its blocks stored with zstd's
/// overhead, a generous bound.
fn zst_limit(raw: usize) -> u64 {
    (64 + MAX_SOURCE_FILE_LAYERS * 2 + raw + raw / 64 + raw.div_ceil(BLOCK) * 1024) as u64
}

/// Reads every cell's files under `dir`. Files and entries whose names start with a dot are
/// skipped; any other folder must be named for a level-0 cell (`<x>_<y>`) and hold that cell's
/// files. The tiles are checked against `grid` by [`SourceSet::new`]. Gives each cell's meta.
pub fn read_source_dir(
    dir: &Path,
    grid: GridDesc,
) -> Result<(SourceSet, BTreeMap<CellId, SourceMeta>), TerrainCookError> {
    let cells = list_source_cells(dir)?;
    let mut tiles = Vec::with_capacity(cells.len());
    let mut metas = BTreeMap::new();
    for (cell, path) in cells {
        let (tile, meta) = read_source_cell(cell, &path)?;
        metas.insert(cell, meta);
        tiles.push(tile);
    }
    Ok((SourceSet::new(grid, tiles)?, metas))
}

/// The cell folders under `dir`, ascending by name: entries whose names start with a dot and
/// plain files are skipped, and any other folder must be named for a level-0 cell.
pub(crate) fn list_source_cells(dir: &Path) -> Result<Vec<(CellId, PathBuf)>, TerrainCookError> {
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|err| io(dir, err))? {
        let entry = entry.map_err(|err| io(dir, err))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if entry
            .file_type()
            .map_err(|err| io(&entry.path(), err))?
            .is_dir()
        {
            entries.push((name, entry.path()));
        }
    }
    entries.sort();
    entries
        .into_iter()
        .map(|(name, path)| {
            let cell = parse_cell_dir(&name).ok_or_else(|| {
                bad_path(&path, "a folder that is not named for a cell (<x>_<y>)")
            })?;
            Ok((cell, path))
        })
        .collect()
}

/// Reads and decodes the files of `cell` in its folder `path`, checking the files name the
/// cell of their folder.
pub(crate) fn read_source_cell(
    cell: CellId,
    path: &Path,
) -> Result<(SourceTile, SourceMeta), TerrainCookError> {
    let hero = usize::from(HERO_TILE_RESOLUTION);
    let holes_path = path.join(HOLES_FILE);
    let files = SourceTileFiles {
        height: read_limited(&path.join(HEIGHT_FILE), zst_limit(hero * hero * 4))?,
        weights: read_limited(
            &path.join(WEIGHTS_FILE),
            zst_limit(hero * hero * MAX_SOURCE_FILE_LAYERS),
        )?,
        holes: if holes_path.exists() {
            Some(read_limited(&holes_path, (16 + hero * hero / 8) as u64)?)
        } else {
            None
        },
        meta: {
            let meta_path = path.join(META_FILE);
            let bytes = read_limited(&meta_path, MAX_META_BYTES as u64)?;
            String::from_utf8(bytes).map_err(|_| bad_path(&meta_path, "not UTF-8"))?
        },
    };
    let (tile, meta) = decode_source_tile(&files).map_err(|err| match err {
        TerrainCookError::SourceFile { path: file, reason } => bad_path(&path.join(file), reason),
        // The folder names the cell; a meta copied in from another folder still names this one.
        TerrainCookError::TornSource { files, .. } => TerrainCookError::TornSource {
            cell,
            path: path.join(META_FILE).display().to_string(),
            files,
        },
        other => other,
    })?;
    if tile.cell != cell {
        return Err(bad_path(
            &path.join(META_FILE),
            "the cell does not match its folder",
        ));
    }
    Ok((tile, meta))
}

/// Writes every tile of `sources` under `dir`, each with its cell's meta (or none), creating
/// folders as needed. A file whose bytes are already these is left alone; any other is written
/// to a temporary file beside it and renamed over it. A cell with no holes loses a stale
/// `holes.bits`. Nothing else under `dir` is touched.
///
/// The meta is always written last: it holds the other files' hashes, so a save that stops
/// part way leaves a cell the reader refuses as torn (TERR-31), never one that opens mixed.
///
/// `dir` itself is trusted as a root: each cell's files are checked against it, but `dir` is
/// not checked against a content folder. A caller saving under a game's content calls
/// [`write_source_dir_in_content`] instead (TERR-28).
pub fn write_source_dir(
    dir: &Path,
    sources: &SourceSet,
    meta: &BTreeMap<CellId, SourceMeta>,
) -> Result<SaveReport, TerrainCookError> {
    let none = SourceMeta::default();
    let mut report = SaveReport::default();
    // `dir` is the folder the caller names, so it is made first: the checks below resolve
    // every cell folder against it.
    std::fs::create_dir_all(dir).map_err(|err| io(dir, err))?;
    for cell in sources.cells() {
        let Some(tile) = sources.tile(cell) else {
            continue;
        };
        let files = encode_source_tile(tile, meta.get(&cell).unwrap_or(&none))?;
        let folder = dir.join(source_cell_dir(cell));
        // Every file this cell writes or removes stays inside `dir` (ADB-10, #751 review S1):
        // checked before the folder is made, so a cell folder that is a link out of `dir` is
        // refused, not written through.
        for name in [HEIGHT_FILE, WEIGHTS_FILE, HOLES_FILE, META_FILE] {
            inside(dir, &folder.join(name))?;
        }
        std::fs::create_dir_all(&folder).map_err(|err| io(&folder, err))?;
        let mut changed = false;
        changed |= write_if_changed(dir, &folder.join(HEIGHT_FILE), &files.height)?;
        changed |= write_if_changed(dir, &folder.join(WEIGHTS_FILE), &files.weights)?;
        let holes = folder.join(HOLES_FILE);
        match &files.holes {
            Some(bytes) => changed |= write_if_changed(dir, &holes, bytes)?,
            None if holes.exists() => {
                std::fs::remove_file(&holes).map_err(|err| io(&holes, err))?;
                changed = true;
            }
            None => {}
        }
        changed |= write_if_changed(dir, &folder.join(META_FILE), files.meta.as_bytes())?;
        if changed {
            report.written.push(cell);
        } else {
            report.unchanged += 1;
        }
    }
    Ok(report)
}

/// [`write_source_dir`] for a `dir` under the game's content folder `content_root`: `dir` is
/// checked with [`euc_asset_db::content_write_target`] before anything is written, so a `dir`
/// whose parent links out of the content folder, that is itself a link, or that leads out
/// through `..` is refused with nothing written (TERR-28). `dir` is as callers join it, under
/// `content_root`. Every production save under a game's content goes through here.
pub fn write_source_dir_in_content(
    content_root: &Path,
    dir: &Path,
    sources: &SourceSet,
    meta: &BTreeMap<CellId, SourceMeta>,
) -> Result<SaveReport, TerrainCookError> {
    check_content_dir(content_root, dir)?;
    write_source_dir(dir, sources, meta)
}

/// Refuses a source folder `dir` that does not stay inside the content folder `content_root`.
pub(crate) fn check_content_dir(content_root: &Path, dir: &Path) -> Result<(), TerrainCookError> {
    euc_asset_db::content_write_target(content_root, dir)
        .map_err(|err| bad_path(dir, err.to_string()))
}

/// Writes `bytes` to `path` through a temporary file and a rename, unless `path` holds them.
/// Refuses `path` unless it stays inside `dir`: no link to a folder outside on the way and no
/// link at the file itself ([`euc_asset_db::content_write_target`]).
fn inside(dir: &Path, path: &Path) -> Result<(), TerrainCookError> {
    euc_asset_db::content_write_target(dir, path).map_err(|err| bad_path(path, err.to_string()))
}

/// Writes `bytes` at `path` in `dir` unless the file already holds them, through
/// [`euc_asset_db::write_atomic`]: a new temporary file with an unpredictable name, never one a
/// link was planted at, then a rename (IO-15, ADB-10).
fn write_if_changed(dir: &Path, path: &Path, bytes: &[u8]) -> Result<bool, TerrainCookError> {
    inside(dir, path)?;
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(false);
    }
    euc_asset_db::write_atomic(path, bytes).map_err(|err| bad_path(path, err.to_string()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_folders_are_named_and_parsed() {
        let cell = CellId::new(0, 3, 12, 0).unwrap();
        assert_eq!(source_cell_dir(cell), "3_12");
        assert_eq!(parse_cell_dir("3_12"), Some(cell));
        for bad in [
            "",
            "3",
            "3_",
            "_3",
            "03_1",
            "3_-1",
            "a_b",
            "3_1_2",
            "99999999999_0",
        ] {
            assert_eq!(parse_cell_dir(bad), None, "{bad}");
        }
        assert!(check_hash(&"0a".repeat(32)));
        assert!(!check_hash(&"0A".repeat(32)));
        assert!(!check_hash("0a"));
    }
}
