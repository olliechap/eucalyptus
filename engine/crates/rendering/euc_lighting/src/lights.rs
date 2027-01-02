//! The GPU light list: point, spot and area lights packed 64 bytes each into persistent slots,
//! so a light that does not change costs nothing per frame. Directional lights travel in the
//! per-view lighting uniform instead.

use std::collections::HashMap;

use euc_math::{Vec3, WorldPos};

use euc_renderer::forward_light::place_number;

use crate::components::{LightDesc, LightKind, LightPlace};
use crate::units;

/// Bytes per packed light.
pub const LIGHT_STRIDE: u64 = 64;

/// Where a light came from: an ECS entity (its bits) or a key the caller chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LightKey {
    Entity(u64),
    User(u64),
    /// Part `n` of an entity's emissive-mesh light.
    EntityPart(u64, u32),
    /// Part `n` of the caller's emissive mesh `key`.
    UserPart(u64, u32),
}

pub const KIND_POINT: u32 = 0;
pub const KIND_SPOT: u32 = 1;
pub const KIND_QUAD: u32 = 2;
pub const KIND_DISC: u32 = 3;
pub const KIND_TRIANGLE: u32 = 4;
/// Area light flag (in `color.w`): both faces emit.
pub const AREA_TWO_SIDED: u32 = 1;
/// Area light flag (in `color.w`): the emitter is drawn, so GI leaves its emission out.
pub const AREA_DRAWN: u32 = 2;

/// A packed light, as the shaders read it. Positions are relative to the GPU scene origin; a
/// range of 0 is an empty slot. `contact` is 1 when the light casts shadows and wants contact
/// shadows, else 0.
///
/// ```text
/// kind          pos_range        color                dir_kind        cone
/// point (0)     position, range  rgb × cd, src radius  place, 0, 0, 0  -1, 0, 1, contact
/// spot (1)      position, range  rgb × cd, src radius  axis, 1         cos(outer), cone scale,
///                                                                      cone offset, contact
/// quad (2)      centre, range    rgb × nits, flags     half_v, 2       half_u, contact
/// disc (3)      centre, range    rgb × nits, flags     unit normal, 3  radius, 0, 0, contact
/// triangle (4)  vertex a, range  rgb × nits, flags     edge1, 4        edge2, contact
/// ```
///
/// The spot axis is the way the light travels. `flags` are [`AREA_TWO_SIDED`] plus
/// [`AREA_DRAWN`], as a float. `place` is a [`place_number`] for a light that casts shadows and whose
/// place is known, else 0. A quad faces half_u × half_v and a triangle edge1 × edge2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuLight {
    pub pos_range: [f32; 4],
    pub color: [f32; 4],
    pub dir_kind: [f32; 4],
    pub cone: [f32; 4],
}

impl GpuLight {
    pub const EMPTY: Self = Self {
        pos_range: [0.0; 4],
        color: [0.0; 4],
        dir_kind: [0.0; 4],
        cone: [0.0; 4],
    };

    /// Packs a point or spot light relative to `origin`. Directional lights give `None`.
    pub fn pack(light: &LightDesc, origin: WorldPos) -> Option<Self> {
        let p = light.position.relative_to(origin);
        let range = light.range_m.max(1e-3);
        let c = light.color.map(|c| c * light.intensity.max(0.0));
        let d = light.direction.normalize_or_zero();
        let contact = if light.casts_shadows && light.contact_shadows {
            1.0
        } else {
            0.0
        };
        let flags = (light.two_sided as u32 * AREA_TWO_SIDED
            + light.emitter_drawn as u32 * AREA_DRAWN) as f32;
        let area = |dir: Vec3, kind: u32, cone: [f32; 3]| Self {
            pos_range: [p.x, p.y, p.z, range],
            color: [c[0], c[1], c[2], flags],
            dir_kind: [dir.x, dir.y, dir.z, kind as f32],
            cone: [cone[0], cone[1], cone[2], contact],
        };
        let mut dir = [d.x, d.y, d.z];
        if light.kind == LightKind::Point {
            // A point light has no use for a direction: its first number is its place (LGT-73).
            let place = match light.place {
                _ if !light.casts_shadows => 0,
                LightPlace::Unknown => 0,
                LightPlace::Outside => place_number(None),
                LightPlace::Room(room) => place_number(Some(room)),
            };
            dir = [place as f32, 0.0, 0.0];
        }
        let (kind, cone) = match light.kind {
            LightKind::Point => (KIND_POINT, [-1.0, 0.0, 1.0]),
            LightKind::Spot { inner, outer } => {
                let (scale, offset) = units::spot_scale_offset(inner, outer);
                (KIND_SPOT, [outer.cos(), scale, offset])
            }
            LightKind::Directional { .. } => return None,
            LightKind::Quad { half_u, half_v } => {
                return Some(area(half_v, KIND_QUAD, [half_u.x, half_u.y, half_u.z]));
            }
            LightKind::Disc { radius } => return Some(area(d, KIND_DISC, [radius, 0.0, 0.0])),
            LightKind::Triangle { edge1, edge2 } => {
                return Some(area(edge1, KIND_TRIANGLE, [edge2.x, edge2.y, edge2.z]));
            }
        };
        Some(Self {
            pos_range: [p.x, p.y, p.z, range],
            color: [c[0], c[1], c[2], light.source_radius_m],
            dir_kind: [dir[0], dir[1], dir[2], kind as f32],
            cone: [cone[0], cone[1], cone[2], contact],
        })
    }

    pub fn position(&self) -> Vec3 {
        Vec3::new(self.pos_range[0], self.pos_range[1], self.pos_range[2])
    }

    pub fn range(&self) -> f32 {
        self.pos_range[3]
    }

    /// The `KIND_*` code.
    pub fn kind_code(&self) -> u32 {
        (self.dir_kind[3] + 0.5) as u32
    }

    pub fn is_spot(&self) -> bool {
        self.kind_code() == KIND_SPOT
    }

    /// Quad, disc and triangle lights.
    pub fn is_area(&self) -> bool {
        self.kind_code() >= KIND_QUAD
    }

    fn area_flags(&self) -> u32 {
        if self.is_area() {
            (self.color[3] + 0.5) as u32
        } else {
            0
        }
    }

    /// Both faces of an area light emit.
    pub fn two_sided(&self) -> bool {
        self.area_flags() & AREA_TWO_SIDED != 0
    }

    /// An area light that is a drawn emissive-mesh part.
    pub fn emitter_drawn(&self) -> bool {
        self.area_flags() & AREA_DRAWN != 0
    }

    fn axis(&self) -> Vec3 {
        Vec3::new(self.dir_kind[0], self.dir_kind[1], self.dir_kind[2])
    }

    fn cone_axis(&self) -> Vec3 {
        Vec3::new(self.cone[0], self.cone[1], self.cone[2])
    }

    /// Unit face normal of an area light.
    pub fn face_normal(&self) -> Option<Vec3> {
        match self.kind_code() {
            KIND_QUAD => Some(self.cone_axis().cross(self.axis()).normalize_or_zero()),
            KIND_DISC => Some(self.axis().normalize_or_zero()),
            KIND_TRIANGLE => Some(self.axis().cross(self.cone_axis()).normalize_or_zero()),
            _ => None,
        }
    }

    /// An area light's centre (the centroid for a triangle) and the largest distance from it to
    /// the emitter's edge. `(position, 0)` for point and spot lights.
    pub fn center_extent(&self) -> (Vec3, f32) {
        let p = self.position();
        match self.kind_code() {
            KIND_QUAD => {
                let (u, v) = (self.cone_axis(), self.axis());
                (p, (u + v).length().max((u - v).length()))
            }
            KIND_DISC => (p, self.cone[0].max(0.0)),
            KIND_TRIANGLE => {
                let (e1, e2) = (self.axis(), self.cone_axis());
                let g = p + (e1 + e2) * (1.0 / 3.0);
                let e = [p, p + e1, p + e2]
                    .iter()
                    .map(|q| (*q - g).length())
                    .fold(0.0, f32::max);
                (g, e)
            }
            _ => (p, 0.0),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pos_range[3] <= 0.0
    }

    /// The sphere that bounds what the light can reach: its range sphere, the cone's bounding
    /// sphere for spot lights, or the range around the emitter for area lights (centre, range
    /// plus extent). Same maths as `light_sphere` in the cluster shader.
    pub fn bounding_sphere(&self) -> (Vec3, f32) {
        let p = self.position();
        let r = self.range();
        if self.is_area() {
            let (c, e) = self.center_extent();
            return (c, r + e);
        }
        if !self.is_spot() {
            return (p, r);
        }
        let axis = self.axis();
        let cos_outer = self.cone[0].clamp(-1.0, 1.0);
        if cos_outer <= 0.0 {
            // 90° or wider reaches behind the apex.
            (p, r)
        } else if cos_outer < std::f32::consts::FRAC_1_SQRT_2 {
            let sin_outer = (1.0 - cos_outer * cos_outer).max(0.0).sqrt();
            (p + axis * (r * cos_outer), r * sin_outer)
        } else {
            let radius = r / (2.0 * cos_outer);
            (p + axis * radius, radius)
        }
    }

    pub fn to_bytes(&self, out: &mut Vec<u8>) {
        for v in [self.pos_range, self.color, self.dir_kind, self.cone] {
            for f in v {
                out.extend(f.to_le_bytes());
            }
        }
    }
}

/// The forward-lighting record is the packed light, byte for byte (LGT-14).
impl From<GpuLight> for euc_renderer::ForwardLocalLight {
    fn from(light: GpuLight) -> Self {
        Self {
            pos_range: light.pos_range,
            color: light.color,
            dir_kind: light.dir_kind,
            cone: light.cone,
        }
    }
}

const _: () = {
    assert!(LIGHT_STRIDE == euc_renderer::ForwardLocalLight::BYTES);
    assert!(KIND_POINT == euc_renderer::FORWARD_KIND_POINT);
    assert!(KIND_SPOT == euc_renderer::FORWARD_KIND_SPOT);
    assert!(KIND_QUAD == euc_renderer::FORWARD_KIND_QUAD);
    assert!(KIND_DISC == euc_renderer::FORWARD_KIND_DISC);
    assert!(KIND_TRIANGLE == euc_renderer::FORWARD_KIND_TRIANGLE);
    assert!(AREA_TWO_SIDED == euc_renderer::FORWARD_AREA_TWO_SIDED);
};

/// Point and spot lights in persistent slots, with the byte ranges that changed since the last
/// upload.
#[derive(Default)]
pub struct LightList {
    slots: Vec<GpuLight>,
    keys: HashMap<LightKey, u32>,
    owners: Vec<Option<LightKey>>,
    free: Vec<u32>,
    dirty: Vec<u32>,
    seen: Vec<bool>,
}

impl LightList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Slots in use or freed: the high-water mark shaders loop to.
    pub fn len(&self) -> u32 {
        self.slots.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Live lights.
    pub fn count(&self) -> u32 {
        self.keys.len() as u32
    }

    pub fn slot(&self, key: LightKey) -> Option<u32> {
        self.keys.get(&key).copied()
    }

    pub fn get(&self, slot: u32) -> Option<&GpuLight> {
        self.slots.get(slot as usize).filter(|l| !l.is_empty())
    }

    pub fn slots(&self) -> &[GpuLight] {
        &self.slots
    }

    /// Starts a frame: lights not set again before [`Self::end_frame`] are removed.
    pub fn begin_frame(&mut self) {
        self.seen.clear();
        self.seen.resize(self.slots.len(), false);
    }

    /// Puts `light` in `key`'s slot (a new slot for a new key). Marks it dirty only when the
    /// packed bytes changed.
    pub fn set(&mut self, key: LightKey, light: GpuLight) -> u32 {
        let slot = match self.keys.get(&key) {
            Some(slot) => *slot,
            None => {
                let slot = self.free.pop().unwrap_or_else(|| {
                    self.slots.push(GpuLight::EMPTY);
                    self.owners.push(None);
                    self.seen.push(false);
                    self.slots.len() as u32 - 1
                });
                self.keys.insert(key, slot);
                self.owners[slot as usize] = Some(key);
                slot
            }
        };
        if self.slots[slot as usize] != light {
            self.slots[slot as usize] = light;
            self.dirty.push(slot);
        }
        if let Some(seen) = self.seen.get_mut(slot as usize) {
            *seen = true;
        }
        slot
    }

    /// Frees every slot not set since [`Self::begin_frame`].
    pub fn end_frame(&mut self) {
        for slot in 0..self.slots.len() {
            if !self.seen.get(slot).copied().unwrap_or(false)
                && let Some(key) = self.owners[slot].take()
            {
                self.keys.remove(&key);
                self.slots[slot] = GpuLight::EMPTY;
                self.free.push(slot as u32);
                self.dirty.push(slot as u32);
            }
        }
    }

    /// Byte ranges to upload, coalesced, and clears the dirty list.
    pub fn take_dirty(&mut self) -> Vec<(u64, Vec<u8>)> {
        let mut dirty = std::mem::take(&mut self.dirty);
        dirty.sort_unstable();
        dirty.dedup();
        let mut out: Vec<(u64, Vec<u8>)> = Vec::new();
        let mut run: Option<(u32, u32)> = None;
        let flush = |out: &mut Vec<(u64, Vec<u8>)>,
                     (start, end): (u32, u32),
                     slots: &[GpuLight]| {
            let mut bytes = Vec::with_capacity(((end - start + 1) as u64 * LIGHT_STRIDE) as usize);
            for light in &slots[start as usize..=end as usize] {
                light.to_bytes(&mut bytes);
            }
            out.push((start as u64 * LIGHT_STRIDE, bytes));
        };
        for slot in dirty {
            run = match run {
                Some((start, end)) if slot <= end + 1 => Some((start, slot)),
                Some(r) => {
                    flush(&mut out, r, &self.slots);
                    Some((slot, slot))
                }
                None => Some((slot, slot)),
            };
        }
        if let Some(r) = run {
            flush(&mut out, r, &self.slots);
        }
        out
    }

    /// Marks every slot dirty, after the GPU buffer was recreated.
    pub fn mark_all_dirty(&mut self) {
        self.dirty = (0..self.slots.len() as u32).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_marks_contact_shadows() {
        let lamp = LightDesc::point(WorldPos::ORIGIN, 100.0, 5.0);
        let pack = |d: LightDesc| GpuLight::pack(&d, WorldPos::ORIGIN).unwrap().cone[3];
        assert_eq!(pack(lamp), 0.0, "casts no shadows");
        assert_eq!(pack(lamp.with_shadows(true)), 1.0);
        assert_eq!(
            pack(lamp.with_shadows(true).with_contact_shadows(false)),
            0.0
        );
        let spot = LightDesc::spot(
            WorldPos::ORIGIN,
            Vec3::new(0.0, -1.0, 0.0),
            100.0,
            5.0,
            0.2,
            0.4,
        );
        assert_eq!(pack(spot.with_shadows(true)), 1.0);
    }

    #[test]
    fn pack_area_kinds() {
        let at = WorldPos::ORIGIN.offset(Vec3::new(1.0, 2.0, 3.0));
        let origin = WorldPos::ORIGIN.offset(Vec3::new(1.0, 0.0, 0.0));
        let (u, v) = (Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.0, 0.0, -0.25));
        let quad = LightDesc::quad(at, u, v, 100.0, 9.0)
            .with_color([1.0, 0.0, 0.0])
            .with_shadows(true);
        let q = GpuLight::pack(&quad, origin).unwrap();
        assert_eq!(q.pos_range, [0.0, 2.0, 3.0, 9.0]);
        let c = quad.color.map(|c| c * 100.0);
        assert_eq!(q.color, [c[0], c[1], c[2], 0.0]);
        assert_eq!(q.dir_kind, [0.0, 0.0, -0.25, 2.0]);
        assert_eq!(q.cone, [0.5, 0.0, 0.0, 1.0]);
        assert_eq!(q.kind_code(), KIND_QUAD);
        assert!(q.is_area() && !q.is_spot() && !q.two_sided() && !q.emitter_drawn());
        let n = q.face_normal().unwrap();
        assert!((n - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-6, "{n:?}");

        let mut drawn =
            LightDesc::disc(at, Vec3::new(0.0, -1.0, 0.0), 0.3, 50.0, 4.0).with_two_sided(true);
        drawn.emitter_drawn = true;
        let d = GpuLight::pack(&drawn, WorldPos::ORIGIN).unwrap();
        assert_eq!(d.color[3], 3.0);
        assert_eq!(d.dir_kind, [0.0, -1.0, 0.0, 3.0]);
        assert_eq!(d.cone, [0.3, 0.0, 0.0, 0.0]);
        assert!(d.two_sided() && d.emitter_drawn());
        assert_eq!(d.face_normal(), Some(Vec3::new(0.0, -1.0, 0.0)));

        let (e1, e2) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let t = GpuLight::pack(
            &LightDesc::triangle(at, e1, e2, 10.0, 2.0),
            WorldPos::ORIGIN,
        )
        .unwrap();
        assert_eq!(t.pos_range, [1.0, 2.0, 3.0, 2.0]);
        assert_eq!(t.dir_kind, [1.0, 0.0, 0.0, 4.0]);
        assert_eq!(t.cone, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(t.face_normal(), Some(Vec3::Z));
        // Point lights keep their source radius in color.w and read no flags from it.
        let lamp = GpuLight::pack(&LightDesc::point(at, 1.0, 1.0), WorldPos::ORIGIN).unwrap();
        assert!(!lamp.two_sided() && lamp.face_normal().is_none());
    }

    #[test]
    fn area_bounds_contain_the_shape_and_its_range() {
        let at = WorldPos::ORIGIN.offset(Vec3::new(0.0, 3.0, 0.0));
        let (u, v) = (Vec3::new(1.0, 0.2, 0.0), Vec3::new(0.0, 0.3, -0.6));
        let (e1, e2) = (Vec3::new(2.0, 0.0, 0.0), Vec3::new(-0.5, 1.5, 0.0));
        let n = Vec3::new(0.0, -1.0, 0.0);
        let range = 4.0;
        let cases = [
            (
                LightDesc::quad(at, u, v, 1.0, range),
                vec![u + v, u - v, v - u, (u + v) * -1.0],
            ),
            (
                LightDesc::disc(at, n, 0.7, 1.0, range),
                vec![Vec3::X * 0.7, Vec3::Z * -0.7, Vec3::new(0.49, 0.0, 0.49)],
            ),
            (
                LightDesc::triangle(at, e1, e2, 1.0, range),
                vec![Vec3::ZERO, e1, e2],
            ),
        ];
        let dirs = [
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            Vec3::X * -1.0,
            Vec3::Y * -1.0,
            Vec3::Z * -1.0,
            Vec3::new(0.577, 0.577, 0.577),
        ];
        for (desc, corners) in cases {
            let packed = GpuLight::pack(&desc, WorldPos::ORIGIN).unwrap();
            let (c, r) = packed.bounding_sphere();
            for corner in corners {
                for d in dirs {
                    let q = at.relative_to(WorldPos::ORIGIN) + corner + d * range;
                    assert!((q - c).length() <= r + 1e-4, "{:?}", desc.kind);
                }
            }
        }
    }

    #[test]
    fn spots_are_kind_one_only() {
        let at = WorldPos::ORIGIN;
        let kinds = [
            (LightDesc::point(at, 1.0, 1.0), KIND_POINT),
            (
                LightDesc::spot(at, Vec3::FORWARD, 1.0, 1.0, 0.1, 0.2),
                KIND_SPOT,
            ),
            (LightDesc::quad(at, Vec3::X, Vec3::Y, 1.0, 1.0), KIND_QUAD),
            (LightDesc::disc(at, Vec3::Y, 1.0, 1.0, 1.0), KIND_DISC),
            (
                LightDesc::triangle(at, Vec3::X, Vec3::Y, 1.0, 1.0),
                KIND_TRIANGLE,
            ),
        ];
        for (desc, kind) in kinds {
            let packed = GpuLight::pack(&desc, at).unwrap();
            assert_eq!(packed.kind_code(), kind);
            assert_eq!(packed.is_spot(), kind == KIND_SPOT, "{kind}");
            assert_eq!(packed.is_area(), kind >= KIND_QUAD, "{kind}");
        }
    }

    #[test]
    fn slots_persist_and_only_changes_upload() {
        let mut list = LightList::new();
        let light = |x: f32| {
            GpuLight::pack(
                &LightDesc::point(WorldPos::ORIGIN.offset(Vec3::new(x, 0.0, 0.0)), 100.0, 5.0),
                WorldPos::ORIGIN,
            )
            .unwrap()
        };
        list.begin_frame();
        let a = list.set(LightKey::User(1), light(1.0));
        let b = list.set(LightKey::User(2), light(2.0));
        list.end_frame();
        assert_eq!((a, b), (0, 1));
        let first = list.take_dirty();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].1.len(), 128);
        // Unchanged lights upload nothing.
        list.begin_frame();
        list.set(LightKey::User(1), light(1.0));
        list.set(LightKey::User(2), light(2.0));
        list.end_frame();
        assert!(list.take_dirty().is_empty());
        // A light that is not set again frees its slot, which the next new light reuses.
        list.begin_frame();
        list.set(LightKey::User(2), light(2.5));
        list.end_frame();
        assert_eq!(list.count(), 1);
        assert!(list.get(0).is_none());
        assert_eq!(list.take_dirty().len(), 1);
        list.begin_frame();
        list.set(LightKey::User(2), light(2.5));
        assert_eq!(list.set(LightKey::Entity(9), light(3.0)), 0);
        list.end_frame();
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn spot_bounds_hug_the_cone() {
        let narrow = LightDesc::spot(WorldPos::ORIGIN, Vec3::FORWARD, 100.0, 10.0, 0.1, 0.2);
        let packed = GpuLight::pack(&narrow, WorldPos::ORIGIN).unwrap();
        let (center, radius) = packed.bounding_sphere();
        assert!(radius < 6.0 && center.z < -4.0, "{center:?} {radius}");
        // Every point of the cone is inside the sphere.
        for &(t, a) in &[(10.0f32, 0.2f32), (5.0, 0.2), (10.0, 0.0), (0.0, 0.0)] {
            let p = Vec3::new(t * a.sin(), 0.0, -t * a.cos());
            assert!((p - center).length() <= radius + 1e-4);
        }
        let wide = LightDesc::spot(WorldPos::ORIGIN, Vec3::FORWARD, 100.0, 10.0, 1.0, 1.4);
        let (c, r) = GpuLight::pack(&wide, WorldPos::ORIGIN)
            .unwrap()
            .bounding_sphere();
        let edge = Vec3::new(10.0 * 1.4f32.sin(), 0.0, -10.0 * 1.4f32.cos());
        assert!((edge - c).length() <= r + 1e-4);
        assert!(GpuLight::pack(&LightDesc::directional(Vec3::Y, 1.0), WorldPos::ORIGIN).is_none());
    }
}
