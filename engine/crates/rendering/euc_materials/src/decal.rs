//! Deferred box decals (MAT-07): the table a game or VFX fills, its GPU records, and the CPU
//! twin of the decal pass the tests compare against.
//!
//! A decal projects a Decal-domain material instance along its box's local −Z onto the
//! surfaces inside the box. [`crate::MaterialFeature`] draws the table at
//! `InsertionPoint::MaterialResolve`, after the surface pass, into the G-buffer itself.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::MaterialId;
use euc_rhi::{BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, ShaderStages};

/// Default angle fade: full at or above cos = 0.5 (60°), none at or below cos = 0.2.
pub const DEFAULT_ANGLE_FADE: [f32; 2] = [0.5, 0.2];

/// Bytes of one decal record on the GPU.
pub const DECAL_RECORD_BYTES: u64 = 64;

/// One decal. Projection runs along the box's local −Z onto surfaces facing its +Z; texture U
/// follows local +X and local +Y is texture up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalDesc {
    /// A Decal-domain material instance, from `MaterialRuntime::add_instance`.
    pub material: MaterialId,
    /// The box centre.
    pub position: WorldPos,
    /// Unit quaternion, box local to world.
    pub rotation: Quat,
    /// Full box extents along local x, y, z, in metres. Each > 0 and finite.
    pub size_m: Vec3,
    /// Multiplies opacity; [0, 1]. Pools fade decals out with it.
    pub fade: f32,
    /// Lower draws first; higher draws over lower.
    pub sort: i8,
    /// [start, end] as cosines of the angle between the surface normal and local +Z: full at or
    /// above start, none at or below end. 1 ≥ start > end ≥ −1.
    pub angle_fade: [f32; 2],
}

impl DecalDesc {
    /// A 1 m cube, fade 1, sort 0, [`DEFAULT_ANGLE_FADE`].
    pub fn new(material: MaterialId, position: WorldPos, rotation: Quat) -> Self {
        Self {
            material,
            position,
            rotation,
            size_m: Vec3::ONE,
            fade: 1.0,
            sort: 0,
            angle_fade: DEFAULT_ANGLE_FADE,
        }
    }

    fn validate(&self) -> Result<(), DecalError> {
        let bad = |what: &str| Err(DecalError::Invalid(what.into()));
        let p = self.position.0;
        if ![p.x, p.y, p.z].iter().all(|v| v.is_finite()) {
            return bad("position is not finite");
        }
        let q = self.rotation;
        if ![q.x, q.y, q.z, q.w].iter().all(|v| v.is_finite()) || !q.is_normalized() {
            return bad("rotation is not a unit quaternion");
        }
        let s = self.size_m;
        if ![s.x, s.y, s.z].iter().all(|v| v.is_finite() && *v > 0.0) {
            return bad("size_m must be finite and above 0");
        }
        validate_fade(self.fade)?;
        let [start, end] = self.angle_fade;
        if !(start.is_finite() && end.is_finite() && start <= 1.0 && start > end && end >= -1.0) {
            return bad("angle_fade must hold 1 ≥ start > end ≥ −1");
        }
        Ok(())
    }

    /// The GPU record: position relative to `origin` and fade, rotation, size, angle fade.
    pub fn record(&self, origin: WorldPos) -> [f32; 16] {
        let p = self.position.relative_to(origin);
        let q = self.rotation;
        let s = self.size_m;
        let [start, end] = self.angle_fade;
        [
            p.x, p.y, p.z, self.fade, q.x, q.y, q.z, q.w, s.x, s.y, s.z, 0.0, start, end, 0.0, 0.0,
        ]
    }
}

fn validate_fade(fade: f32) -> Result<(), DecalError> {
    if fade.is_finite() && (0.0..=1.0).contains(&fade) {
        Ok(())
    } else {
        Err(DecalError::Invalid("fade must be in [0, 1]".into()))
    }
}

/// Generational: a removed decal's id never names its slot's next decal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DecalId {
    pub index: u32,
    pub generation: u32,
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DecalError {
    #[error("unknown decal {0:?}")]
    Unknown(DecalId),
    #[error("bad decal: {0}")]
    Invalid(String),
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    desc: DecalDesc,
    serial: u64,
}

#[derive(Default)]
pub(crate) struct DecalTable {
    slots: Vec<(u32, Option<Entry>)>,
    free: Vec<u32>,
    next_serial: u64,
    /// Slots whose record changed since the last upload, each once (MAT-19): `dirty_bit`
    /// holds whether a slot is listed, so the list never outgrows the slots.
    dirty: Vec<u32>,
    dirty_bit: Vec<bool>,
    /// Membership, a sort or a material changed since the last upload.
    pub(crate) order_dirty: bool,
}

impl DecalTable {
    /// Slots in draw order: `(sort, material, serial)` ascending.
    pub(crate) fn order(&self) -> Vec<u32> {
        let mut live: Vec<(i8, u32, u64, u32)> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, (_, e))| {
                e.map(|e| (e.desc.sort, e.desc.material.0, e.serial, i as u32))
            })
            .collect();
        live.sort_unstable();
        live.into_iter().map(|(.., i)| i).collect()
    }

    /// Marks a slot's record for the next upload; a slot already marked is not listed again.
    pub(crate) fn mark_dirty(&mut self, slot: u32) {
        let i = slot as usize;
        if self.dirty_bit.len() <= i {
            self.dirty_bit.resize(i + 1, false);
        }
        if !self.dirty_bit[i] {
            self.dirty_bit[i] = true;
            self.dirty.push(slot);
        }
    }

    /// The marked slots, ascending, and unmarks them.
    pub(crate) fn take_dirty(&mut self) -> Vec<u32> {
        let mut dirty = std::mem::take(&mut self.dirty);
        for &slot in &dirty {
            self.dirty_bit[slot as usize] = false;
        }
        dirty.sort_unstable();
        dirty
    }

    /// How many slots are marked.
    #[cfg(test)]
    pub(crate) fn dirty_len(&self) -> usize {
        self.dirty.len()
    }

    pub(crate) fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn desc_at(&self, slot: u32) -> Option<DecalDesc> {
        self.slots
            .get(slot as usize)
            .and_then(|(_, e)| e.map(|e| e.desc))
    }

    fn entry_mut(&mut self, id: DecalId) -> Result<&mut Entry, DecalError> {
        match self.slots.get_mut(id.index as usize) {
            Some((generation, Some(entry))) if *generation == id.generation => Ok(entry),
            _ => Err(DecalError::Unknown(id)),
        }
    }
}

/// Group 2 of a decal pipeline (`materials.decal`): the records, the draw order, then
/// `gbuffer.depth`, `gbuffer.normal` and `gbuffer.ids`.
pub fn decal_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "materials.decal",
        vec![
            BindGroupLayoutEntry::new(0, ShaderStages::VERTEX_FRAGMENT, BindingType::STORAGE_READ),
            BindGroupLayoutEntry::new(1, ShaderStages::VERTEX, BindingType::STORAGE_READ),
            BindGroupLayoutEntry::new(2, ShaderStages::FRAGMENT, BindingType::DEPTH_2D),
            BindGroupLayoutEntry::new(
                3,
                ShaderStages::FRAGMENT,
                BindingType::TEXTURE_2D_UNFILTERED,
            ),
            BindGroupLayoutEntry::new(4, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D_UINT),
        ],
    )
}

/// Group 2 of the decal merge (`materials.decal_merge`): the copy of `gbuffer.normal`, the
/// normal and roughness/metallic accumulators, then `gbuffer.emissive` for the model word.
pub fn decal_merge_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "materials.decal_merge",
        (0..4)
            .map(|b| {
                BindGroupLayoutEntry::new(
                    b,
                    ShaderStages::FRAGMENT,
                    BindingType::TEXTURE_2D_UNFILTERED,
                )
            })
            .collect(),
    )
}

/// The decals the material feature draws. Cloning shares the table.
#[derive(Clone, Default)]
pub struct Decals(Arc<Mutex<DecalTable>>);

impl Decals {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, DecalTable> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&self, desc: DecalDesc) -> Result<DecalId, DecalError> {
        desc.validate()?;
        let mut t = self.lock();
        let serial = t.next_serial;
        t.next_serial += 1;
        let entry = Some(Entry { desc, serial });
        let index = match t.free.pop() {
            Some(index) => {
                let slot = &mut t.slots[index as usize];
                slot.0 = slot.0.wrapping_add(1);
                slot.1 = entry;
                index
            }
            None => {
                t.slots.push((0, entry));
                t.slots.len() as u32 - 1
            }
        };
        let generation = t.slots[index as usize].0;
        t.mark_dirty(index);
        t.order_dirty = true;
        Ok(DecalId { index, generation })
    }

    /// Replaces a decal; it keeps its place among equal sort keys.
    pub fn set(&self, id: DecalId, desc: DecalDesc) -> Result<(), DecalError> {
        desc.validate()?;
        let mut t = self.lock();
        let entry = t.entry_mut(id)?;
        let reorder = entry.desc.sort != desc.sort || entry.desc.material != desc.material;
        entry.desc = desc;
        t.mark_dirty(id.index);
        t.order_dirty |= reorder;
        Ok(())
    }

    pub fn set_fade(&self, id: DecalId, fade: f32) -> Result<(), DecalError> {
        validate_fade(fade)?;
        let mut t = self.lock();
        t.entry_mut(id)?.desc.fade = fade;
        t.mark_dirty(id.index);
        Ok(())
    }

    pub fn remove(&self, id: DecalId) -> Result<(), DecalError> {
        let mut t = self.lock();
        t.entry_mut(id)?;
        t.slots[id.index as usize].1 = None;
        t.free.push(id.index);
        t.order_dirty = true;
        Ok(())
    }

    pub fn get(&self, id: DecalId) -> Option<DecalDesc> {
        match self.lock().slots.get(id.index as usize) {
            Some((generation, Some(entry))) if *generation == id.generation => Some(entry.desc),
            _ => None,
        }
    }

    pub fn clear(&self) {
        let mut t = self.lock();
        let n = t.slots.len() as u32;
        for (generation, entry) in &mut t.slots {
            if entry.take().is_some() {
                *generation = generation.wrapping_add(1);
            }
        }
        // Every slot is free; reuse from the lowest.
        t.free = (0..n).rev().collect();
        // A cleared slot's generation was bumped already; `add` bumps again, which is fine.
        t.order_dirty = true;
    }

    pub fn len(&self) -> usize {
        self.lock()
            .slots
            .iter()
            .filter(|(_, e)| e.is_some())
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether any decal names `material`.
    pub fn uses(&self, material: MaterialId) -> bool {
        self.lock()
            .slots
            .iter()
            .any(|(_, e)| e.is_some_and(|e| e.desc.material == material))
    }
}

/// The CPU twin of the decal pass, term for term with `DECAL_TEMPLATE_WGSL` and
/// `DECAL_MERGE_WGSL`. Linear values throughout; the tests encode and decode the targets.
pub mod twin {
    use euc_math::{Vec3, WorldPos};

    use super::DecalDesc;
    use crate::material::DecalChannels;

    fn div(a: Vec3, b: Vec3) -> Vec3 {
        Vec3::new(a.x / b.x, a.y / b.y, a.z / b.z)
    }

    /// The point in the box's unit space: inside when every component is within ±0.5.
    pub fn to_local(desc: &DecalDesc, origin: WorldPos, point: Vec3) -> Vec3 {
        let centre = desc.position.relative_to(origin);
        div(desc.rotation.inverse().rotate(point - centre), desc.size_m)
    }

    /// The decal's uv at a local point: U along +X, V down (texture up is local +Y).
    pub fn decal_uv(local: Vec3) -> [f32; 2] {
        [local.x + 0.5, 0.5 - local.y]
    }

    /// Opacity from the angle between the surface normal and the box's +Z.
    pub fn angle_fade(desc: &DecalDesc, n_s: Vec3) -> f32 {
        let axis = desc.rotation.rotate(Vec3::new(0.0, 0.0, 1.0));
        let [start, end] = desc.angle_fade;
        ((n_s.dot(axis) - end) / (start - end)).clamp(0.0, 1.0)
    }

    /// The decal's tangent-space normal onto the surface: U along the box's +X projected onto
    /// the surface, V along the result's bitangent.
    pub fn reorient(desc: &DecalDesc, n_s: Vec3, tangent_normal: Vec3) -> Vec3 {
        let x_axis = desc.rotation.rotate(Vec3::new(1.0, 0.0, 0.0));
        let mut t = x_axis - n_s * n_s.dot(x_axis);
        if t.dot(t) < 1e-8 {
            t = if n_s.x.abs() > 0.9 {
                Vec3::new(0.0, 1.0, 0.0)
            } else {
                Vec3::new(1.0, 0.0, 0.0)
            };
            t = t - n_s * n_s.dot(t);
        }
        let t = t.normalize_or_zero();
        let b = n_s.cross(t);
        (t * tangent_normal.x + b * tangent_normal.y + n_s * tangent_normal.z).normalize_or_zero()
    }

    /// A G-buffer texel in linear values.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Texel {
        pub albedo: Vec3,
        pub occlusion: f32,
        pub normal: Vec3,
        pub roughness: f32,
        pub metallic: f32,
        pub emissive: Vec3,
    }

    /// One decal's contribution at a pixel, after its graph ran.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Sample {
        pub channels: DecalChannels,
        /// `opacity × fade × angle fade`, already clamped.
        pub alpha: f32,
        /// The receiver allows normals (`DecalReceiver::All`).
        pub normals_allowed: bool,
        pub base_color: Vec3,
        /// The reoriented world normal ([`reorient`]).
        pub normal: Vec3,
        pub roughness: f32,
        pub metallic: f32,
        pub emissive: Vec3,
    }

    /// Composites `samples`, in draw order, over `pre`, a standard-model pixel.
    pub fn compose(pre: Texel, samples: &[Sample]) -> Texel {
        compose_over_model(pre, 0, samples)
    }

    /// [`compose`] over a pixel whose model word has `model_id`: on any model but the standard
    /// one, `metallic` is the model's slot, which decals leave as it was (CHAR-02).
    pub fn compose_over_model(pre: Texel, model_id: u8, samples: &[Sample]) -> Texel {
        let mut out = pre;
        let (mut acc_n, mut a_n) = (Vec3::ZERO, 0.0f32);
        let (mut acc_rm, mut a_rm) = ([0.0f32; 2], 0.0f32);
        for s in samples {
            let a = s.alpha.clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let base = Vec3::new(
                s.base_color.x.clamp(0.0, 1.0),
                s.base_color.y.clamp(0.0, 1.0),
                s.base_color.z.clamp(0.0, 1.0),
            );
            if s.channels.base_color {
                out.albedo = base * a + out.albedo * (1.0 - a);
            }
            if s.channels.emissive {
                let e = Vec3::new(
                    s.emissive.x.max(0.0),
                    s.emissive.y.max(0.0),
                    s.emissive.z.max(0.0),
                );
                out.emissive = e * a + out.emissive * (1.0 - a);
            }
            if s.channels.normal {
                let na = if s.normals_allowed { a } else { 0.0 };
                acc_n = s.normal * na + acc_n * (1.0 - na);
                a_n = na + a_n * (1.0 - na);
            }
            if s.channels.roughness_metallic {
                let r = s.roughness.clamp(0.0, 1.0);
                let m = s.metallic.clamp(0.0, 1.0);
                acc_rm = [r * a + acc_rm[0] * (1.0 - a), m * a + acc_rm[1] * (1.0 - a)];
                a_rm = a + a_rm * (1.0 - a);
            }
        }
        if a_n > 0.0 {
            let v = pre.normal * (1.0 - a_n) + acc_n;
            if v.dot(v) > 1e-12 {
                out.normal = v.normalize_or_zero();
            }
        }
        if a_rm > 0.0 {
            out.roughness = pre.roughness * (1.0 - a_rm) + acc_rm[0];
            if model_id == 0 {
                out.metallic = pre.metallic * (1.0 - a_rm) + acc_rm[1];
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::twin::*;
    use super::*;
    use crate::material::DecalChannels;

    fn desc() -> DecalDesc {
        DecalDesc::new(MaterialId(3), WorldPos::ORIGIN, Quat::IDENTITY)
    }

    #[test]
    fn decal_dirty_list_is_bounded_by_the_slots() {
        let decals = Decals::new();
        let ids: Vec<DecalId> = (0..10).map(|_| decals.add(desc()).unwrap()).collect();
        for k in 0..10_000 {
            decals.set_fade(ids[k % 10], (k % 3) as f32 / 2.0).unwrap();
            decals.set(ids[(k + 3) % 10], desc()).unwrap();
        }
        let mut table = decals.lock();
        assert_eq!(table.dirty_len(), 10);
        assert_eq!(table.take_dirty(), (0..10).collect::<Vec<u32>>());
        assert_eq!(table.dirty_len(), 0);
    }

    #[test]
    fn decal_ids_are_generational() {
        let decals = Decals::new();
        let a = decals.add(desc()).unwrap();
        decals.remove(a).unwrap();
        let b = decals.add(desc()).unwrap();
        assert_eq!(a.index, b.index);
        assert_ne!(a.generation, b.generation);
        assert_eq!(decals.get(a), None);
        assert_eq!(decals.remove(a), Err(DecalError::Unknown(a)));
        assert!(decals.get(b).is_some());
        assert_eq!(decals.len(), 1);
        decals.clear();
        assert!(decals.is_empty());
        assert_eq!(decals.get(b), None);
    }

    #[test]
    fn decal_descs_are_validated() {
        let decals = Decals::new();
        let cases: [(&str, DecalDesc); 6] = [
            (
                "position",
                DecalDesc {
                    position: WorldPos(euc_math::DVec3::new(f64::NAN, 0.0, 0.0)),
                    ..desc()
                },
            ),
            (
                "rotation",
                DecalDesc {
                    rotation: Quat {
                        x: 1.0,
                        y: 1.0,
                        z: 0.0,
                        w: 0.0,
                    },
                    ..desc()
                },
            ),
            (
                "size_m",
                DecalDesc {
                    size_m: Vec3::new(1.0, 0.0, 1.0),
                    ..desc()
                },
            ),
            (
                "fade",
                DecalDesc {
                    fade: 1.5,
                    ..desc()
                },
            ),
            (
                "angle_fade",
                DecalDesc {
                    angle_fade: [0.2, 0.5],
                    ..desc()
                },
            ),
            (
                "angle_fade",
                DecalDesc {
                    angle_fade: [1.5, 0.5],
                    ..desc()
                },
            ),
        ];
        for (field, bad) in cases {
            match decals.add(bad) {
                Err(DecalError::Invalid(message)) => assert!(message.contains(field), "{message}"),
                other => panic!("{field}: {other:?}"),
            }
        }
        let id = decals.add(desc()).unwrap();
        assert!(
            matches!(decals.set_fade(id, -0.1), Err(DecalError::Invalid(m)) if m.contains("fade"))
        );
        assert!(decals.set_fade(id, 0.0).is_ok());
    }

    #[test]
    fn decals_order_by_sort_material_serial() {
        let decals = Decals::new();
        let with = |sort: i8, material: u32| DecalDesc {
            sort,
            material: MaterialId(material),
            ..desc()
        };
        let a = decals.add(with(1, 5)).unwrap();
        let b = decals.add(with(0, 9)).unwrap();
        let c = decals.add(with(0, 2)).unwrap();
        let d = decals.add(with(0, 2)).unwrap();
        let order = decals.lock().order();
        assert_eq!(order, vec![c.index, d.index, b.index, a.index]);
        // `set` keeps the serial: c stays before d.
        decals.set(c, with(0, 2)).unwrap();
        assert_eq!(
            decals.lock().order(),
            vec![c.index, d.index, b.index, a.index]
        );
        decals.set(a, with(-1, 5)).unwrap();
        assert_eq!(decals.lock().order()[0], a.index);
        assert!(decals.uses(MaterialId(9)));
        assert!(!decals.uses(MaterialId(7)));
    }

    #[test]
    fn twin_composes_like_the_gpu() {
        let up = Vec3::new(0.0, 1.0, 0.0);
        let pre = Texel {
            albedo: Vec3::new(0.5, 0.5, 0.5),
            occlusion: 0.7,
            normal: up,
            roughness: 0.4,
            metallic: 0.1,
            emissive: Vec3::ZERO,
        };
        // Projects down: −90° about X maps local +Z to world +Y.
        let d = DecalDesc {
            rotation: Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2),
            ..desc()
        };
        let flat = reorient(&d, up, Vec3::new(0.0, 0.0, 1.0));
        assert!((flat - up).length() < 1e-6);
        let sample = Sample {
            channels: DecalChannels::NORMAL,
            alpha: 0.8,
            normals_allowed: true,
            base_color: Vec3::ONE,
            normal: flat,
            roughness: 1.0,
            metallic: 1.0,
            emissive: Vec3::ONE,
        };
        let out = compose(pre, &[sample]);
        assert!((out.normal - up).length() < 1e-6);
        // Unselected channels are unchanged exactly.
        assert_eq!(out.albedo, pre.albedo);
        assert_eq!(out.occlusion, pre.occlusion);
        assert_eq!((out.roughness, out.metallic), (pre.roughness, pre.metallic));
        assert_eq!(out.emissive, pre.emissive);
        // Angle fade.
        assert_eq!(angle_fade(&d, up), 1.0);
        let n = Vec3::new(0.0, 0.19, (1.0f32 - 0.19 * 0.19).sqrt());
        assert_eq!(angle_fade(&d, n), 0.0);
        assert_eq!(angle_fade(&d, Vec3::new(1.0, 0.0, 0.0)), 0.0);
        // decal_uv maps the box corners to the UV corners with V up.
        assert_eq!(decal_uv(Vec3::new(-0.5, 0.5, 0.0)), [0.0, 0.0]);
        assert_eq!(decal_uv(Vec3::new(0.5, -0.5, 0.0)), [1.0, 1.0]);
        // to_local inverts the record transform.
        let d = DecalDesc {
            position: WorldPos(euc_math::DVec3::new(1.0, 2.0, 3.0)),
            size_m: Vec3::new(2.0, 1.0, 0.5),
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.7),
            ..desc()
        };
        let origin = WorldPos(euc_math::DVec3::new(0.5, 0.0, 0.0));
        let local = Vec3::new(0.3, -0.2, 0.4);
        let r = d.record(origin);
        let centre = Vec3::new(r[0], r[1], r[2]);
        let scaled = Vec3::new(local.x * 2.0, local.y * 1.0, local.z * 0.5);
        let world = centre + d.rotation.rotate(scaled);
        assert!((to_local(&d, origin, world) - local).length() < 1e-5);
    }
}
