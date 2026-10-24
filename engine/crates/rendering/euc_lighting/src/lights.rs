//! The GPU light list: point and spot lights packed 64 bytes each into persistent slots, so a
//! light that does not change costs nothing per frame. Directional lights travel in the
//! per-view lighting uniform instead.

use std::collections::HashMap;

use euc_math::{Vec3, WorldPos};

use crate::components::{LightDesc, LightKind};
use crate::units;

/// Bytes per packed light.
pub const LIGHT_STRIDE: u64 = 64;

/// Where a light came from: an ECS entity (its bits) or a key the caller chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LightKey {
    Entity(u64),
    User(u64),
}

/// A packed point or spot light, as the shaders read it.
///
/// ```text
/// pos_range: position relative to the GPU scene origin, range in metres (0: empty slot)
/// color:     linear colour times intensity in candela, source radius
/// dir_kind:  spot axis (the way the light travels), kind (0 point, 1 spot)
/// cone:      cos(outer angle), cone scale, cone offset, contact shadows (1 when the light casts
///            shadows and wants contact shadows, else 0)
/// ```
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
        let (kind, mut cone) = match light.kind {
            LightKind::Point => (0.0, [-1.0, 0.0, 1.0, 0.0]),
            LightKind::Spot { inner, outer } => {
                let (scale, offset) = units::spot_scale_offset(inner, outer);
                (1.0, [outer.cos(), scale, offset, 0.0])
            }
            LightKind::Directional { .. } => return None,
        };
        cone[3] = if light.casts_shadows && light.contact_shadows {
            1.0
        } else {
            0.0
        };
        Some(Self {
            pos_range: [p.x, p.y, p.z, range],
            color: [c[0], c[1], c[2], light.source_radius_m],
            dir_kind: [d.x, d.y, d.z, kind],
            cone,
        })
    }

    pub fn position(&self) -> Vec3 {
        Vec3::new(self.pos_range[0], self.pos_range[1], self.pos_range[2])
    }

    pub fn range(&self) -> f32 {
        self.pos_range[3]
    }

    pub fn is_spot(&self) -> bool {
        self.dir_kind[3] > 0.5
    }

    pub fn is_empty(&self) -> bool {
        self.pos_range[3] <= 0.0
    }

    /// The sphere that bounds what the light can reach: its range sphere, or the cone's
    /// bounding sphere for spot lights. Same maths as `light_sphere` in the cluster shader.
    pub fn bounding_sphere(&self) -> (Vec3, f32) {
        let p = self.position();
        let r = self.range();
        if !self.is_spot() {
            return (p, r);
        }
        let axis = Vec3::new(self.dir_kind[0], self.dir_kind[1], self.dir_kind[2]);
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
