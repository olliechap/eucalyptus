//! The `static_lighting` cell payload (`MSLG`, LGT-22): a cell's static lights and its authored
//! reflection captures, as the level cook writes them beside the cell's entities and the cell
//! bake reads them.
//!
//! Lights are in the light components' own units: a point light's luminous power in lumens, an
//! area light's luminance in nits, each with its linear colour scaled to luminance 1
//! ([`LightCommon::linear_color`]). Spot lights are not here: the bake's tracer has no cone yet.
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

use euc_lighting::captures::{CaptureBox, CaptureDesc};
use euc_lighting::components::{AreaLight, AreaShape, LightCommon, PointLight};
use euc_lighting::units;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_world::payload_kind_hash;

use crate::scene::{Reader, Writer};
use crate::BakeError;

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
    /// A point light entity's light.
    pub fn point(position: WorldPos, common: &LightCommon, light: &PointLight) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            color: common.linear_color(),
            intensity: light.intensity_lm,
            shape: StaticLightShape::Point,
            two_sided: false,
        }
    }

    /// An area light entity's light.
    pub fn area(
        position: WorldPos,
        rotation: Quat,
        common: &LightCommon,
        light: &AreaLight,
    ) -> Self {
        Self {
            position,
            rotation,
            color: common.linear_color(),
            intensity: light.luminance_nits,
            shape: match light.shape {
                AreaShape::Rect { width, height } => StaticLightShape::Rect { width, height },
                AreaShape::Disc { radius } => StaticLightShape::Disc { radius },
            },
            two_sided: light.two_sided,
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
            _ => units::area_lumens(self.intensity, self.area_m2(), self.two_sided),
        }
    }

    fn check(&self) -> Result<(), String> {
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

/// A cell's static lights and authored reflection captures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaticLighting {
    pub lights: Vec<StaticLight>,
    pub captures: Vec<CaptureDesc>,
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
    pub fn new(mut lights: Vec<StaticLight>, captures: Vec<CaptureDesc>) -> Self {
        order(&mut lights);
        Self { lights, captures }
    }

    /// Why this cannot be written, if it cannot.
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: String| Err(BakeError::BadScene(format!("static lighting: {why}")));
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
            if let Err(e) = capture.check() {
                return bad(e.to_string());
            }
        }
        Ok(())
    }

    /// The payload's bytes.
    pub fn encode(&self) -> Result<Vec<u8>, BakeError> {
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
            for p in [c.position, c.bounds.centre] {
                for v in [p.0.x, p.0.y, p.0.z] {
                    w.0.extend_from_slice(&v.to_le_bytes());
                }
            }
            let (h, r) = (c.bounds.half_extents, c.bounds.rotation);
            for v in [h.x, h.y, h.z, r.x, r.y, r.z, r.w, c.blend_m] {
                w.f32(v);
            }
            w.u32(c.face_size);
        }
        Ok(w.0)
    }

    /// Reads [`Self::encode`]. Never panics, whatever the bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let mut r = Reader { bytes, at: 0 };
        let not = |why: &str| BakeError::BadScene(format!("static lighting: {why}"));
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
            out.captures.push(CaptureDesc {
                position,
                bounds: CaptureBox {
                    centre,
                    half_extents,
                    rotation,
                },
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
