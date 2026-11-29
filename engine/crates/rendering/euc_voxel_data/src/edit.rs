//! Run-time edits to a height field and its texels: plain, integer-only commands with one byte
//! encoding, so the same list gives the same heights and colours on every machine and a save, a
//! replay or the network can carry it.

use euc_reflect::Reflect;

use crate::{HeightField, VoxelError};

/// The magic at the start of an encoded edit list.
pub const EDITS_MAGIC: [u8; 4] = *b"MVED";
/// The newest version of the edit-list encoding this build reads: version 2 adds the texel ops
/// ([`EditOp::Paint`], [`EditOp::Blend`]). [`encode_edits`] writes it only for a list that holds
/// a texel op.
pub const EDITS_VERSION: u16 = 2;
/// The version [`encode_edits`] writes for a list with no texel op (VOX-05's encoding), so every
/// height-only list keeps its bytes and a build that reads only version 1 still reads it.
pub const EDITS_VERSION_HEIGHTS: u16 = 1;

/// Which pixels an edit touches. Shapes are clipped to the field.
///
/// Reflected (VOX-08b, the ruling's V6), so the replay privacy check can walk a replicated edit
/// list; the path is pinned to the crate root, where the type is named, not its module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
#[reflect(path = "euc_voxel_data::EditShape")]
pub enum EditShape {
    /// One pixel.
    Pixel { x: u32, y: u32 },
    /// The pixels of `rect` (x, y, width, height).
    Rect { rect: [u32; 4] },
    /// The pixels whose centre lies within `radius` pixels of `centre`'s centre:
    /// `dx² + dy² <= radius²`, in whole pixels.
    Disc { centre: [u32; 2], radius: u32 },
}

/// What an edit does to each pixel it touches. Reflected under a pinned path, as [`EditShape`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
#[reflect(path = "euc_voxel_data::EditOp")]
pub enum EditOp {
    /// Writes a column of this height, or a hole.
    Set(Option<u16>),
    /// Adds this many steps to each column, saturating at 0 and 65,535; holes stay holes.
    Raise(i16),
    /// Writes this RGBA into each texel (holes' texels too). Needs texels held by the chunks
    /// ([`crate::VoxelChunks::with_texels`]); elsewhere it changes nothing.
    Paint([u8; 4]),
    /// Mixes each texel's RGB toward this colour by the colour's alpha, in integers:
    /// `(old * (255 - a) + c * a + 127) / 255` per channel. The texel's own alpha is kept, so
    /// a scorch mark is `Blend([20, 16, 12, 160])`. Needs held texels, as [`EditOp::Paint`].
    Blend([u8; 4]),
}

impl EditOp {
    /// Whether the op changes texels (and not heights).
    pub fn is_texel(&self) -> bool {
        matches!(self, EditOp::Paint(_) | EditOp::Blend(_))
    }
}

/// One edit: an operation over a shape. Reflected under a pinned path, as [`EditShape`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Reflect)]
#[reflect(path = "euc_voxel_data::VoxelEdit")]
pub struct VoxelEdit {
    pub shape: EditShape,
    pub op: EditOp,
}

/// What applying an edit did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditReceipt {
    /// Pixels whose height or texel changed.
    pub changed: u32,
    /// Chunks that became dirty and were not before.
    pub dirtied: u32,
}

const TAG_PIXEL: u8 = 1;
const TAG_RECT: u8 = 2;
const TAG_DISC: u8 = 3;
const OP_SET: u8 = 1;
const OP_RAISE: u8 = 2;
const OP_PAINT: u8 = 3;
const OP_BLEND: u8 = 4;
/// The fewest bytes one edit takes: a pixel raised.
const MIN_EDIT_BYTES: usize = 1 + 8 + 1 + 2;

impl VoxelEdit {
    /// Sets one pixel.
    pub fn set(x: u32, y: u32, height: Option<u16>) -> Self {
        Self {
            shape: EditShape::Pixel { x, y },
            op: EditOp::Set(height),
        }
    }

    /// Paints one pixel's texel.
    pub fn paint(x: u32, y: u32, rgba: [u8; 4]) -> Self {
        Self {
            shape: EditShape::Pixel { x, y },
            op: EditOp::Paint(rgba),
        }
    }

    /// Whether the edit changes texels rather than heights.
    pub fn touches_texels(&self) -> bool {
        self.op.is_texel()
    }

    /// Appends this edit's bytes: a shape tag and its fields, then an op tag and its fields,
    /// all little-endian. A `Set` always writes its height, 0 for a hole, so every edit of a
    /// kind is the same length.
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self.shape {
            EditShape::Pixel { x, y } => {
                out.push(TAG_PIXEL);
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
            }
            EditShape::Rect { rect } => {
                out.push(TAG_RECT);
                for v in rect {
                    out.extend(v.to_le_bytes());
                }
            }
            EditShape::Disc { centre, radius } => {
                out.push(TAG_DISC);
                out.extend(centre[0].to_le_bytes());
                out.extend(centre[1].to_le_bytes());
                out.extend(radius.to_le_bytes());
            }
        }
        match self.op {
            EditOp::Set(height) => {
                out.push(OP_SET);
                out.push(u8::from(height.is_some()));
                out.extend(height.unwrap_or(0).to_le_bytes());
            }
            EditOp::Raise(by) => {
                out.push(OP_RAISE);
                out.extend(by.to_le_bytes());
            }
            EditOp::Paint(rgba) => {
                out.push(OP_PAINT);
                out.extend(rgba);
            }
            EditOp::Blend(rgba) => {
                out.push(OP_BLEND);
                out.extend(rgba);
            }
        }
    }

    /// The bounding rectangle of the pixels this edit touches inside a `width` by `height`
    /// field (x0, y0, x1, y1, ends exclusive), clipped; `None` when it misses the field.
    ///
    /// Worked in `u64`, so a `u32::MAX` rect, disc radius or centre is safe; the cost of
    /// applying the edit is this box's area, which a server caps (VOX-08b). Every pixel the
    /// edit changes lies inside it; a disc's corners lie inside it but outside the disc.
    pub fn bounds(&self, width: u32, height: u32) -> Option<[u32; 4]> {
        let (w, h) = (u64::from(width), u64::from(height));
        let [x0, y0, x1, y1] = match self.shape {
            EditShape::Pixel { x, y } => {
                let (x, y) = (u64::from(x), u64::from(y));
                [x, y, x + 1, y + 1]
            }
            EditShape::Rect { rect } => {
                let [x, y, rw, rh] = rect.map(u64::from);
                [x, y, x + rw, y + rh]
            }
            EditShape::Disc { centre, radius } => {
                let [cx, cy] = centre.map(u64::from);
                let r = u64::from(radius);
                [
                    cx.saturating_sub(r),
                    cy.saturating_sub(r),
                    cx + r + 1,
                    cy + r + 1,
                ]
            }
        };
        let (x1, y1) = (x1.min(w), y1.min(h));
        (x0 < x1 && y0 < y1).then(|| [x0, y0, x1, y1].map(|v| v as u32))
    }

    /// Whether pixel `x`, `y` (inside [`Self::bounds`]) is in the shape.
    pub(crate) fn covers(&self, x: u32, y: u32) -> bool {
        match self.shape {
            EditShape::Pixel { .. } | EditShape::Rect { .. } => true,
            EditShape::Disc { centre, radius } => {
                // In i128: a difference of two u32s squared does not fit in i64.
                let dx = i128::from(x) - i128::from(centre[0]);
                let dy = i128::from(y) - i128::from(centre[1]);
                let r = i128::from(radius);
                dx * dx + dy * dy <= r * r
            }
        }
    }

    /// The height a pixel holding `old` holds after this edit. A texel op keeps it.
    pub(crate) fn result(&self, old: Option<u16>) -> Option<u16> {
        match self.op {
            EditOp::Set(height) => height,
            EditOp::Raise(by) => old.map(|h| {
                let raised = i32::from(h) + i32::from(by);
                raised.clamp(0, i32::from(u16::MAX)) as u16
            }),
            EditOp::Paint(_) | EditOp::Blend(_) => old,
        }
    }

    /// The texel a pixel holding `old` holds after this edit. A height op keeps it.
    pub(crate) fn texel_result(&self, old: [u8; 4]) -> [u8; 4] {
        match self.op {
            EditOp::Paint(rgba) => rgba,
            EditOp::Blend([r, g, b, a]) => {
                let a = u32::from(a);
                let mix = |o: u8, c: u8| {
                    ((u32::from(o) * (255 - a) + u32::from(c) * a + 127) / 255) as u8
                };
                [mix(old[0], r), mix(old[1], g), mix(old[2], b), old[3]]
            }
            EditOp::Set(_) | EditOp::Raise(_) => old,
        }
    }

    /// Applies the edit to a plain `field` (no chunks), returning how many pixels changed. A
    /// field holds no texels, so a texel op changes nothing here.
    /// [`crate::VoxelChunks::apply`] does the same and also tracks dirty chunks and texels.
    pub fn apply(&self, field: &mut HeightField) -> u32 {
        let Some([x0, y0, x1, y1]) = self.bounds(field.width(), field.height()) else {
            return 0;
        };
        let mut changed = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if !self.covers(x, y) {
                    continue;
                }
                let old = field.get(i64::from(x), i64::from(y));
                let new = self.result(old);
                if new != old {
                    field.set(x, y, new);
                    changed += 1;
                }
            }
        }
        changed
    }
}

/// An edit list as bytes: `MVED`, the version, the count and each edit ([`VoxelEdit::encode`]).
/// The version is [`EDITS_VERSION_HEIGHTS`] when no edit is a texel op and [`EDITS_VERSION`]
/// otherwise, so a list has one encoding.
pub fn encode_edits(edits: &[VoxelEdit]) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + edits.len() * 20);
    out.extend(EDITS_MAGIC);
    let version = if edits.iter().any(VoxelEdit::touches_texels) {
        EDITS_VERSION
    } else {
        EDITS_VERSION_HEIGHTS
    };
    out.extend(version.to_le_bytes());
    out.extend((edits.len() as u32).to_le_bytes());
    for edit in edits {
        edit.encode(&mut out);
    }
    out
}

/// Reads an edit list [`encode_edits`] wrote, at either version. Refuses another magic or
/// version, an unknown tag, a texel op in a version-1 list, a version-2 list with no texel op
/// (version 1 is its encoding), a hole flag other than 0 or 1, a hole with a height other than
/// 0, a count the bytes cannot hold and trailing bytes, so each list has one encoding. Never
/// panics.
pub fn decode_edits(bytes: &[u8]) -> Result<Vec<VoxelEdit>, VoxelError> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != EDITS_MAGIC {
        return Err(bad("not an edit list (no MVED magic)"));
    }
    let version = r.u16()?;
    if version != EDITS_VERSION_HEIGHTS && version != EDITS_VERSION {
        return Err(bad(&format!(
            "edit list version {version}; this build reads {EDITS_VERSION_HEIGHTS} and {EDITS_VERSION}"
        )));
    }
    let texels_allowed = version >= 2;
    let count = r.u32()? as usize;
    if count > (bytes.len() - r.at) / MIN_EDIT_BYTES {
        return Err(bad(&format!(
            "{count} edits cannot fit in {} bytes",
            bytes.len() - r.at
        )));
    }
    let mut edits = Vec::with_capacity(count);
    for _ in 0..count {
        let shape = match r.u8()? {
            TAG_PIXEL => EditShape::Pixel {
                x: r.u32()?,
                y: r.u32()?,
            },
            TAG_RECT => EditShape::Rect {
                rect: [r.u32()?, r.u32()?, r.u32()?, r.u32()?],
            },
            TAG_DISC => EditShape::Disc {
                centre: [r.u32()?, r.u32()?],
                radius: r.u32()?,
            },
            tag => return Err(bad(&format!("unknown edit shape {tag}"))),
        };
        let op = match r.u8()? {
            OP_SET => {
                let column = r.u8()?;
                let height = r.u16()?;
                match column {
                    1 => EditOp::Set(Some(height)),
                    0 if height == 0 => EditOp::Set(None),
                    0 => return Err(bad("a hole with a height")),
                    flag => return Err(bad(&format!("hole flag {flag}"))),
                }
            }
            OP_RAISE => EditOp::Raise(r.u16()? as i16),
            OP_PAINT if texels_allowed => EditOp::Paint(r.rgba()?),
            OP_BLEND if texels_allowed => EditOp::Blend(r.rgba()?),
            tag => {
                return Err(bad(&format!(
                    "unknown edit op {tag} in a version {version} list"
                )))
            }
        };
        edits.push(VoxelEdit { shape, op });
    }
    if texels_allowed && !edits.iter().any(VoxelEdit::touches_texels) {
        return Err(bad(
            "a version 2 list with no texel op (its encoding is version 1)",
        ));
    }
    if r.at != bytes.len() {
        return Err(bad(&format!(
            "{} bytes after the last edit",
            bytes.len() - r.at
        )));
    }
    Ok(edits)
}

fn bad(why: &str) -> VoxelError {
    VoxelError::Params(format!("edit list: {why}"))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], VoxelError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| bad("the bytes end part way"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, VoxelError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, VoxelError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn rgba(&mut self) -> Result<[u8; 4], VoxelError> {
        let b = self.take(4)?;
        Ok([b[0], b[1], b[2], b[3]])
    }

    fn u32(&mut self) -> Result<u32, VoxelError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}
