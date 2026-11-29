//! A streamed world's reflection captures as cell payloads (LGT-27): what the world cook writes
//! beside a cell's other payloads, and what the run time reads as the view comes near them.
//!
//! - [`StreamedCaptures`] (`reflection_captures`, `MRCI`): one per cell with baked captures,
//!   small, read with the cell. The sun keys of the cell's relit captures (LGT-31), and per
//!   capture its index among the captures of the cell's `static_lighting` payload, its
//!   description and encoding, whether it carries light terms, and the assets of its parts.
//! - `reflection_capture` parts, each an `MRCP` ([`ReflectionCapture::to_bytes`]). World
//!   partition does not read them with the cell: the streamer asks for the captures it places.
//!   A capture's base part is the capture with, when it is relit, its three fixed terms and no
//!   sun key (`MRCP` v3 with no keys); each sun key's term is a part of its own, an `MRCP` v2 of
//!   the same description ([`split_capture`]). So a relit capture is read with the sun terms of
//!   the keys the sun's pair names only, and put together by [`assemble_capture`]: relit over
//!   those keys it is the whole capture relit, since [`crate::captures::sun_key_shares`] picks
//!   the same two keys either way.
//!
//! The index is little endian, magic and version first, with one valid encoding, and decoding
//! refuses damaged bytes without panicking.

use euc_math::{DVec3, Quat, Vec3, WorldPos};

use crate::captures::{
    CaptureBox, CaptureDesc, CaptureEncoding, CaptureTerms, ReflectionCapture, FIXED_TERMS,
    MAX_SUN_KEYS,
};
use crate::LightingError;

/// The index payload kind's name (its `payload_kind_hash` is what manifests store).
pub const REFLECTION_CAPTURES_NAME: &str = "reflection_captures";
/// The deferred kind of every capture part.
pub const REFLECTION_CAPTURE_NAME: &str = "reflection_capture";

const MAGIC: [u8; 4] = *b"MRCI";
/// Version of the index layout.
pub const STREAMED_CAPTURES_VERSION: u16 = 1;
/// Most captures one cell lists.
pub const MAX_CELL_CAPTURES: u32 = 1 << 16;

/// One capture of a cell's index.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamedCapture {
    /// Its index among the captures of the cell's `static_lighting` payload.
    pub index: u32,
    pub desc: CaptureDesc,
    pub encoding: CaptureEncoding,
    /// Whether it carries light terms (LGT-31): then its base part holds the fixed terms and
    /// each sun key has a part.
    pub relit: bool,
    /// The asset of its base part.
    pub base_asset: u128,
    /// The asset of each sun key's part, in the index's key order; empty when not relit.
    pub key_assets: Vec<u128>,
}

/// A cell's reflection capture index (`MRCI`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct StreamedCaptures {
    /// Unit directions toward the sun of the relit captures' sun terms, at most
    /// [`MAX_SUN_KEYS`]; empty when no capture is relit.
    pub sun_keys: Vec<Vec3>,
    /// In index order.
    pub captures: Vec<StreamedCapture>,
}

fn bad(why: &str) -> LightingError {
    LightingError::BadCapture(format!("reflection capture index: {why}"))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], LightingError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.bytes.len())
            .ok_or_else(|| bad("truncated"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], LightingError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, LightingError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, LightingError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u128(&mut self) -> Result<u128, LightingError> {
        Ok(u128::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Result<f32, LightingError> {
        let v = f32::from_le_bytes(self.array()?);
        v.is_finite()
            .then_some(v)
            .ok_or_else(|| bad("a number is not finite"))
    }
    fn f64(&mut self) -> Result<f64, LightingError> {
        let v = f64::from_le_bytes(self.array()?);
        v.is_finite()
            .then_some(v)
            .ok_or_else(|| bad("a number is not finite"))
    }
    fn pos(&mut self) -> Result<WorldPos, LightingError> {
        Ok(WorldPos(DVec3::new(self.f64()?, self.f64()?, self.f64()?)))
    }
    fn count(&mut self, each: usize, most: u32) -> Result<usize, LightingError> {
        let n = self.u32()?;
        if n > most || n as usize * each > self.bytes.len() - self.at {
            return Err(bad("a list is longer than the bytes"));
        }
        Ok(n as usize)
    }
}

fn put_pos(out: &mut Vec<u8>, p: WorldPos) {
    for v in [p.0.x, p.0.y, p.0.z] {
        out.extend(v.to_le_bytes());
    }
}

/// Bytes of one capture in the index before its key assets.
const CAPTURE_BYTES: usize = 4 + 48 + 12 + 16 + 4 + 4 + 1 + 1 + 16;

impl StreamedCaptures {
    /// Why the index is not one the run time reads, if it is not: a sun key that is not a unit
    /// direction, more than [`MAX_SUN_KEYS`], keys with no relit capture, a bad description,
    /// indices not strictly increasing, captures of more than one face size or encoding, or a
    /// relit capture without a part a key (or a capture with key parts that is not relit).
    pub fn check(&self) -> Result<(), LightingError> {
        if self.sun_keys.len() > MAX_SUN_KEYS {
            return Err(bad("more than 13 sun keys"));
        }
        for k in &self.sun_keys {
            let finite = k.x.is_finite() && k.y.is_finite() && k.z.is_finite();
            if !finite || (k.dot(*k).sqrt() - 1.0).abs() > 1e-5 {
                return Err(bad("a sun key is not a unit direction"));
            }
        }
        if self.captures.len() > MAX_CELL_CAPTURES as usize {
            return Err(bad("too many captures"));
        }
        let any_relit = self.captures.iter().any(|c| c.relit);
        if !any_relit && !self.sun_keys.is_empty() {
            return Err(bad("sun keys with no relit capture"));
        }
        let first = self.captures.first();
        for (n, c) in self.captures.iter().enumerate() {
            if n > 0 && c.index <= self.captures[n - 1].index {
                return Err(bad("capture indices are not increasing"));
            }
            c.desc.check()?;
            if first
                .is_some_and(|f| f.desc.face_size != c.desc.face_size || f.encoding != c.encoding)
            {
                return Err(bad("a cell's captures have one face size and one encoding"));
            }
            let keys = if c.relit { self.sun_keys.len() } else { 0 };
            if c.key_assets.len() != keys {
                return Err(bad("a relit capture has a part a sun key, another none"));
            }
        }
        Ok(())
    }

    /// The bytes: `magic "MRCI", version u16`, the sun keys (a count u32, then 3 × f32 each),
    /// the captures (a count u32, then each: index u32, position and box centre 3 × f64 each,
    /// half extents 3 × f32, rotation x, y, z, w f32, blend f32, face size u32, encoding u8 (0
    /// halves, 1 BC6H), relit u8, base asset u128, then a relit capture's key assets u128 each,
    /// as many as the sun keys).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(MAGIC);
        out.extend(STREAMED_CAPTURES_VERSION.to_le_bytes());
        out.extend((self.sun_keys.len() as u32).to_le_bytes());
        for k in &self.sun_keys {
            for v in [k.x, k.y, k.z] {
                out.extend(v.to_le_bytes());
            }
        }
        out.extend((self.captures.len() as u32).to_le_bytes());
        for c in &self.captures {
            let d = &c.desc;
            out.extend(c.index.to_le_bytes());
            put_pos(&mut out, d.position);
            put_pos(&mut out, d.bounds.centre);
            let (h, r) = (d.bounds.half_extents, d.bounds.rotation);
            for v in [h.x, h.y, h.z, r.x, r.y, r.z, r.w, d.blend_m] {
                out.extend(v.to_le_bytes());
            }
            out.extend(d.face_size.to_le_bytes());
            out.push(c.encoding.byte());
            out.push(u8::from(c.relit));
            out.extend(c.base_asset.to_le_bytes());
            for a in &c.key_assets {
                out.extend(a.to_le_bytes());
            }
        }
        out
    }

    /// Reads [`Self::encode`] and checks it ([`Self::check`]); never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, LightingError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != MAGIC || u16::from_le_bytes(r.array()?) != STREAMED_CAPTURES_VERSION {
            return Err(bad("not a reflection capture index of this version"));
        }
        let keys = r.count(12, MAX_SUN_KEYS as u32)?;
        let mut sun_keys = Vec::with_capacity(keys);
        for _ in 0..keys {
            sun_keys.push(Vec3::new(r.f32()?, r.f32()?, r.f32()?));
        }
        let count = r.count(CAPTURE_BYTES, MAX_CELL_CAPTURES)?;
        let mut captures = Vec::with_capacity(count);
        for _ in 0..count {
            let index = r.u32()?;
            let position = r.pos()?;
            let centre = r.pos()?;
            let mut f = [0.0f32; 8];
            for v in &mut f {
                *v = r.f32()?;
            }
            let face_size = r.u32()?;
            let encoding =
                CaptureEncoding::from_byte(r.u8()?).ok_or_else(|| bad("an unknown encoding"))?;
            let relit = match r.u8()? {
                0 => false,
                1 => true,
                _ => return Err(bad("a flag is not 0 or 1")),
            };
            let base_asset = r.u128()?;
            let mut key_assets = Vec::new();
            if relit {
                for _ in 0..keys {
                    key_assets.push(r.u128()?);
                }
            }
            captures.push(StreamedCapture {
                index,
                desc: CaptureDesc {
                    position,
                    bounds: CaptureBox {
                        centre,
                        half_extents: Vec3::new(f[0], f[1], f[2]),
                        rotation: Quat {
                            x: f[3],
                            y: f[4],
                            z: f[5],
                            w: f[6],
                        },
                    },
                    blend_m: f[7],
                    face_size,
                },
                encoding,
                relit,
                base_asset,
                key_assets,
            });
        }
        if r.at != bytes.len() {
            return Err(bad("trailing bytes"));
        }
        let out = Self { sun_keys, captures };
        out.check()?;
        Ok(out)
    }

    /// Why `part` is not the base part of `capture` (`key` `None`) or its part for sun key
    /// `key`, if it is not: another description or encoding, terms where none belong, or a
    /// base without its fixed terms.
    pub fn check_part(
        capture: &StreamedCapture,
        key: Option<usize>,
        part: &ReflectionCapture,
    ) -> Result<(), LightingError> {
        if part.desc != capture.desc || part.encoding() != capture.encoding {
            return Err(bad("a part is not of its capture"));
        }
        let ok = match (key, part.terms()) {
            (Some(_), None) => true,
            (Some(_), Some(_)) => false,
            (None, None) => !capture.relit,
            (None, Some(t)) => {
                capture.relit && t.sun_keys.is_empty() && t.terms.len() == FIXED_TERMS
            }
        };
        if ok {
            Ok(())
        } else {
            Err(bad("a part's terms are not its capture's"))
        }
    }
}

/// A baked capture's parts: its base (its own mips and, when it has light terms, the three
/// fixed terms with no sun key) and each sun key's term, in its keys' order.
pub fn split_capture(capture: &ReflectionCapture) -> (ReflectionCapture, Vec<ReflectionCapture>) {
    let Some(terms) = capture.terms() else {
        return (capture.clone(), Vec::new());
    };
    let base = capture
        .without_terms()
        .with_terms(CaptureTerms {
            bake_light: terms.bake_light,
            sun_keys: Vec::new(),
            terms: terms.terms[..FIXED_TERMS].to_vec(),
        })
        .expect("the fixed terms of a capture's own terms match it");
    (base, terms.terms[FIXED_TERMS..].to_vec())
}

/// A capture from its base part and the sun terms of the keys given (each key's unit direction
/// toward the sun and its term): the light terms are the base's fixed terms then those keys'.
/// A base without terms takes no keys.
pub fn assemble_capture(
    base: &ReflectionCapture,
    keys: &[(Vec3, ReflectionCapture)],
) -> Result<ReflectionCapture, LightingError> {
    let Some(fixed) = base.terms() else {
        return if keys.is_empty() {
            Ok(base.clone())
        } else {
            Err(LightingError::BadCapture(
                "sun terms for a capture without light terms".into(),
            ))
        };
    };
    if fixed.terms.len() < FIXED_TERMS {
        return Err(LightingError::BadCapture(
            "a base part without its fixed terms".into(),
        ));
    }
    let mut terms = fixed.terms[..FIXED_TERMS].to_vec();
    terms.extend(keys.iter().map(|(_, t)| t.clone()));
    base.without_terms().with_terms(CaptureTerms {
        bake_light: fixed.bake_light,
        sun_keys: keys.iter().map(|(k, _)| *k).collect(),
        terms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::captures::CaptureLight;

    fn desc() -> CaptureDesc {
        CaptureDesc::new(
            WorldPos(DVec3::new(10.0, 1.5, -3.0)),
            CaptureBox::axis_aligned(
                WorldPos(DVec3::new(10.0, 2.0, -3.0)),
                Vec3::new(4.0, 2.0, 3.0),
            ),
        )
        .with_face_size(8)
    }

    /// A capture of halves whose texels follow `f(term, mip, texel)`.
    fn image(f: impl Fn(usize, usize) -> [f32; 3]) -> ReflectionCapture {
        let d = desc();
        let levels = (0..d.mips())
            .map(|m| {
                let s = (d.face_size >> m) as usize;
                (0..6 * s * s).map(|i| f(m as usize, i)).collect()
            })
            .collect();
        ReflectionCapture::from_levels(d, levels).unwrap()
    }

    fn suns() -> Vec<Vec3> {
        [
            (0.9, 0.3, 0.1),
            (0.0, 1.0, 0.2),
            (-0.9, 0.3, 0.1),
            (-0.5, -0.4, 0.0),
        ]
        .iter()
        .map(|(x, y, z)| Vec3::new(*x, *y, *z).normalize_or_zero())
        .collect()
    }

    fn relit_capture() -> ReflectionCapture {
        let keys = suns();
        let terms = (0..FIXED_TERMS + keys.len())
            .map(|t| image(|m, i| [(t + 1) as f32 * 0.1, (i % 7) as f32 * 0.05, m as f32 * 0.2]))
            .collect();
        image(|_, i| [0.5, (i % 3) as f32, 0.25])
            .with_terms(CaptureTerms {
                bake_light: CaptureLight {
                    sun_direction: Some(keys[1] * -1.0),
                    sun: [5.0; 3],
                    sky: [0.3, 0.4, 0.6],
                    sky_lower: [0.05; 3],
                },
                sun_keys: keys,
                terms,
            })
            .unwrap()
    }

    fn index() -> StreamedCaptures {
        StreamedCaptures {
            sun_keys: suns(),
            captures: vec![
                StreamedCapture {
                    index: 0,
                    desc: desc(),
                    encoding: CaptureEncoding::Half,
                    relit: true,
                    base_asset: 0x11,
                    key_assets: vec![0x21, 0x22, 0x23, 0x24],
                },
                StreamedCapture {
                    index: 3,
                    desc: desc().with_blend(0.25),
                    encoding: CaptureEncoding::Half,
                    relit: false,
                    base_asset: 0x12,
                    key_assets: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn the_index_reads_back_and_refuses_damage() {
        let i = index();
        i.check().unwrap();
        let bytes = i.encode();
        assert_eq!(StreamedCaptures::decode(&bytes).unwrap(), i);
        assert_eq!(StreamedCaptures::decode(&bytes).unwrap().encode(), bytes);
        for cut in 0..bytes.len() {
            assert!(StreamedCaptures::decode(&bytes[..cut]).is_err(), "{cut}");
        }
        let mut long = bytes.clone();
        long.push(0);
        assert!(StreamedCaptures::decode(&long).is_err());
        // Every single-byte change either fails or decodes to a checked index.
        for at in 0..bytes.len() {
            for flip in [1u8, 0x80] {
                let mut b = bytes.clone();
                b[at] ^= flip;
                if let Ok(d) = StreamedCaptures::decode(&b) {
                    d.check().unwrap();
                }
            }
        }
        // Breaking the rules is refused.
        let mut bad = index();
        bad.captures[1].index = 0;
        assert!(bad.check().is_err());
        let mut bad = index();
        bad.captures[0].key_assets.pop();
        assert!(bad.check().is_err());
        let mut bad = index();
        bad.captures[1].desc.face_size = 16;
        assert!(bad.check().is_err());
        let mut bad = index();
        bad.captures[0].relit = false;
        bad.captures[0].key_assets.clear();
        assert!(bad.check().is_err(), "keys with no relit capture");
        bad.sun_keys.clear();
        bad.check().unwrap();
    }

    #[test]
    fn split_then_assemble_is_the_capture() {
        let c = relit_capture();
        let (base, keys) = split_capture(&c);
        assert_eq!(keys.len(), suns().len());
        let i = index();
        StreamedCaptures::check_part(&i.captures[0], None, &base).unwrap();
        for (k, part) in keys.iter().enumerate() {
            StreamedCaptures::check_part(&i.captures[0], Some(k), part).unwrap();
            // A part goes through its bytes.
            let read = ReflectionCapture::from_bytes(&part.to_bytes()).unwrap();
            assert_eq!(&read, part);
        }
        let base = ReflectionCapture::from_bytes(&base.to_bytes()).unwrap();
        assert!(StreamedCaptures::check_part(&i.captures[0], Some(0), &base).is_err());
        let all: Vec<(Vec3, ReflectionCapture)> = suns().into_iter().zip(keys).collect();
        let back = assemble_capture(&base, &all).unwrap();
        assert_eq!(back, c);
        assert_eq!(back.to_bytes(), c.to_bytes());
        // A capture without terms is its own base.
        let plain = c.without_terms();
        let (b, k) = split_capture(&plain);
        assert!(k.is_empty() && b == plain);
        assert_eq!(assemble_capture(&b, &[]).unwrap(), plain);
        assert!(assemble_capture(&b, &all[..1]).is_err());
        assert!(StreamedCaptures::check_part(&i.captures[0], None, &plain).is_err());
        StreamedCaptures::check_part(&i.captures[1], None, &plain.clone()).unwrap_err();
    }

    #[test]
    fn the_pairs_terms_relight_as_every_term() {
        let c = relit_capture();
        let (base, keys) = split_capture(&c);
        let dirs = suns();
        // Suns between each pair of neighbouring day keys, and on a key.
        let between = [
            (dirs[0] + dirs[1]).normalize_or_zero(),
            (dirs[0] * 0.8 + dirs[1] * 0.2).normalize_or_zero(),
            (dirs[1] + dirs[2] * 0.4).normalize_or_zero(),
            dirs[2],
        ];
        for to_sun in between {
            let light = CaptureLight {
                sun_direction: Some(to_sun * -1.0),
                sun: [7.0, 6.0, 5.0],
                sky: [0.5, 0.4, 0.3],
                sky_lower: [0.1; 3],
            };
            let pair: Vec<usize> = crate::captures::sun_key_shares(&dirs, to_sun)
                .iter()
                .map(|(k, _)| *k)
                .collect();
            let held: Vec<(Vec3, ReflectionCapture)> =
                pair.iter().map(|k| (dirs[*k], keys[*k].clone())).collect();
            let partial = assemble_capture(&base, &held).unwrap();
            let a = partial.relit(&light).unwrap();
            let b = c.relit(&light).unwrap();
            for m in 0..c.mips() {
                for (x, y) in a.level(m).iter().zip(b.level(m)) {
                    for ch in 0..3 {
                        // The same terms summed with zeros left out: within a half's rounding.
                        assert!(
                            (x[ch] - y[ch]).abs() <= y[ch].abs() / 1024.0 + 1e-6,
                            "{pair:?} mip {m}: {x:?} {y:?}"
                        );
                    }
                }
            }
        }
    }
}
