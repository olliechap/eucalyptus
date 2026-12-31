//! The `static_lighting` cell payload (`MSLG`, LGT-22): a cell's static lights and its authored
//! reflection captures, as `eucalyptus-cook world hlod` writes them (LGT-68) and the light bake
//! (`euc_lighting_bake`) reads them. This crate names no lighting type: a payload holds plain
//! numbers.
//!
//! Lights are in the light components' own units: a point light's luminous power in lumens, an
//! area light's luminance in nits, each with its linear colour scaled to luminance 1
//! ([`StaticLight::unit_color`]). Spot lights are not here: the bake's tracer has no cone yet.
//!
//! Layout, version 1, little-endian:
//!
//! ```text
//!  0  magic "MSLG", version u16, zero u16
//!  8  light count u32, capture count u32
//! 16  lights, 68 bytes each:
//!       position 3 × f64, rotation 4 × f32 (x, y, z, w), colour 3 × f32, intensity f32,
//!       shape u8 (0 point, 1 rectangle, 2 disc), two-sided u8, zero u16, size 2 × f32
//!       (a rectangle's width and height, a disc's radius and 0, a point's 0 and 0)
//!     captures, 84 bytes each:
//!       position 3 × f64, box centre 3 × f64, half extents 3 × f32, rotation 4 × f32,
//!       blend f32, face size u32
//! ```
//!
//! A payload has one valid encoding: lights brightest first (by luminous power, an area light's
//! from its luminance and area), ties by their bytes, so the bake's first point lights, which
//! get the shadow mask's channels, are the brightest; captures in the order given.
//! [`StaticLighting::decode`] refuses anything else without panicking.

use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};

use crate::{payload_kind_hash, InteriorId, WorldError};

/// The payload kind's name.
pub const STATIC_LIGHTING_NAME: &str = "static_lighting";
/// The payload kind, as the manifest stores it.
pub const STATIC_LIGHTING_KIND: u64 = payload_kind_hash(STATIC_LIGHTING_NAME);
pub const STATIC_LIGHTING_MAGIC: [u8; 4] = *b"MSLG";
pub const STATIC_LIGHTING_VERSION: u16 = 1;
/// Most lights, and most captures, in one payload.
pub const MAX_STATIC_LIGHTS: u32 = 1 << 16;

const HEADER_LEN: usize = 16;
const LIGHT_LEN: usize = 68;
const CAPTURE_LEN: usize = 84;
/// A capture's face, in texels: a power of two in this range.
const CAPTURE_FACE: std::ops::RangeInclusive<u32> = 8..=1024;

/// The shape of a [`StaticLight`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StaticLightShape {
    Point,
    /// In the light's local XY plane, centred on it: `width` along X, `height` along Y.
    Rect {
        width: f32,
        height: f32,
    },
    Disc {
        radius: f32,
    },
}

/// One static light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticLight {
    pub position: WorldPos,
    /// A unit quaternion. An area light shines along its local −Z.
    pub rotation: Quat,
    /// Linear colour, luminance 1.
    pub color: [f32; 3],
    /// Lumens for a point light, nits for an area light.
    pub intensity: f32,
    pub shape: StaticLightShape,
    /// An area light that emits from both faces.
    pub two_sided: bool,
}

impl StaticLight {
    /// `rgb`, linear, scaled to luminance 1 (Rec. 709), so that intensity alone sets brightness;
    /// black stays black.
    pub fn unit_color(rgb: [f32; 3]) -> [f32; 3] {
        let luminance = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        if luminance <= 1e-6 {
            [0.0; 3]
        } else {
            rgb.map(|c| c.max(0.0) / luminance)
        }
    }

    /// The light's emitting area in m², 0 for a point light.
    pub fn area_m2(&self) -> f32 {
        match self.shape {
            StaticLightShape::Point => 0.0,
            StaticLightShape::Rect { width, height } => width * height,
            StaticLightShape::Disc { radius } => std::f32::consts::PI * radius * radius,
        }
    }

    /// Luminous power in lumens: what orders a payload's lights.
    pub fn lumens(&self) -> f32 {
        match self.shape {
            StaticLightShape::Point => self.intensity,
            _ => {
                let sides = if self.two_sided { 2.0 } else { 1.0 };
                std::f32::consts::PI * self.intensity * self.area_m2() * sides
            }
        }
    }

    /// Why no payload may hold this light, if none may.
    pub fn check(&self) -> Result<(), String> {
        let p = self.position.0;
        if ![p.x, p.y, p.z].iter().all(|v| v.is_finite()) {
            return Err("a light's position is not finite".into());
        }
        let q = self.rotation;
        let len2 = q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w;
        if !len2.is_finite() || (len2 - 1.0).abs() > 2e-3 {
            return Err("a light's rotation is not a unit quaternion".into());
        }
        if !self.color.iter().all(|c| c.is_finite() && *c >= 0.0) {
            return Err("a light's colour is not finite and positive".into());
        }
        if !(self.intensity.is_finite() && self.intensity >= 0.0) {
            return Err("a light's intensity is not finite and positive".into());
        }
        let size_ok = |v: f32| v.is_finite() && v > 0.0;
        let ok = match self.shape {
            StaticLightShape::Point => true,
            StaticLightShape::Rect { width, height } => size_ok(width) && size_ok(height),
            StaticLightShape::Disc { radius } => size_ok(radius),
        };
        if !ok {
            return Err("an area light's size must be positive".into());
        }
        Ok(())
    }

    fn encode_into(&self, w: &mut Writer) {
        let p = self.position.0;
        for v in [p.x, p.y, p.z] {
            w.0.extend_from_slice(&v.to_le_bytes());
        }
        let q = self.rotation;
        for v in [q.x, q.y, q.z, q.w] {
            w.f32(v);
        }
        w.v3(self.color);
        w.f32(self.intensity);
        let (shape, size) = match self.shape {
            StaticLightShape::Point => (0u8, [0.0, 0.0]),
            StaticLightShape::Rect { width, height } => (1, [width, height]),
            StaticLightShape::Disc { radius } => (2, [radius, 0.0]),
        };
        w.0.push(shape);
        w.0.push(u8::from(self.two_sided));
        w.0.extend_from_slice(&[0, 0]);
        w.f32(size[0]);
        w.f32(size[1]);
    }

    fn bytes(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(LIGHT_LEN));
        self.encode_into(&mut w);
        w.0
    }
}

/// A reflection capture as its level places it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticCapture {
    /// Where it is seen from.
    pub position: WorldPos,
    /// The middle of its box.
    pub centre: WorldPos,
    pub half_extents: Vec3,
    /// The box's; a unit quaternion.
    pub rotation: Quat,
    /// How far inside of the box its weight reaches 1.
    pub blend_m: f32,
    /// Its face's texels: a power of two from 8 to 1024.
    pub face_size: u32,
}

impl StaticCapture {
    /// Why no payload may hold this capture, if none may.
    pub fn check(&self) -> Result<(), String> {
        if !self.face_size.is_power_of_two() || !CAPTURE_FACE.contains(&self.face_size) {
            return Err("a capture's face size must be a power of two from 8 to 1024".into());
        }
        let h = self.half_extents;
        if ![h.x, h.y, h.z].iter().all(|v| v.is_finite() && *v > 0.0) {
            return Err("the half extents of a capture's box must be positive".into());
        }
        if !(self.blend_m.is_finite() && self.blend_m >= 0.0) {
            return Err("a capture's blend margin must be 0 or more".into());
        }
        let finite = |p: WorldPos| [p.0.x, p.0.y, p.0.z].iter().all(|v| v.is_finite());
        if !finite(self.position) || !finite(self.centre) {
            return Err("the position of a capture or of its box is not finite".into());
        }
        if !self.rotation.is_normalized() {
            return Err("the rotation of a capture's box is not a unit quaternion".into());
        }
        Ok(())
    }
}

/// A cell's static lights and authored reflection captures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaticLighting {
    pub lights: Vec<StaticLight>,
    pub captures: Vec<StaticCapture>,
}

/// The smallest room, by volume, that holds `position`; the lower id among equals. The world cook
/// puts a light in the payload of this room's host cell, and in that of the leaf cell under it
/// where there is no such room.
pub fn room_of(
    position: WorldPos,
    rooms: impl IntoIterator<Item = (InteriorId, DAabb)>,
) -> Option<InteriorId> {
    let volume = |bounds: &DAabb| {
        let size = bounds.size();
        size.x * size.y * size.z
    };
    rooms
        .into_iter()
        .filter(|(_, bounds)| bounds.contains_point(position))
        .min_by(|a, b| {
            volume(&a.1)
                .total_cmp(&volume(&b.1))
                .then_with(|| a.0.cmp(&b.0))
        })
        .map(|(id, _)| id)
}

/// Brightest first, then by bytes: the payload's one order.
fn order(lights: &mut [StaticLight]) {
    lights.sort_by(|a, b| {
        b.lumens()
            .total_cmp(&a.lumens())
            .then_with(|| a.bytes().cmp(&b.bytes()))
    });
}

impl StaticLighting {
    /// The lights in the payload's order, brightest first; the captures as given.
    pub fn new(mut lights: Vec<StaticLight>, captures: Vec<StaticCapture>) -> Self {
        order(&mut lights);
        Self { lights, captures }
    }

    /// Why this cannot be written, if it cannot.
    pub fn check(&self) -> Result<(), WorldError> {
        let bad = |why: String| Err(WorldError::BadStaticLighting(why));
        if self.lights.len() > MAX_STATIC_LIGHTS as usize
            || self.captures.len() > MAX_STATIC_LIGHTS as usize
        {
            return bad(format!("at most {MAX_STATIC_LIGHTS} lights and captures"));
        }
        for light in &self.lights {
            if let Err(why) = light.check() {
                return bad(why);
            }
        }
        let mut ordered = self.lights.clone();
        order(&mut ordered);
        if ordered != self.lights {
            return bad("the lights are not brightest first".into());
        }
        for capture in &self.captures {
            if let Err(why) = capture.check() {
                return bad(why);
            }
        }
        Ok(())
    }

    /// The payload's bytes.
    pub fn encode(&self) -> Result<Vec<u8>, WorldError> {
        self.check()?;
        let mut w = Writer(Vec::with_capacity(
            HEADER_LEN + LIGHT_LEN * self.lights.len() + CAPTURE_LEN * self.captures.len(),
        ));
        w.0.extend_from_slice(&STATIC_LIGHTING_MAGIC);
        w.0.extend_from_slice(&STATIC_LIGHTING_VERSION.to_le_bytes());
        w.0.extend_from_slice(&[0, 0]);
        w.u32(self.lights.len() as u32);
        w.u32(self.captures.len() as u32);
        for light in &self.lights {
            light.encode_into(&mut w);
        }
        for c in &self.captures {
            for p in [c.position, c.centre] {
                for v in [p.0.x, p.0.y, p.0.z] {
                    w.0.extend_from_slice(&v.to_le_bytes());
                }
            }
            let (h, r) = (c.half_extents, c.rotation);
            for v in [h.x, h.y, h.z, r.x, r.y, r.z, r.w, c.blend_m] {
                w.f32(v);
            }
            w.u32(c.face_size);
        }
        Ok(w.0)
    }

    /// Reads [`Self::encode`]. Never panics, whatever the bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, WorldError> {
        let mut r = Reader { bytes, at: 0 };
        let not = |why: &str| WorldError::BadStaticLighting(why.to_string());
        if r.take(4)? != STATIC_LIGHTING_MAGIC {
            return Err(not("not a static lighting payload"));
        }
        if u16::from_le_bytes(r.array()?) != STATIC_LIGHTING_VERSION {
            return Err(not("written by another version"));
        }
        if r.array::<2>()? != [0, 0] {
            return Err(not("a reserved field is not zero"));
        }
        let (lights, captures) = (r.u32()? as usize, r.u32()? as usize);
        let need = lights
            .checked_mul(LIGHT_LEN)
            .zip(captures.checked_mul(CAPTURE_LEN))
            .and_then(|(a, b)| a.checked_add(b))
            .and_then(|n| n.checked_add(HEADER_LEN));
        if need != Some(bytes.len()) {
            return Err(not("the counts do not match the length"));
        }
        let mut out = Self::default();
        for _ in 0..lights {
            let position = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
            let rotation = Quat {
                x: r.f32()?,
                y: r.f32()?,
                z: r.f32()?,
                w: r.f32()?,
            };
            let color = r.v3()?;
            let intensity = r.f32()?;
            let [shape, two_sided, z0, z1] = r.array::<4>()?;
            let size = [r.f32()?, r.f32()?];
            if z0 != 0 || z1 != 0 || two_sided > 1 {
                return Err(not("a light's flags are not valid"));
            }
            let shape = match (shape, size) {
                (0, [0.0, 0.0]) => StaticLightShape::Point,
                (1, [width, height]) => StaticLightShape::Rect { width, height },
                (2, [radius, 0.0]) => StaticLightShape::Disc { radius },
                _ => return Err(not("a light's shape is not valid")),
            };
            out.lights.push(StaticLight {
                position,
                rotation,
                color,
                intensity,
                shape,
                two_sided: two_sided == 1,
            });
        }
        for _ in 0..captures {
            let position = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
            let centre = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
            let half_extents = Vec3::new(r.f32()?, r.f32()?, r.f32()?);
            let rotation = Quat {
                x: r.f32()?,
                y: r.f32()?,
                z: r.f32()?,
                w: r.f32()?,
            };
            let blend_m = r.f32()?;
            let face_size = r.u32()?;
            out.captures.push(StaticCapture {
                position,
                centre,
                half_extents,
                rotation,
                blend_m,
                face_size,
            });
        }
        out.check()?;
        // Bit-identical round trip: `-0.0` and `0.0` compare equal above, so compare bytes.
        if out.encode()? != bytes {
            return Err(not("not the payload's one encoding"));
        }
        Ok(out)
    }
}

/// Little-endian bytes being written.
struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn v3(&mut self, v: [f32; 3]) {
        for c in v {
            self.f32(c);
        }
    }
}

/// Little-endian bytes being read.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WorldError> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.bytes.len());
        let end =
            end.ok_or_else(|| WorldError::BadStaticLighting("the bytes are truncated".into()))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], WorldError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn u32(&mut self) -> Result<u32, WorldError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Result<f32, WorldError> {
        Ok(f32::from_le_bytes(self.array()?))
    }
    fn f64(&mut self) -> Result<f64, WorldError> {
        Ok(f64::from_le_bytes(self.array()?))
    }
    fn v3(&mut self) -> Result<[f32; 3], WorldError> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lamp() -> StaticLight {
        StaticLight {
            position: WorldPos(DVec3::new(1.0, 2.0, 3.0)),
            rotation: Quat::IDENTITY,
            color: [1.0, 0.5, 0.25],
            intensity: 800.0,
            shape: StaticLightShape::Point,
            two_sided: false,
        }
    }

    fn capture() -> StaticCapture {
        StaticCapture {
            position: WorldPos(DVec3::new(1.0, 2.0, 3.0)),
            centre: WorldPos(DVec3::new(1.0, 2.5, 3.0)),
            half_extents: Vec3::new(3.0, 1.5, 2.0),
            rotation: Quat::IDENTITY,
            blend_m: 0.5,
            face_size: 128,
        }
    }

    /// The payload's bytes field by field, as the head of this file lays them out.
    #[test]
    fn a_light_is_in_the_smallest_room_round_it() {
        let at = |x: f64| WorldPos(DVec3::new(x, 1.0, 1.0));
        let room = |id: u32, low: f64, high: f64| {
            let bounds = DAabb {
                min: WorldPos(DVec3::new(low, 0.0, 0.0)),
                max: WorldPos(DVec3::new(high, 3.0, 3.0)),
            };
            (InteriorId(id), bounds)
        };
        // A flat, a cupboard in it, and two rooms of one size over each other.
        let rooms = [
            room(1, 0.0, 10.0),
            room(5, 2.0, 3.0),
            room(9, 20.0, 24.0),
            room(8, 20.0, 24.0),
        ];
        let found = |x: f64| room_of(at(x), rooms).map(|id| id.0);
        assert_eq!(found(5.0), Some(1));
        assert_eq!(found(2.5), Some(5));
        assert_eq!(found(22.0), Some(8));
        // A point in a wall is in the room; one outside is in none.
        assert_eq!(found(10.0), Some(1));
        assert_eq!(found(3.0), Some(5));
        assert_eq!((found(10.01), found(-0.01)), (None, None));
        assert_eq!(room_of(at(5.0), []), None);
    }

    #[test]
    fn the_bytes_are_the_layouts() {
        let panel = StaticLight {
            rotation: Quat {
                x: 0.0,
                y: 0.6,
                z: 0.0,
                w: 0.8,
            },
            intensity: 3000.0,
            shape: StaticLightShape::Rect {
                width: 1.25,
                height: 0.5,
            },
            two_sided: true,
            ..lamp()
        };
        let disc = StaticLight {
            intensity: 1.0,
            shape: StaticLightShape::Disc { radius: 0.25 },
            ..lamp()
        };
        // 0.6 lm, 800 lm and 11,781 lm.
        let lighting = StaticLighting::new(vec![disc, lamp(), panel], vec![capture()]);
        assert_eq!(lighting.lights, [panel, lamp(), disc]);

        let mut want: Vec<u8> = b"MSLG\x01\0\0\0\x03\0\0\0\x01\0\0\0".to_vec();
        let doubles = |out: &mut Vec<u8>, all: &[f64]| {
            all.iter().for_each(|v| out.extend(v.to_le_bytes()));
        };
        let singles = |out: &mut Vec<u8>, all: &[f32]| {
            all.iter().for_each(|v| out.extend(v.to_le_bytes()));
        };
        for (turn, nits, shape, sides, size) in [
            ([0.0, 0.6, 0.0, 0.8], 3000.0, 1, 1, [1.25, 0.5]),
            ([0.0, 0.0, 0.0, 1.0], 800.0, 0, 0, [0.0, 0.0]),
            ([0.0, 0.0, 0.0, 1.0], 1.0, 2, 0, [0.25, 0.0]),
        ] {
            doubles(&mut want, &[1.0, 2.0, 3.0]);
            singles(&mut want, &turn);
            singles(&mut want, &[1.0, 0.5, 0.25, nits]);
            want.extend([shape, sides, 0, 0]);
            singles(&mut want, &size);
        }
        doubles(&mut want, &[1.0, 2.0, 3.0, 1.0, 2.5, 3.0]);
        singles(&mut want, &[3.0, 1.5, 2.0, 0.0, 0.0, 0.0, 1.0, 0.5]);
        want.extend(128u32.to_le_bytes());

        assert_eq!(want.len(), HEADER_LEN + 3 * LIGHT_LEN + CAPTURE_LEN);
        assert_eq!(lighting.encode().unwrap(), want);
        assert_eq!(StaticLighting::decode(&want).unwrap(), lighting);
    }

    #[test]
    fn refuses_what_no_payload_may_hold() {
        let refused = |lights: Vec<StaticLight>, captures: Vec<StaticCapture>| {
            StaticLighting::new(lights, captures).encode().is_err()
        };
        assert!(!refused(vec![lamp()], vec![capture()]));
        for edit in [
            (|l| l.intensity = f32::NAN) as fn(&mut StaticLight),
            |l| l.intensity = -1.0,
            |l| l.position.0.y = f64::INFINITY,
            |l| l.rotation.w = 0.5,
            |l| l.color[1] = -0.1,
            |l| l.shape = StaticLightShape::Disc { radius: 0.0 },
        ] {
            let mut light = lamp();
            edit(&mut light);
            assert!(refused(vec![light], Vec::new()), "{light:?}");
        }
    }
}
