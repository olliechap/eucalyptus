//! Static collider batches, `MPSB` version 1 (PHYS-06b): a cell's static colliders in one file.
//!
//! An 88-byte header, then the payload: a table of embedded `.mphys` shapes, then the parts.
//! Everything is little-endian and every array 4-byte aligned and zero-padded. Like `.mphys`
//! the format holds no parry or rapier types.
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 4 | magic `MPSB` |
//! | 4 | 2 | `format_version` (1) |
//! | 6 | 2 | reserved, 0 |
//! | 8 | 4 | `header_len` (88) |
//! | 12 | 4 | reserved, 0 |
//! | 16 | 8 | `payload_len` |
//! | 24 | 4 | shape count |
//! | 28 | 4 | part count |
//! | 32 | 24 | `origin`: three `f64` |
//! | 56 | 32 | `payload_hash`: blake3 of the payload |
//!
//! Each shape is its byte length (`u32`) and its bytes, zero-padded to 4. Each part is 48 bytes:
//! the shape tag (`u8`: 0 ball, 1 cuboid, 2 capsule, 3 cylinder, 4 cooked), `layer` (`u8`),
//! `material` (`u16`), `user_tag` (`u32`), three shape words (a ball's radius; a cuboid's half
//! extents; a capsule's or cylinder's half height and radius; a cooked shape's index as a `u32`;
//! unused words 0), the translation (three `f32`) and the rotation (`x, y, z, w`).
//!
//! [`encode_static_batch`] writes the canonical form: -0.0 as +0.0, the shape table holding each
//! distinct shape once (by its bytes' blake3 hash) in the order parts first use it, unused
//! shapes dropped, parts in the order given. So one batch gives one file, and
//! [`decode_static_batch`] refuses bytes that are not in that form. Hostile bytes are an error,
//! never a panic; every count is checked before the allocation it sizes.

use crate::FormatError;

pub const BATCH_MAGIC: [u8; 4] = *b"MPSB";
pub const BATCH_FORMAT_VERSION: u16 = 1;
pub const BATCH_HEADER_LEN: usize = 88;
/// The most parts one batch holds.
pub const MAX_BATCH_PARTS: usize = 65_535;
/// The most distinct shapes one batch embeds.
pub const MAX_BATCH_SHAPES: usize = 4_096;
/// The most bytes one batch file holds.
pub const MAX_BATCH_BYTES: u64 = 256 * 1024 * 1024;
const PART_LEN: usize = 48;

/// One part's shape: a primitive, or an index into [`StaticBatchData::shapes`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartShape {
    Ball(f32),
    Cuboid([f32; 3]),
    Capsule { half_height: f32, radius: f32 },
    Cylinder { half_height: f32, radius: f32 },
    Cooked(u32),
}

/// One static collider of a batch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticBatchPart {
    pub shape: PartShape,
    /// Relative to the batch origin.
    pub translation: [f32; 3],
    /// `x, y, z, w`.
    pub rotation: [f32; 4],
    pub material: u16,
    pub layer: u8,
    pub user_tag: u32,
}

/// A batch: an `f64` origin, the `.mphys` shapes its cooked parts use, and its parts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaticBatchData {
    pub origin: [f64; 3],
    pub shapes: Vec<Vec<u8>>,
    pub parts: Vec<StaticBatchPart>,
}

fn zero(v: f32) -> f32 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

fn finite(v: &[f32], what: &'static str) -> Result<(), FormatError> {
    if v.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(FormatError::NonFinite(what))
    }
}

/// The canonical form of `b` (see the module docs): checks counts, finite numbers and shape
/// indices.
pub fn canonical_static_batch(b: &StaticBatchData) -> Result<StaticBatchData, FormatError> {
    if !b.origin.iter().all(|x| x.is_finite()) {
        return Err(FormatError::NonFinite("batch origin"));
    }
    if b.parts.len() > MAX_BATCH_PARTS {
        return Err(FormatError::Limit {
            what: "batch parts",
            found: b.parts.len() as u64,
            limit: MAX_BATCH_PARTS as u64,
        });
    }
    let mut shapes: Vec<Vec<u8>> = Vec::new();
    let mut hashes: Vec<[u8; 32]> = Vec::new();
    let mut remap: Vec<Option<u32>> = vec![None; b.shapes.len()];
    let mut parts = Vec::with_capacity(b.parts.len());
    for p in &b.parts {
        finite(&p.translation, "part translation")?;
        finite(&p.rotation, "part rotation")?;
        let shape = match p.shape {
            PartShape::Ball(r) => {
                finite(&[r], "part shape")?;
                PartShape::Ball(zero(r))
            }
            PartShape::Cuboid(h) => {
                finite(&h, "part shape")?;
                PartShape::Cuboid(h.map(zero))
            }
            PartShape::Capsule {
                half_height,
                radius,
            } => {
                finite(&[half_height, radius], "part shape")?;
                PartShape::Capsule {
                    half_height: zero(half_height),
                    radius: zero(radius),
                }
            }
            PartShape::Cylinder {
                half_height,
                radius,
            } => {
                finite(&[half_height, radius], "part shape")?;
                PartShape::Cylinder {
                    half_height: zero(half_height),
                    radius: zero(radius),
                }
            }
            PartShape::Cooked(i) => {
                let Some(bytes) = b.shapes.get(i as usize) else {
                    return Err(FormatError::Index("part shape"));
                };
                let slot = &mut remap[i as usize];
                let index = match *slot {
                    Some(j) => j,
                    None => {
                        let h = *blake3::hash(bytes).as_bytes();
                        let j = match hashes.iter().position(|x| *x == h) {
                            Some(j) => j as u32,
                            None => {
                                hashes.push(h);
                                shapes.push(bytes.clone());
                                (shapes.len() - 1) as u32
                            }
                        };
                        *slot = Some(j);
                        j
                    }
                };
                PartShape::Cooked(index)
            }
        };
        parts.push(StaticBatchPart {
            shape,
            translation: p.translation.map(zero),
            rotation: p.rotation.map(zero),
            ..*p
        });
    }
    if shapes.len() > MAX_BATCH_SHAPES {
        return Err(FormatError::Limit {
            what: "batch shapes",
            found: shapes.len() as u64,
            limit: MAX_BATCH_SHAPES as u64,
        });
    }
    let origin = b.origin.map(|v| if v == 0.0 { 0.0 } else { v });
    Ok(StaticBatchData {
        origin,
        shapes,
        parts,
    })
}

fn put_u32(w: &mut Vec<u8>, v: u32) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_f32(w: &mut Vec<u8>, v: f32) {
    w.extend_from_slice(&v.to_le_bytes());
}

/// Writes `b` in canonical form.
pub fn encode_static_batch(b: &StaticBatchData) -> Result<Vec<u8>, FormatError> {
    let b = canonical_static_batch(b)?;
    let mut w = Vec::new();
    for s in &b.shapes {
        let len = u32::try_from(s.len()).map_err(|_| FormatError::Limit {
            what: "shape bytes",
            found: s.len() as u64,
            limit: u64::from(u32::MAX),
        })?;
        put_u32(&mut w, len);
        w.extend_from_slice(s);
        w.resize(w.len().div_ceil(4) * 4, 0);
    }
    for p in &b.parts {
        let (tag, words) = match p.shape {
            PartShape::Ball(r) => (0u8, [r.to_bits(), 0, 0]),
            PartShape::Cuboid(h) => (1, h.map(f32::to_bits)),
            PartShape::Capsule {
                half_height,
                radius,
            } => (2, [half_height.to_bits(), radius.to_bits(), 0]),
            PartShape::Cylinder {
                half_height,
                radius,
            } => (3, [half_height.to_bits(), radius.to_bits(), 0]),
            PartShape::Cooked(i) => (4, [i, 0, 0]),
        };
        w.push(tag);
        w.push(p.layer);
        w.extend_from_slice(&p.material.to_le_bytes());
        put_u32(&mut w, p.user_tag);
        for word in words {
            put_u32(&mut w, word);
        }
        for v in p.translation.iter().chain(&p.rotation) {
            put_f32(&mut w, *v);
        }
    }
    if w.len() as u64 + BATCH_HEADER_LEN as u64 > MAX_BATCH_BYTES {
        return Err(FormatError::Limit {
            what: "batch bytes",
            found: w.len() as u64 + BATCH_HEADER_LEN as u64,
            limit: MAX_BATCH_BYTES,
        });
    }
    let mut out = Vec::with_capacity(BATCH_HEADER_LEN + w.len());
    out.extend_from_slice(&BATCH_MAGIC);
    out.extend_from_slice(&BATCH_FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    put_u32(&mut out, BATCH_HEADER_LEN as u32);
    put_u32(&mut out, 0);
    out.extend_from_slice(&(w.len() as u64).to_le_bytes());
    put_u32(&mut out, b.shapes.len() as u32);
    put_u32(&mut out, b.parts.len() as u32);
    for v in b.origin {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(blake3::hash(&w).as_bytes());
    debug_assert_eq!(out.len(), BATCH_HEADER_LEN);
    out.extend_from_slice(&w);
    Ok(out)
}

/// A bounds-checked little-endian reader: a read past the end is an error.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], FormatError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.bytes.len())
            .ok_or_else(|| FormatError::Arrays("the batch payload ends early".into()))?;
        let s = &self.bytes[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32, FormatError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32, FormatError> {
        self.u32().map(f32::from_bits)
    }
}

fn header_error(why: String) -> FormatError {
    FormatError::Header(why)
}

/// Reads an `MPSB` file, checking in order: the header, the payload length, the counts against
/// the format's limits (before the allocations they size), the payload hash, the shape table
/// and parts (bounds, tags, finite numbers, indices), and that the file is in canonical form.
pub fn decode_static_batch(bytes: &[u8]) -> Result<StaticBatchData, FormatError> {
    if bytes.len() as u64 > MAX_BATCH_BYTES {
        return Err(FormatError::Limit {
            what: "batch bytes",
            found: bytes.len() as u64,
            limit: MAX_BATCH_BYTES,
        });
    }
    if bytes.len() < BATCH_HEADER_LEN {
        return Err(header_error(format!(
            "{} bytes, shorter than the batch header",
            bytes.len()
        )));
    }
    if bytes[..4] != BATCH_MAGIC {
        return Err(header_error("not a static batch (no MPSB magic)".into()));
    }
    let mut h = Cursor {
        bytes: &bytes[..BATCH_HEADER_LEN],
        at: 4,
    };
    let word = h.u32()?;
    let (version, reserved) = ((word & 0xffff) as u16, word >> 16);
    if version == 0 || version > BATCH_FORMAT_VERSION {
        return Err(header_error(format!(
            "version {version} (this build reads up to {BATCH_FORMAT_VERSION})"
        )));
    }
    let header_len = h.u32()?;
    let reserved2 = h.u32()?;
    if header_len as usize != BATCH_HEADER_LEN || reserved != 0 || reserved2 != 0 {
        return Err(header_error(format!(
            "header length {header_len}, reserved {reserved} {reserved2}"
        )));
    }
    let lo = h.u32()?;
    let hi = h.u32()?;
    let payload_len = u64::from(lo) | (u64::from(hi) << 32);
    let shape_count = h.u32()? as usize;
    let part_count = h.u32()? as usize;
    let mut origin = [0f64; 3];
    for v in origin.iter_mut() {
        let lo = h.u32()?;
        let hi = h.u32()?;
        *v = f64::from_bits(u64::from(lo) | (u64::from(hi) << 32));
    }
    let hash: [u8; 32] = h.take(32)?.try_into().expect("32 bytes");
    let payload = &bytes[BATCH_HEADER_LEN..];
    if payload_len != payload.len() as u64 {
        return Err(FormatError::Length {
            expected: payload_len,
            found: payload.len() as u64,
        });
    }
    if part_count > MAX_BATCH_PARTS {
        return Err(FormatError::Limit {
            what: "batch parts",
            found: part_count as u64,
            limit: MAX_BATCH_PARTS as u64,
        });
    }
    if shape_count > MAX_BATCH_SHAPES {
        return Err(FormatError::Limit {
            what: "batch shapes",
            found: shape_count as u64,
            limit: MAX_BATCH_SHAPES as u64,
        });
    }
    // Every shape takes at least its length word, and every part its 48 bytes.
    let least = shape_count as u64 * 4 + part_count as u64 * PART_LEN as u64;
    if least > payload.len() as u64 {
        return Err(FormatError::Arrays(format!(
            "{shape_count} shapes and {part_count} parts need at least {least} bytes, the \
             payload has {}",
            payload.len()
        )));
    }
    if *blake3::hash(payload).as_bytes() != hash {
        return Err(FormatError::Hash);
    }
    let mut r = Cursor {
        bytes: payload,
        at: 0,
    };
    let mut shapes = Vec::with_capacity(shape_count);
    for _ in 0..shape_count {
        let len = r.u32()? as usize;
        let s = r.take(len)?;
        let pad = len.div_ceil(4) * 4 - len;
        if r.take(pad)?.iter().any(|b| *b != 0) {
            return Err(FormatError::Arrays("non-zero padding after a shape".into()));
        }
        shapes.push(s.to_vec());
    }
    if payload.len() - r.at != part_count * PART_LEN {
        return Err(FormatError::Arrays(format!(
            "{} bytes of parts for {part_count} parts",
            payload.len() - r.at
        )));
    }
    let mut parts = Vec::with_capacity(part_count);
    for _ in 0..part_count {
        let head = r.take(4)?;
        let (tag, layer) = (head[0], head[1]);
        let material = u16::from_le_bytes([head[2], head[3]]);
        let user_tag = r.u32()?;
        let words = [r.u32()?, r.u32()?, r.u32()?];
        let f = |i: usize| f32::from_bits(words[i]);
        let shape = match tag {
            0 => PartShape::Ball(f(0)),
            1 => PartShape::Cuboid([f(0), f(1), f(2)]),
            2 => PartShape::Capsule {
                half_height: f(0),
                radius: f(1),
            },
            3 => PartShape::Cylinder {
                half_height: f(0),
                radius: f(1),
            },
            4 => PartShape::Cooked(words[0]),
            t => return Err(FormatError::Shape(format!("part shape tag {t}"))),
        };
        let unused = match tag {
            0 | 4 => &words[1..],
            2 | 3 => &words[2..],
            _ => &words[3..],
        };
        if unused.iter().any(|w| *w != 0) {
            return Err(FormatError::Arrays("a part's unused shape words".into()));
        }
        let translation = [r.f32()?, r.f32()?, r.f32()?];
        let rotation = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        parts.push(StaticBatchPart {
            shape,
            translation,
            rotation,
            material,
            layer,
            user_tag,
        });
    }
    let data = StaticBatchData {
        origin,
        shapes,
        parts,
    };
    // Canonical form: what the encoder writes for this batch, byte for byte.
    if encode_static_batch(&data)? != bytes {
        return Err(FormatError::Shape(
            "the batch is not in canonical form".into(),
        ));
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> StaticBatchData {
        StaticBatchData {
            origin: [150_000.5, -2.0, -0.0],
            shapes: vec![vec![1, 2, 3], vec![9; 8], vec![1, 2, 3]],
            parts: vec![
                StaticBatchPart {
                    shape: PartShape::Cuboid([1.0, -0.0, 2.0]),
                    translation: [1.0, 2.0, 3.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    material: 3,
                    layer: 2,
                    user_tag: 7,
                },
                StaticBatchPart {
                    shape: PartShape::Cooked(2),
                    translation: [0.0; 3],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    material: 0,
                    layer: 0,
                    user_tag: 0,
                },
                StaticBatchPart {
                    shape: PartShape::Capsule {
                        half_height: 1.0,
                        radius: 0.5,
                    },
                    translation: [0.0; 3],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    material: 0,
                    layer: 0,
                    user_tag: 0,
                },
            ],
        }
    }

    #[test]
    fn a_batch_round_trips_in_canonical_form() {
        let bytes = encode_static_batch(&sample()).unwrap();
        let back = decode_static_batch(&bytes).unwrap();
        // Shapes deduplicated by content, in first use; the unused one dropped.
        assert_eq!(back.shapes, vec![vec![1, 2, 3]]);
        assert_eq!(back.parts[1].shape, PartShape::Cooked(0));
        assert_eq!(back.origin[2].to_bits(), 0);
        assert_eq!(encode_static_batch(&back).unwrap(), bytes);
    }

    #[test]
    fn hostile_batch_bytes_are_an_error() {
        let bytes = encode_static_batch(&sample()).unwrap();
        for n in 0..bytes.len() {
            assert!(
                decode_static_batch(&bytes[..n]).is_err(),
                "truncated at {n}"
            );
        }
        let mut bad = bytes.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(decode_static_batch(&bad), Err(FormatError::Hash));
        // Huge counts are refused before anything is allocated for them.
        for (at, value) in [(24, u32::MAX), (28, u32::MAX), (28, 60_000)] {
            let mut bad = bytes.clone();
            bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(decode_static_batch(&bad).is_err(), "count at {at}");
        }
        // A bad tag or shape index, with the hash made to match.
        let rehash = |mut b: Vec<u8>| {
            let h = *blake3::hash(&b[BATCH_HEADER_LEN..]).as_bytes();
            b[56..88].copy_from_slice(&h);
            b
        };
        let parts_at = bytes.len() - 3 * PART_LEN;
        let mut tag = bytes.clone();
        tag[parts_at] = 9;
        assert!(decode_static_batch(&rehash(tag)).is_err());
        let mut index = bytes.clone();
        index[parts_at + PART_LEN + 8] = 5;
        assert!(decode_static_batch(&rehash(index)).is_err());
        // A non-canonical -0.0.
        let mut neg = bytes.clone();
        neg[parts_at + 8 + 7] = 0x80;
        assert!(decode_static_batch(&rehash(neg)).is_err());
        // Random bytes never panic.
        let mut x = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..2_000 {
            let mut b = bytes.clone();
            for _ in 0..4 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let i = (x as usize) % b.len();
                b[i] = (x >> 40) as u8;
            }
            let _ = decode_static_batch(&b);
            let _ = decode_static_batch(&rehash(b));
        }
    }

    #[test]
    fn non_finite_values_are_refused() {
        let mut b = sample();
        b.parts[0].translation[1] = f32::NAN;
        assert!(encode_static_batch(&b).is_err());
        let mut b = sample();
        b.origin[0] = f64::INFINITY;
        assert!(encode_static_batch(&b).is_err());
    }
}
