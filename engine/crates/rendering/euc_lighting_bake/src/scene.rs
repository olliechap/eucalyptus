//! What a bake sees: [`BakeScene`], static triangles with Lambertian materials, a two-hemisphere
//! sky, a sun and point lights, and its byte encoding (the cook step's `scene` input).

use euc_math::{DVec3, WorldPos};

use crate::BakeError;

pub(crate) type V3 = [f32; 3];

/// Most triangles in a scene.
pub const MAX_TRIANGLES: u32 = 1 << 24;
/// Most materials in a scene.
pub const MAX_MATERIALS: u32 = 1 << 16;
/// Most point lights in a scene.
pub const MAX_POINT_LIGHTS: u32 = 1 << 10;

const SCENE_MAGIC: [u8; 4] = *b"MBKS";
const SCENE_VERSION: u16 = 1;
const ONE_SIDED: u8 = 1;

/// A Lambertian surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakeMaterial {
    /// Linear diffuse reflectance per channel, 0 to 1.
    pub albedo: V3,
    /// Emitted radiance in nits, the same from both sides.
    pub emission: V3,
    /// A one-sided surface is the outside of something solid: a probe whose rays hit its back
    /// (against its counter-clockwise winding) is inside geometry and is marked invalid. Both
    /// sides are lit and seen either way.
    pub one_sided: bool,
}

impl BakeMaterial {
    pub fn diffuse(albedo: V3) -> Self {
        Self {
            albedo,
            emission: [0.0; 3],
            one_sided: false,
        }
    }

    pub fn emissive(emission: V3) -> Self {
        Self {
            albedo: [0.0; 3],
            emission,
            one_sided: false,
        }
    }

    /// The same material, one-sided.
    pub fn solid(self) -> Self {
        Self {
            one_sided: true,
            ..self
        }
    }
}

/// A directional light, a delta light as the reference has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakeSun {
    /// Unit direction toward the sun.
    pub direction: V3,
    /// Illuminance on a surface facing the sun, per channel, in lux.
    pub illuminance: V3,
}

/// A point light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakePoint {
    pub position: V3,
    /// Luminous intensity per channel, in candela.
    pub intensity: V3,
}

/// The static scene a bake traces. Positions are `f32` metres relative to `origin`, so a cell
/// far from the world origin keeps its precision: put `origin` near the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct BakeScene {
    pub origin: WorldPos,
    /// Three corners per triangle; counter-clockwise seen from the front.
    pub triangles: Vec<[V3; 3]>,
    /// The material of each triangle.
    pub triangle_material: Vec<u32>,
    pub materials: Vec<BakeMaterial>,
    /// Radiance of the sky above the horizon (+y), in nits, as `SkyLight`'s upper hemisphere.
    pub sky_upper: V3,
    /// Radiance of the sky below the horizon, in nits.
    pub sky_lower: V3,
    pub sun: Option<BakeSun>,
    pub points: Vec<BakePoint>,
}

impl Default for BakeScene {
    fn default() -> Self {
        Self::new(WorldPos::ORIGIN)
    }
}

impl BakeScene {
    /// An empty, black scene around `origin`.
    pub fn new(origin: WorldPos) -> Self {
        Self {
            origin,
            triangles: Vec::new(),
            triangle_material: Vec::new(),
            materials: Vec::new(),
            sky_upper: [0.0; 3],
            sky_lower: [0.0; 3],
            sun: None,
            points: Vec::new(),
        }
    }

    /// A sky of one radiance in every direction.
    pub fn with_sky(mut self, radiance: V3) -> Self {
        self.sky_upper = radiance;
        self.sky_lower = radiance;
        self
    }

    pub fn material(&mut self, material: BakeMaterial) -> u32 {
        self.materials.push(material);
        self.materials.len() as u32 - 1
    }

    pub fn triangle(&mut self, corners: [V3; 3], material: u32) {
        self.triangles.push(corners);
        self.triangle_material.push(material);
    }

    /// Two triangles, corners in order round the quad.
    pub fn quad(&mut self, corners: [V3; 4], material: u32) {
        let [a, b, c, d] = corners;
        self.triangle([a, b, c], material);
        self.triangle([a, c, d], material);
    }

    /// An axis-aligned box, every face wound to face out.
    pub fn cuboid(&mut self, min: V3, max: V3, material: u32) {
        let [x0, y0, z0] = min;
        let [x1, y1, z1] = max;
        self.quad(
            [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
            material,
        );
        self.quad(
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
            material,
        );
        self.quad(
            [[x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [x1, y0, z0]],
            material,
        );
        self.quad(
            [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
            material,
        );
        self.quad(
            [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
            material,
        );
        self.quad(
            [[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]],
            material,
        );
    }

    /// Why the scene cannot be baked, if it cannot.
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: String| Err(BakeError::BadScene(why));
        if self.triangles.len() != self.triangle_material.len() {
            return bad("every triangle needs a material".into());
        }
        if self.triangles.len() > MAX_TRIANGLES as usize
            || self.materials.len() > MAX_MATERIALS as usize
            || self.points.len() > MAX_POINT_LIGHTS as usize
        {
            return bad(format!(
                "at most {MAX_TRIANGLES} triangles, {MAX_MATERIALS} materials and \
                 {MAX_POINT_LIGHTS} point lights"
            ));
        }
        let origin = [self.origin.0.x, self.origin.0.y, self.origin.0.z];
        if origin.iter().any(|v| !v.is_finite()) {
            return bad("the origin is not finite".into());
        }
        let finite = |v: &V3| v.iter().all(|c| c.is_finite());
        let radiance = |v: &V3| v.iter().all(|c| c.is_finite() && *c >= 0.0);
        if !radiance(&self.sky_upper) || !radiance(&self.sky_lower) {
            return bad("sky radiance must be finite and not negative".into());
        }
        for (i, m) in self.materials.iter().enumerate() {
            if !m.albedo.iter().all(|a| (0.0..=1.0).contains(a)) || !radiance(&m.emission) {
                return bad(format!(
                    "material {i}: albedo must be 0 to 1 and emission finite and not negative"
                ));
            }
        }
        for (i, (tri, m)) in self
            .triangles
            .iter()
            .zip(&self.triangle_material)
            .enumerate()
        {
            if !tri.iter().all(finite) {
                return bad(format!("triangle {i} has a corner that is not finite"));
            }
            if *m as usize >= self.materials.len() {
                return bad(format!(
                    "triangle {i} names material {m}, which is not there"
                ));
            }
        }
        if let Some(sun) = &self.sun {
            let len2: f32 = sun.direction.iter().map(|c| c * c).sum();
            if !finite(&sun.direction) || (len2 - 1.0).abs() > 1e-3 || !radiance(&sun.illuminance) {
                return bad("the sun needs a unit direction and finite illuminance".into());
            }
        }
        for (i, p) in self.points.iter().enumerate() {
            if !finite(&p.position) || !radiance(&p.intensity) {
                return bad(format!("point light {i} is not finite"));
            }
        }
        Ok(())
    }

    /// The step input: `magic "MBKS", version u16`, the origin (3 × f64), the two sky
    /// radiances, a sun flag byte then its direction and illuminance, then counted lists of
    /// materials (albedo, emission, flags byte), point lights (position, intensity) and
    /// triangles (nine coordinates, material u32). Little-endian; vectors are three `f32`.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(64 + self.triangles.len() * 40));
        w.0.extend_from_slice(&SCENE_MAGIC);
        w.0.extend_from_slice(&SCENE_VERSION.to_le_bytes());
        for v in [self.origin.0.x, self.origin.0.y, self.origin.0.z] {
            w.0.extend_from_slice(&v.to_le_bytes());
        }
        w.v3(self.sky_upper);
        w.v3(self.sky_lower);
        match &self.sun {
            Some(sun) => {
                w.0.push(1);
                w.v3(sun.direction);
                w.v3(sun.illuminance);
            }
            None => w.0.push(0),
        }
        w.u32(self.materials.len() as u32);
        for m in &self.materials {
            w.v3(m.albedo);
            w.v3(m.emission);
            w.0.push(if m.one_sided { ONE_SIDED } else { 0 });
        }
        w.u32(self.points.len() as u32);
        for p in &self.points {
            w.v3(p.position);
            w.v3(p.intensity);
        }
        w.u32(self.triangles.len() as u32);
        for (tri, m) in self.triangles.iter().zip(&self.triangle_material) {
            for c in tri {
                w.v3(*c);
            }
            w.u32(*m);
        }
        w.0
    }

    /// Reads [`Self::encode`] and checks the scene. Malformed bytes are an error, never a panic.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != SCENE_MAGIC {
            return Err(BakeError::BadScene("not a bake scene".into()));
        }
        let version = u16::from_le_bytes(r.array()?);
        if version != SCENE_VERSION {
            return Err(BakeError::BadScene(format!(
                "scene version {version} is not supported"
            )));
        }
        let origin = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
        let mut scene = Self::new(origin);
        scene.sky_upper = r.v3()?;
        scene.sky_lower = r.v3()?;
        scene.sun = match r.take(1)?[0] {
            0 => None,
            1 => Some(BakeSun {
                direction: r.v3()?,
                illuminance: r.v3()?,
            }),
            _ => return Err(BakeError::BadScene("bad sun flag".into())),
        };
        let count = r.count(MAX_MATERIALS, 25)?;
        for _ in 0..count {
            let albedo = r.v3()?;
            let emission = r.v3()?;
            let flags = r.take(1)?[0];
            if flags & !ONE_SIDED != 0 {
                return Err(BakeError::BadScene("unknown material flags".into()));
            }
            scene.materials.push(BakeMaterial {
                albedo,
                emission,
                one_sided: flags & ONE_SIDED != 0,
            });
        }
        let count = r.count(MAX_POINT_LIGHTS, 24)?;
        for _ in 0..count {
            scene.points.push(BakePoint {
                position: r.v3()?,
                intensity: r.v3()?,
            });
        }
        let count = r.count(MAX_TRIANGLES, 40)?;
        scene.triangles.reserve(count);
        scene.triangle_material.reserve(count);
        for _ in 0..count {
            let tri = [r.v3()?, r.v3()?, r.v3()?];
            let m = r.u32()?;
            scene.triangle(tri, m);
        }
        if r.at != bytes.len() {
            return Err(BakeError::BadScene("trailing bytes".into()));
        }
        scene.check()?;
        Ok(scene)
    }
}

pub(crate) struct Writer(pub(crate) Vec<u8>);

impl Writer {
    pub(crate) fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn v3(&mut self, v: V3) {
        for c in v {
            self.f32(c);
        }
    }
}

pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) at: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], BakeError> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.bytes.len());
        let end = end.ok_or_else(|| BakeError::BadScene("the bytes are truncated".into()))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], BakeError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    pub(crate) fn u32(&mut self) -> Result<u32, BakeError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    pub(crate) fn f32(&mut self) -> Result<f32, BakeError> {
        Ok(f32::from_le_bytes(self.array()?))
    }
    pub(crate) fn f64(&mut self) -> Result<f64, BakeError> {
        Ok(f64::from_le_bytes(self.array()?))
    }
    pub(crate) fn v3(&mut self) -> Result<V3, BakeError> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    /// A list length, refused above `max` or beyond what the rest of the bytes could hold at
    /// `each` bytes an entry, so a damaged count never allocates.
    pub(crate) fn count(&mut self, max: u32, each: usize) -> Result<usize, BakeError> {
        let n = self.u32()?;
        let left = self.bytes.len() - self.at;
        if n > max || (n as usize).saturating_mul(each) > left {
            return Err(BakeError::BadScene(
                "a list is longer than the bytes".into(),
            ));
        }
        Ok(n as usize)
    }
}
