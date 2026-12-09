//! A replicated field's regions (VOX-08b): one region's chunk edits as bytes (`MVCE`), the
//! catch-up a client that a region just became relevant to loads, and the region's base hash,
//! which catches a server and a client whose base fields differ.
//!
//! A region is a rectangle of whole chunks ([`ChunkRegion`]). `MVCE` holds the edited chunks of
//! one region, each as its [`ChunkEdits`]:
//!
//! ```text
//! "MVCE"  u16 version (1)  u32 chunk_size  u16 chunk count
//! per chunk, in ChunkCoord order (row, then column):
//!   u16 cx  u16 cy
//!   u32 column count, per column: u16 index  i32 height (-1 a hole)
//!   u32 texel count,  per texel:  u16 index  u8 r  u8 g  u8 b  u8 a
//! ```
//!
//! All little-endian. Indices are a pixel's in its chunk, row by row at the chunk's own width,
//! strictly ascending. Only edited chunks are listed, so every entry holds a column or a texel;
//! a region chunk with no entry is at its base. A region's chunks are at most 256 pixels a side
//! ([`MAX_REGION_CHUNK_SIZE`], `voxel.chunk_size`'s own range), so an index fits in a `u16`.
//!
//! [`decode_chunk_edits`] reads bytes from the network and never panics. It is given the region
//! it expects, and it accepts exactly what [`encode_chunk_edits`] writes for that region, so an
//! accepted input re-encodes to the same bytes. It reserves no more than its input holds: every
//! count is checked against the bytes left, at its smallest entry, before anything is reserved
//! (TERR-30's guard), and against the chunk's or the region's own size.

use crate::chunk::{ChunkCoord, ChunkEdits, VoxelChunks};
use crate::edit::EditReceipt;
use crate::{HeightField, PixelImage, VoxelError};

/// The magic at the start of a region's encoded chunk edits.
pub const CHUNK_EDITS_MAGIC: [u8; 4] = *b"MVCE";
/// The version of the chunk-edits encoding this build writes and reads. The net crate's wire
/// module asserts it beside its pinned schema hash (the ruling's V7), so a change here is seen.
pub const CHUNK_EDITS_VERSION: u16 = 1;
/// The largest chunk side a region encodes: a chunk's pixel index is a `u16`, and
/// `voxel.chunk_size` runs from 8 to 256.
pub const MAX_REGION_CHUNK_SIZE: u32 = 256;

/// The header: magic, version, chunk size, chunk count.
const HEADER_BYTES: usize = 4 + 2 + 4 + 2;
/// The fewest bytes a region's chunk edits take: the header of a region with no edited chunk.
pub const CHUNK_EDITS_MIN_BYTES: usize = HEADER_BYTES;
/// A chunk's entry before its columns and texels: its coordinate and both counts.
const ENTRY_BYTES: usize = 2 + 2 + 4 + 4;
/// One column: an index and a height.
const COLUMN_BYTES: usize = 2 + 4;
/// One texel: an index and its RGBA.
const TEXEL_BYTES: usize = 2 + 4;
/// The fewest bytes an entry takes: every entry holds a column or a texel.
const MIN_ENTRY_BYTES: usize = ENTRY_BYTES + COLUMN_BYTES;

/// One region of a chunked field: a rectangle of whole chunks, which a replicated field's
/// regions tile, and what its chunk edits are checked against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkRegion {
    field: [u32; 2],
    chunk_size: u32,
    rect: [u32; 4],
    texels: bool,
    /// The region's chunks: first column and row, then the ends (exclusive).
    chunks: [u32; 4],
}

impl ChunkRegion {
    /// The region `rect` (x, y, width, height, in pixels) of a `field` (width, height) cut into
    /// `chunk_size`-pixel chunks, whose chunks hold texels when `texels` is true. Refuses a
    /// chunk size of 0 or past [`MAX_REGION_CHUNK_SIZE`], a field or a rect of no area, a rect
    /// past the field, a rect that cuts a chunk (its start on a chunk corner, its end on one or
    /// on the field's edge), and a region of more chunks, or chunk coordinates, than a `u16`
    /// holds.
    pub fn new(
        field: [u32; 2],
        chunk_size: u32,
        rect: [u32; 4],
        texels: bool,
    ) -> Result<Self, VoxelError> {
        let refuse = |why: String| Err(VoxelError::Params(format!("region {rect:?}: {why}")));
        if chunk_size == 0 || chunk_size > MAX_REGION_CHUNK_SIZE {
            return refuse(format!(
                "a region's chunks are 1 to {MAX_REGION_CHUNK_SIZE} pixels a side, not {chunk_size}"
            ));
        }
        let [fw, fh] = field.map(u64::from);
        let [x, y, w, h] = rect.map(u64::from);
        if fw == 0 || fh == 0 || w == 0 || h == 0 {
            return refuse(format!("a field {field:?} and a region need an area"));
        }
        if x + w > fw || y + h > fh {
            return refuse(format!("past the {}x{} field", field[0], field[1]));
        }
        let size = u64::from(chunk_size);
        let on_corner = |start: u64, end: u64, edge: u64| {
            start.is_multiple_of(size) && (end.is_multiple_of(size) || end == edge)
        };
        if !on_corner(x, x + w, fw) || !on_corner(y, y + h, fh) {
            return refuse(format!("cuts a chunk of {chunk_size} pixels"));
        }
        let chunks = [
            x / size,
            y / size,
            (x + w).div_ceil(size),
            (y + h).div_ceil(size),
        ];
        let count = (chunks[2] - chunks[0]) * (chunks[3] - chunks[1]);
        if count > u64::from(u16::MAX)
            || chunks[2] > u64::from(u16::MAX) + 1
            || chunks[3] > u64::from(u16::MAX) + 1
        {
            return refuse(format!("{count} chunks, past what a u16 holds"));
        }
        Ok(Self {
            field,
            chunk_size,
            rect,
            texels,
            // Each is at most a u32 pixel coordinate over a chunk size of 1 or more.
            chunks: chunks.map(|v| v as u32),
        })
    }

    /// The field's width and height.
    pub fn field(&self) -> [u32; 2] {
        self.field
    }

    /// Pixels a side per chunk.
    pub fn chunk_size(&self) -> u32 {
        self.chunk_size
    }

    /// The region's pixels (x, y, width, height).
    pub fn rect(&self) -> [u32; 4] {
        self.rect
    }

    /// Whether the field's chunks hold texels, which a region's edits may then paint.
    pub fn holds_texels(&self) -> bool {
        self.texels
    }

    /// How many chunks the region holds.
    pub fn chunk_count(&self) -> usize {
        let [x0, y0, x1, y1] = self.chunks;
        (x1 - x0) as usize * (y1 - y0) as usize
    }

    /// Whether `chunk` is one of the region's.
    pub fn contains(&self, chunk: ChunkCoord) -> bool {
        let [x0, y0, x1, y1] = self.chunks;
        (x0..x1).contains(&chunk.x) && (y0..y1).contains(&chunk.y)
    }

    /// The region's chunks in `ChunkCoord` order: row by row, then by column.
    pub fn chunks(&self) -> impl Iterator<Item = ChunkCoord> + '_ {
        let [x0, y0, x1, y1] = self.chunks;
        (y0..y1).flat_map(move |y| (x0..x1).map(move |x| ChunkCoord { y, x }))
    }

    /// The pixels of one of the region's chunks, which is narrower on the field's east or south
    /// edge; `None` for a chunk outside the region.
    pub fn chunk_area(&self, chunk: ChunkCoord) -> Option<u32> {
        if !self.contains(chunk) {
            return None;
        }
        let side = |at: u32, edge: u32| {
            let start = u64::from(at) * u64::from(self.chunk_size);
            (u64::from(edge) - start).min(u64::from(self.chunk_size)) as u32
        };
        Some(side(chunk.x, self.field[0]) * side(chunk.y, self.field[1]))
    }

    /// The most bytes the region's chunk edits encode to: every pixel of every chunk edited,
    /// and every texel too when the chunks hold texels. A catch-up's page count is bounded by it.
    pub fn max_encoded_len(&self) -> usize {
        let per_pixel = COLUMN_BYTES + if self.texels { TEXEL_BYTES } else { 0 };
        let pixels = u64::from(self.rect[2]) * u64::from(self.rect[3]);
        let total = HEADER_BYTES as u64
            + self.chunk_count() as u64 * ENTRY_BYTES as u64
            + pixels * per_pixel as u64;
        usize::try_from(total).unwrap_or(usize::MAX)
    }

    /// Checks one entry against the region, after `before` (the entry before it, if any):
    /// the rules [`encode_chunk_edits`] and [`decode_chunk_edits`] share. Gives the entry's
    /// chunk.
    fn check(
        &self,
        before: Option<ChunkCoord>,
        edits: &ChunkEdits,
    ) -> Result<ChunkCoord, VoxelError> {
        let [cx, cy] = edits.chunk;
        let chunk = u32::try_from(cx)
            .ok()
            .zip(u32::try_from(cy).ok())
            .map(|(x, y)| ChunkCoord { y, x })
            .filter(|&c| self.contains(c))
            .ok_or_else(|| {
                bad(format!(
                    "chunk {:?} is not one of the region's",
                    edits.chunk
                ))
            })?;
        if before.is_some_and(|b| chunk <= b) {
            return Err(bad(format!(
                "chunk {:?} repeats or is out of order",
                edits.chunk
            )));
        }
        if edits.is_empty() {
            return Err(bad(format!(
                "chunk {:?} is listed with no edit (an unedited chunk is left out)",
                edits.chunk
            )));
        }
        if i64::from(edits.chunk_size) != i64::from(self.chunk_size) {
            return Err(bad(format!(
                "chunk {:?} was taken at chunk size {}; the region's is {}",
                edits.chunk, edits.chunk_size, self.chunk_size
            )));
        }
        let area = i64::from(self.chunk_area(chunk).unwrap_or(0));
        let mut last = -1i64;
        for &[index, height] in &edits.columns {
            let index = i64::from(index);
            if index <= last || index >= area || !(-1..=i32::from(u16::MAX)).contains(&height) {
                return Err(bad(format!(
                    "chunk {:?}: column [{index}, {height}] is out of order or range (area {area})",
                    edits.chunk
                )));
            }
            last = index;
        }
        if !edits.texels.is_empty() && !self.texels {
            return Err(bad(format!(
                "chunk {:?} paints texels; the field holds none",
                edits.chunk
            )));
        }
        let mut last = -1i64;
        for &[index, r, g, b, a] in &edits.texels {
            let index = i64::from(index);
            if index <= last || index >= area || [r, g, b, a].iter().any(|c| !(0..=255).contains(c))
            {
                return Err(bad(format!(
                    "chunk {:?}: texel [{index}, {r}, {g}, {b}, {a}] is out of order or range (area {area})",
                    edits.chunk
                )));
            }
            last = index;
        }
        Ok(chunk)
    }
}

/// One region's chunk edits as `MVCE` bytes (the layout is in the module's docs). `edits` are
/// the region's edited chunks in `ChunkCoord` order, as [`VoxelChunks::region_edits`] gives
/// them. Refuses, writing nothing, an entry for a chunk outside the region, entries that repeat
/// or are out of order, an entry with no edit, one taken at another chunk size, an index out of
/// order or at or past its chunk's area, a height outside -1 to 65,535, a channel outside 0 to
/// 255, and texels when the region's chunks hold none: exactly what [`decode_chunk_edits`]
/// refuses, so the bytes have one decoding and the entries one encoding.
pub fn encode_chunk_edits(
    region: &ChunkRegion,
    edits: &[ChunkEdits],
) -> Result<Vec<u8>, VoxelError> {
    let mut before = None;
    let mut len = HEADER_BYTES;
    for e in edits {
        before = Some(region.check(before, e)?);
        len += ENTRY_BYTES + e.columns.len() * COLUMN_BYTES + e.texels.len() * TEXEL_BYTES;
    }
    let mut out = Vec::with_capacity(len);
    out.extend(CHUNK_EDITS_MAGIC);
    out.extend(CHUNK_EDITS_VERSION.to_le_bytes());
    out.extend(region.chunk_size.to_le_bytes());
    // The checks above hold every entry to a distinct chunk of the region, at most u16::MAX.
    out.extend((edits.len() as u16).to_le_bytes());
    for e in edits {
        // In the region, so each coordinate fits in a u16; each index is below an area of at
        // most 65,536, each height in -1 to 65,535 and each channel in 0 to 255.
        out.extend((e.chunk[0] as u16).to_le_bytes());
        out.extend((e.chunk[1] as u16).to_le_bytes());
        out.extend((e.columns.len() as u32).to_le_bytes());
        for &[index, height] in &e.columns {
            out.extend((index as u16).to_le_bytes());
            out.extend(height.to_le_bytes());
        }
        out.extend((e.texels.len() as u32).to_le_bytes());
        for &[index, r, g, b, a] in &e.texels {
            out.extend((index as u16).to_le_bytes());
            out.extend([r, g, b, a].map(|c| c as u8));
        }
    }
    Ok(out)
}

/// Reads one region's chunk edits from `MVCE` bytes, checked against the `region` the caller
/// expects them for. Never panics, and reserves no more than `bytes` hold. Refuses:
/// - another magic, or another version than [`CHUNK_EDITS_VERSION`];
/// - a chunk size of 0, or another than the region's;
/// - a chunk count above the region's chunks, or above what the bytes left hold;
/// - a chunk outside the region (past its rect, or past the field), and chunks that repeat or
///   are out of `ChunkCoord` order;
/// - a column or texel count above the chunk's own area (a narrow edge chunk's included), or
///   above what the bytes left hold;
/// - a chunk listed with no edit;
/// - an index out of order, or at or past its chunk's area; a height outside -1 to 65,535;
/// - texels when the region's chunks hold none;
/// - bytes that end part way, and bytes after the last chunk.
///
/// An input it accepts re-encodes with [`encode_chunk_edits`] to the same bytes.
pub fn decode_chunk_edits(
    bytes: &[u8],
    region: &ChunkRegion,
) -> Result<Vec<ChunkEdits>, VoxelError> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != CHUNK_EDITS_MAGIC {
        return Err(bad("not a region's chunk edits (no MVCE magic)".into()));
    }
    let version = r.u16()?;
    if version != CHUNK_EDITS_VERSION {
        return Err(bad(format!(
            "version {version}; this build reads {CHUNK_EDITS_VERSION}"
        )));
    }
    let chunk_size = r.u32()?;
    if chunk_size == 0 {
        return Err(bad("a chunk size of 0".into()));
    }
    if chunk_size != region.chunk_size {
        return Err(bad(format!(
            "taken at chunk size {chunk_size}; the region's is {}",
            region.chunk_size
        )));
    }
    let count = usize::from(r.u16()?);
    if count > region.chunk_count() {
        return Err(bad(format!(
            "{count} chunks in a region of {}",
            region.chunk_count()
        )));
    }
    if count > r.left() / MIN_ENTRY_BYTES {
        return Err(bad(format!(
            "{count} chunks cannot fit in {} bytes",
            r.left()
        )));
    }
    let mut out: Vec<ChunkEdits> = Vec::with_capacity(count);
    let mut before = None;
    for _ in 0..count {
        let chunk = ChunkCoord {
            x: u32::from(r.u16()?),
            y: u32::from(r.u16()?),
        };
        let Some(area) = region.chunk_area(chunk) else {
            return Err(bad(format!(
                "chunk [{}, {}] is not one of the region's",
                chunk.x, chunk.y
            )));
        };
        if before.is_some_and(|b| chunk <= b) {
            return Err(bad(format!(
                "chunk [{}, {}] repeats or is out of order",
                chunk.x, chunk.y
            )));
        }
        let area = area as usize;
        let columns = r.u32()? as usize;
        if columns > area || columns > r.left() / COLUMN_BYTES {
            return Err(bad(format!(
                "{columns} columns in a chunk of {area} pixels with {} bytes left",
                r.left()
            )));
        }
        let mut column_list = Vec::with_capacity(columns);
        for _ in 0..columns {
            let index = i32::from(r.u16()?);
            column_list.push([index, r.i32()?]);
        }
        let texels = r.u32()? as usize;
        if texels > area || texels > r.left() / TEXEL_BYTES {
            return Err(bad(format!(
                "{texels} texels in a chunk of {area} pixels with {} bytes left",
                r.left()
            )));
        }
        let mut texel_list = Vec::with_capacity(texels);
        for _ in 0..texels {
            let index = i32::from(r.u16()?);
            let [cr, cg, cb, ca] = r.take(4)?.try_into().unwrap_or([0; 4]);
            texel_list.push([
                index,
                i32::from(cr),
                i32::from(cg),
                i32::from(cb),
                i32::from(ca),
            ]);
        }
        let edits = ChunkEdits {
            chunk: [chunk.x as i32, chunk.y as i32],
            columns: column_list,
            texels: texel_list,
            chunk_size: chunk_size as i32,
        };
        before = Some(region.check(before, &edits)?);
        out.push(edits);
    }
    if r.left() != 0 {
        return Err(bad(format!("{} bytes after the last chunk", r.left())));
    }
    Ok(out)
}

impl VoxelChunks {
    /// The region `rect` (x, y, width, height, in pixels) of these chunks; see
    /// [`ChunkRegion::new`] for what it refuses.
    pub fn region(&self, rect: [u32; 4]) -> Result<ChunkRegion, VoxelError> {
        let field = self.field();
        ChunkRegion::new(
            [field.width(), field.height()],
            self.chunk_size(),
            rect,
            self.texels().is_some(),
        )
    }

    /// The edits of `region`'s edited chunks, in `ChunkCoord` order: what a server encodes
    /// with [`encode_chunk_edits`] for a client's catch-up. Empty for a region of other chunks.
    pub fn region_edits(&self, region: &ChunkRegion) -> Vec<ChunkEdits> {
        if !self.is_chunked_as(region) {
            return Vec::new();
        }
        self.edited_chunks()
            .filter(|&c| region.contains(c))
            .map(|c| self.chunk_edits(c))
            .collect()
    }

    /// Makes every chunk of `region` hold its base with its entry in `edits` on top, and puts
    /// the region's chunks with no entry back to their base: a catch-up, absolute, so loading
    /// it twice is loading it once, whatever the region held before. Checks everything first,
    /// changing nothing on a refusal: a region of other chunks (another field size, chunk size
    /// or texels), and every entry by [`encode_chunk_edits`]'s rules.
    pub fn load_region_edits(
        &mut self,
        region: &ChunkRegion,
        edits: &[ChunkEdits],
    ) -> Result<EditReceipt, VoxelError> {
        if !self.is_chunked_as(region) {
            return Err(VoxelError::Params(format!(
                "region {:?} is of a {:?} field at chunk size {} (texels {}); these chunks differ",
                region.rect, region.field, region.chunk_size, region.texels
            )));
        }
        let mut before = None;
        for e in edits {
            before = Some(region.check(before, e)?);
            self.check_chunk_edits(e)?;
        }
        let mut listed = edits.iter().peekable();
        let mut receipt = EditReceipt::default();
        for chunk in region.chunks() {
            let at = [chunk.x as i32, chunk.y as i32];
            let r = match listed.next_if(|e| e.chunk == at) {
                Some(e) => self.load_chunk_edits(e)?,
                None => self.load_chunk_edits(&ChunkEdits {
                    chunk: at,
                    ..ChunkEdits::default()
                })?,
            };
            receipt.changed += r.changed;
            receipt.dirtied += r.dirtied;
        }
        Ok(receipt)
    }

    /// The region base hash ([`region_base_hash`]) of `rect` over what these chunks held
    /// before any edit: their base heights and, when held, base texels.
    pub fn region_base_hash(&self, rect: [u32; 4]) -> Result<u64, VoxelError> {
        let field = self.field();
        let texels = self.texels().is_some();
        hash_region(
            [field.width(), field.height()],
            rect,
            texels,
            |x, y| self.base_height(x, y),
            |x, y| self.base_texel(x, y).unwrap_or_default(),
        )
    }

    fn is_chunked_as(&self, region: &ChunkRegion) -> bool {
        let field = self.field();
        region.field == [field.width(), field.height()]
            && region.chunk_size == self.chunk_size()
            && region.texels == self.texels().is_some()
    }
}

/// FNV-1a, 64-bit: offset basis `0xcbf2_9ce4_8422_2325`, prime `0x0000_0100_0000_01b3`, a byte
/// at a time (xor, then multiply). The hash [`region_base_hash`] is built on.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h = Fnv::new();
    h.write(bytes);
    h.0
}

/// A region's base hash (the ruling's V16): FNV-1a-64 ([`fnv1a64`]) over the bytes
/// - `rect` (x, y, width, height), each a little-endian `u32`;
/// - one byte, 1 when `texels` are given and 0 when not;
/// - each pixel's height row by row, as a little-endian `i32`, -1 for a hole;
/// - with texels, each pixel's RGBA row by row.
///
/// Fixed: a server and a client that hash the same base get the same value on every machine
/// and build, so a mismatch is a different field (content or build), not noise. Not for
/// security: the server is trusted. Refuses a rect of no area or past the field, and texels of
/// another size than the field.
pub fn region_base_hash(
    field: &HeightField,
    texels: Option<&PixelImage<'_>>,
    rect: [u32; 4],
) -> Result<u64, VoxelError> {
    let size = [field.width(), field.height()];
    if let Some(t) = texels
        && ([t.width, t.height] != size || t.rgba.len() != t.width as usize * t.height as usize * 4)
    {
        return Err(VoxelError::Image(format!(
            "the field is {}x{}; its texels are {}x{}",
            size[0], size[1], t.width, t.height
        )));
    }
    hash_region(
        size,
        rect,
        texels.is_some(),
        |x, y| field.get(i64::from(x), i64::from(y)),
        |x, y| texels.map_or([0; 4], |t| t.pixel(x, y)),
    )
}

fn hash_region(
    field: [u32; 2],
    rect: [u32; 4],
    texels: bool,
    height: impl Fn(u32, u32) -> Option<u16>,
    texel: impl Fn(u32, u32) -> [u8; 4],
) -> Result<u64, VoxelError> {
    let [x, y, w, h] = rect;
    let fits = |start: u32, len: u32, edge: u32| {
        len > 0 && u64::from(start) + u64::from(len) <= u64::from(edge)
    };
    if !fits(x, w, field[0]) || !fits(y, h, field[1]) {
        return Err(VoxelError::Params(format!(
            "region {rect:?} is not inside the {}x{} field",
            field[0], field[1]
        )));
    }
    let mut hash = Fnv::new();
    for v in rect {
        hash.write(&v.to_le_bytes());
    }
    hash.write(&[u8::from(texels)]);
    for py in y..y + h {
        for px in x..x + w {
            hash.write(&height(px, py).map_or(-1, i32::from).to_le_bytes());
        }
    }
    if texels {
        for py in y..y + h {
            for px in x..x + w {
                hash.write(&texel(px, py));
            }
        }
    }
    Ok(hash.0)
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

fn bad(why: String) -> VoxelError {
    VoxelError::Params(format!("chunk edits (MVCE): {why}"))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], VoxelError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| bad("the bytes end part way".into()))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, VoxelError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, VoxelError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32, VoxelError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}
