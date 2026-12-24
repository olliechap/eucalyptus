//! Blob shadows (CHAR-37): a cheap soft round shadow, a disc darkening the ground under a crowd
//! member, a character or any point a game names. It needs no light and no shadow map, so it
//! holds in shade, at night, past `r.shadow.distance_m` and under impostors.
//!
//! Two passes at `InsertionPoint::MaterialResolve`, after the G-buffer is complete and before
//! lighting:
//! - [`BLOB_MASK_PASS`] draws one box per blob (its inside faces, no depth test) into a
//!   render-size `R8Unorm` mask ([`BLOB_MASK`]) with `BlendMode::Max`, so overlapping blobs
//!   darken once, as the canvas's ink layers do in 2D (REND-19). Each fragment rebuilds the world
//!   point from `gbuffer.depth`, reads its normal from `gbuffer.normal` and writes
//!   [`blob_coverage`].
//! - [`BLOB_APPLY_PASS`] multiplies `gbuffer.albedo`'s colour by `1 − mask` with
//!   `BlendMode::Multiply`; alpha, the material occlusion, is kept. Darkening the base colour
//!   dims direct and indirect light alike, so the blob reads under a sun too.
//!
//! With no blob in a view neither pass, the mask nor a bind group is added, so the frame is the
//! one drawn before blobs existed.

use std::sync::{Arc, Mutex, MutexGuard};

use euc_math::{Vec3, WorldPos};
use euc_renderer::{Mat4Ext, View};

use crate::crowd::sphere_in_frustum;
use crate::CharacterError;

/// The pass that draws every blob of a view into [`BLOB_MASK`].
pub const BLOB_MASK_PASS: &str = "char.blob_mask";
/// The pass that darkens `gbuffer.albedo` by [`BLOB_MASK`].
pub const BLOB_APPLY_PASS: &str = "char.blob_apply";
/// The render-size `R8Unorm` coverage mask the two passes share.
pub const BLOB_MASK: &str = "char.blob_mask";

/// Bytes of one blob record on the GPU: the centre relative to the scene origin and the radius,
/// then strength, below, above and a pad.
pub(crate) const BLOB_RECORD_BYTES: usize = 32;

/// `r.char.blob_shadow_distance_m`'s default.
pub(crate) const DEFAULT_BLOB_DISTANCE_M: u32 = 100;

/// A soft round shadow: a disc of `radius_m` on the ground, darkening by `strength` at its
/// centre and fading to nothing at its rim, over surfaces from `below_m` under its centre to
/// `above_m` over it. Its centre is the feet: the model transform's translation of the member
/// or character, where the engine's crowd and character meshes put their feet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlobShadow {
    /// The disc's radius in metres. Finite and above 0.
    pub radius_m: f32,
    /// How much the centre darkens, 0 to 1.
    pub strength: f32,
    /// How far under the centre a surface still darkens, fading linearly. Finite, at least 0.
    pub below_m: f32,
    /// How far over the centre a surface still darkens, fading linearly. Finite, at least 0.
    pub above_m: f32,
}

impl BlobShadow {
    /// A blob of `radius_m`: strength 0.6, 0.5 m below and 0.25 m above its centre. The setters
    /// that take it refuse a bad value with [`CharacterError::InvalidBlobShadow`].
    pub fn new(radius_m: f32) -> Self {
        Self {
            radius_m,
            strength: 0.6,
            below_m: 0.5,
            above_m: 0.25,
        }
    }

    /// `Ok` when the radius is finite and above 0, the strength in 0..=1 and the heights finite
    /// and at least 0.
    pub fn validate(&self) -> Result<(), CharacterError> {
        let ok = self.radius_m.is_finite()
            && self.radius_m > 0.0
            && (0.0..=1.0).contains(&self.strength)
            && self.below_m.is_finite()
            && self.below_m >= 0.0
            && self.above_m.is_finite()
            && self.above_m >= 0.0;
        if ok {
            Ok(())
        } else {
            Err(CharacterError::InvalidBlobShadow)
        }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The CPU twin of the mask pass: the coverage one blob at `centre` gives the surface `point`
/// with unit `normal` (world +Y up). It is `strength × disc × height × facing`:
/// - `disc` is `1 − smoothstep(0, 1, d)` for `d` the horizontal distance over the radius, the
///   profile of the canvas's soft disc (`euc_renderer::soft_disc_rgba`);
/// - `height` falls linearly from 1 at the centre's height to 0 at `below_m` under it and at
///   `above_m` over it;
/// - `facing` is `smoothstep(0.2, 0.5, n·up)`, the decals' default angle fade, so walls and the
///   sides of bodies stay untouched.
pub fn blob_coverage(blob: &BlobShadow, centre: Vec3, point: Vec3, normal: Vec3) -> f32 {
    let (dx, dz) = (point.x - centre.x, point.z - centre.z);
    let d = (dx * dx + dz * dz).sqrt() / blob.radius_m.max(1e-6);
    let disc = 1.0 - smooth(d);
    let h = point.y - centre.y;
    let height = if h > 0.0 {
        1.0 - h / blob.above_m.max(1e-6)
    } else {
        1.0 + h / blob.below_m.max(1e-6)
    }
    .clamp(0.0, 1.0);
    let facing = smooth((normal.y - 0.2) / 0.3);
    (blob.strength * disc * height * facing).clamp(0.0, 1.0)
}

/// What the last frame's blobs were.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlobShadowStats {
    /// Blobs given this frame: crowd members whose mesh has one, characters with one and
    /// [`BlobShadows`] entries, with a finite position.
    pub listed: u32,
    /// Blob records drawn, summed over the views: each blob inside a view's frustum and
    /// `r.char.blob_shadow_distance_m`.
    pub drawn: u32,
}

/// A blob a game placed through [`BlobShadows`]. Generational: a removed blob's id stays dead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlobId {
    index: u32,
    generation: u32,
}

#[derive(Default)]
struct Slot {
    generation: u32,
    entry: Option<(WorldPos, BlobShadow)>,
}

#[derive(Default)]
struct BlobTable {
    slots: Vec<Slot>,
    free: Vec<u32>,
}

impl BlobTable {
    fn get_mut(&mut self, id: BlobId) -> Option<&mut (WorldPos, BlobShadow)> {
        self.slots
            .get_mut(id.index as usize)
            .filter(|s| s.generation == id.generation)
            .and_then(|s| s.entry.as_mut())
    }
}

/// Blobs a game places under anything: props, vehicles, pickups. Get it from
/// `CharacterFeature::blob_shadows`; clones share one table.
#[derive(Clone, Default)]
pub struct BlobShadows(Arc<Mutex<BlobTable>>);

impl BlobShadows {
    fn lock(&self) -> MutexGuard<'_, BlobTable> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Places a blob centred at `position`.
    pub fn add(&self, position: WorldPos, blob: BlobShadow) -> Result<BlobId, CharacterError> {
        blob.validate()?;
        let mut table = self.lock();
        let index = match table.free.pop() {
            Some(index) => index,
            None => {
                table.slots.push(Slot::default());
                table.slots.len() as u32 - 1
            }
        };
        let slot = &mut table.slots[index as usize];
        slot.entry = Some((position, blob));
        Ok(BlobId {
            index,
            generation: slot.generation,
        })
    }

    /// Moves a blob.
    pub fn set_position(&self, id: BlobId, position: WorldPos) -> Result<(), CharacterError> {
        let mut table = self.lock();
        let entry = table.get_mut(id).ok_or(CharacterError::UnknownBlob(id))?;
        entry.0 = position;
        Ok(())
    }

    /// Changes a blob's shape.
    pub fn set(&self, id: BlobId, blob: BlobShadow) -> Result<(), CharacterError> {
        blob.validate()?;
        let mut table = self.lock();
        let entry = table.get_mut(id).ok_or(CharacterError::UnknownBlob(id))?;
        entry.1 = blob;
        Ok(())
    }

    /// Removes a blob; false when it was not there.
    pub fn remove(&self, id: BlobId) -> bool {
        let mut table = self.lock();
        let Some(slot) = table
            .slots
            .get_mut(id.index as usize)
            .filter(|s| s.generation == id.generation && s.entry.is_some())
        else {
            return false;
        };
        slot.entry = None;
        slot.generation = slot.generation.wrapping_add(1);
        table.free.push(id.index);
        true
    }

    /// The number of blobs placed.
    pub fn len(&self) -> usize {
        self.lock()
            .slots
            .iter()
            .filter(|s| s.entry.is_some())
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Appends every placed blob to `out`.
    pub(crate) fn gather(&self, out: &mut Vec<BlobSource>) {
        let table = self.lock();
        out.extend(
            table
                .slots
                .iter()
                .filter_map(|s| s.entry)
                .map(|(position, blob)| BlobSource {
                    position,
                    blob,
                    scale: 1.0,
                }),
        );
    }
}

/// One blob of this frame, from wherever it came: its centre, its shape, and what multiplies its
/// strength (a faded character's opacity).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BlobSource {
    pub position: WorldPos,
    pub blob: BlobShadow,
    pub scale: f32,
}

impl BlobSource {
    fn finite(&self) -> bool {
        let p = self.position.0;
        p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && self.scale.is_finite()
    }
}

/// The sources with a finite position: what [`BlobShadowStats::listed`] counts.
pub(crate) fn listed(sources: &[BlobSource]) -> u32 {
    sources.iter().filter(|s| s.finite()).count() as u32
}

/// The strength factor at `distance` from the camera: 1 to 90% of `limit_m`, then a smoothstep
/// down to 0 at it.
pub(crate) fn distance_fade(distance: f32, limit_m: f32) -> f32 {
    if !distance.is_finite() || distance >= limit_m {
        return 0.0;
    }
    let near = 0.9 * limit_m;
    1.0 - smooth((distance - near) / (limit_m - near).max(1e-6))
}

/// Appends `view`'s records to `out`, culled by each blob's box against the view's frustum and by
/// distance to `limit_m`, positions relative to `origin`; returns how many it wrote.
pub(crate) fn view_records(
    sources: &[BlobSource],
    origin: WorldPos,
    view: &View,
    limit_m: f32,
    out: &mut Vec<u8>,
) -> u32 {
    let planes = view.view_proj(origin).frustum_planes();
    let mut count = 0;
    for s in sources.iter().filter(|s| s.finite()) {
        let b = s.blob;
        let distance = s.position.relative_to(view.position).length();
        let strength = (b.strength * s.scale * distance_fade(distance, limit_m)).clamp(0.0, 1.0);
        if strength <= 0.0 {
            continue;
        }
        let centre = s.position.relative_to(origin);
        // The box's bounding sphere: the box spans the disc and below..above.
        let half_h = 0.5 * (b.above_m + b.below_m);
        let middle = centre + Vec3::new(0.0, 0.5 * (b.above_m - b.below_m), 0.0);
        let radius = (2.0 * b.radius_m * b.radius_m + half_h * half_h).sqrt();
        if !sphere_in_frustum(&planes, (middle, radius)) {
            continue;
        }
        for v in [
            centre.x, centre.y, centre.z, b.radius_m, strength, b.below_m, b.above_m, 0.0,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        count += 1;
    }
    count
}

/// The mask and apply stages. Group 0 is the view; the mask's group 1 is the records, the depth
/// and the normal, the apply's group 1 the mask.
pub(crate) const BLOB_WGSL: &str = r#"
struct BlobRecord {
    centre_radius: vec4<f32>,
    strength_below_above: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> blob_records: array<BlobRecord>;
@group(1) @binding(1) var blob_depth: texture_depth_2d;
@group(1) @binding(2) var blob_normal: texture_2d<f32>;

struct BlobVsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) record: u32,
};

// Corner c of the box is (c & 1, (c >> 1) & 1, (c >> 2) & 1). Triangles wind counter-clockwise
// seen from outside; the pipeline culls front faces, so the inside faces draw and a camera
// inside the box still sees it.
@vertex
fn vs_blob_mask(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> BlobVsOut {
    var corners = array<u32, 36>(
        1u, 3u, 7u, 1u, 7u, 5u,   0u, 6u, 2u, 0u, 4u, 6u,
        2u, 6u, 7u, 2u, 7u, 3u,   0u, 1u, 5u, 0u, 5u, 4u,
        4u, 5u, 7u, 4u, 7u, 6u,   0u, 2u, 3u, 0u, 3u, 1u);
    let c = corners[vi];
    let t = vec3<f32>(f32(c & 1u), f32((c >> 1u) & 1u), f32((c >> 2u) & 1u));
    let r = blob_records[ii];
    let radius = r.centre_radius.w;
    let lo = vec3<f32>(-radius, -r.strength_below_above.y, -radius);
    let hi = vec3<f32>(radius, r.strength_below_above.z, radius);
    let world = r.centre_radius.xyz + mix(lo, hi, t);
    var out: BlobVsOut;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.record = ii;
    return out;
}

fn blob_oct_decode(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x = n.x + select(t, -t, n.x >= 0.0);
    n.y = n.y + select(t, -t, n.y >= 0.0);
    return normalize(n);
}

fn blob_smooth(x: f32) -> f32 {
    let t = clamp(x, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// The twin is `blob_coverage`.
fn blob_coverage(r: BlobRecord, p: vec3<f32>, n: vec3<f32>) -> f32 {
    let centre = r.centre_radius.xyz;
    let d = length(p.xz - centre.xz) / max(r.centre_radius.w, 1e-6);
    let disc = 1.0 - blob_smooth(d);
    let h = p.y - centre.y;
    var height: f32;
    if (h > 0.0) {
        height = 1.0 - h / max(r.strength_below_above.z, 1e-6);
    } else {
        height = 1.0 + h / max(r.strength_below_above.y, 1e-6);
    }
    let facing = blob_smooth((n.y - 0.2) / 0.3);
    return clamp(r.strength_below_above.x * disc * clamp(height, 0.0, 1.0) * facing, 0.0, 1.0);
}

@fragment
fn fs_blob_mask(in: BlobVsOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.clip.xy);
    let d = textureLoad(blob_depth, px, 0);
    // The sky (reverse-Z depth 0) takes no blob.
    if (d <= 0.0) {
        discard;
    }
    // World point at the pixel centre (in.clip.xy is the centre); the depth may be allocated
    // larger than the render size (POST-18).
    let suv = in.clip.xy / u_view.viewport.xy;
    let h = u_view.inv_view_proj * vec4<f32>(suv.x * 2.0 - 1.0, 1.0 - suv.y * 2.0, d, 1.0);
    let world = h.xyz / h.w;
    let n = blob_oct_decode(textureLoad(blob_normal, px, 0).xy);
    let c = blob_coverage(blob_records[in.record], world, n);
    return vec4<f32>(c, c, c, c);
}
"#;

/// The apply stage: a full-screen triangle that outputs `1 − mask` for a multiply blend.
pub(crate) const BLOB_APPLY_WGSL: &str = r#"
@group(0) @binding(0) var blob_mask: texture_2d<f32>;

@vertex
fn vs_blob_apply(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_blob_apply(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let m = textureLoad(blob_mask, vec2<i32>(pos.xy), 0).x;
    return vec4<f32>(1.0 - m, 1.0 - m, 1.0 - m, 1.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;
    use euc_renderer::soft_disc_rgba;

    const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    #[test]
    fn blob_coverage_matches_the_soft_disc() {
        let n = euc_renderer::canvas::SOFT_DISC_SIZE;
        let rgba = soft_disc_rgba();
        let mut blob = BlobShadow::new(1.0);
        blob.strength = 1.0;
        let r = n as f32 * 0.5;
        for y in 0..n {
            for x in 0..n {
                let (dx, dz) = ((x as f32 + 0.5 - r) / r, (y as f32 + 0.5 - r) / r);
                let c = blob_coverage(&blob, Vec3::ZERO, Vec3::new(dx, 0.0, dz), UP);
                let disc = f32::from(rgba[((y * n + x) * 4 + 3) as usize]) / 255.0;
                assert!(
                    (c - disc).abs() <= 1.0 / 255.0,
                    "({x}, {y}): {c} against {disc}"
                );
            }
        }
        // Strength scales it.
        blob.strength = 0.6;
        assert!((blob_coverage(&blob, Vec3::ZERO, Vec3::ZERO, UP) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn blob_coverage_fades_with_height_and_facing() {
        let mut blob = BlobShadow::new(1.0);
        blob.strength = 1.0;
        let c = |p: Vec3, n: Vec3| blob_coverage(&blob, Vec3::ZERO, p, n);
        assert_eq!(c(Vec3::ZERO, UP), 1.0);
        // Half way down and half way up.
        assert!((c(Vec3::new(0.0, -0.25, 0.0), UP) - 0.5).abs() < 1e-6);
        assert!((c(Vec3::new(0.0, 0.125, 0.0), UP) - 0.5).abs() < 1e-6);
        // Out of reach.
        assert_eq!(c(Vec3::new(0.0, -0.5, 0.0), UP), 0.0);
        assert_eq!(c(Vec3::new(0.0, 0.3, 0.0), UP), 0.0);
        // Past the rim.
        assert_eq!(c(Vec3::new(1.0, 0.0, 0.0), UP), 0.0);
        // A wall and an overhang take none; a 45° slope (n·up 0.707) takes it whole.
        assert_eq!(c(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)), 0.0);
        assert_eq!(c(Vec3::ZERO, -UP), 0.0);
        let slope = Vec3::new(1.0, 1.0, 0.0).normalize_or_zero();
        assert_eq!(c(Vec3::ZERO, slope), 1.0);
        // Between 0.2 and 0.5 it is the smoothstep.
        let n = Vec3::new((1.0f32 - 0.35 * 0.35).sqrt(), 0.35, 0.0);
        assert!((c(Vec3::ZERO, n) - 0.5).abs() < 1e-5);
    }

    fn camera_at(position: WorldPos, look: Vec3) -> View {
        let p = position.0;
        let target = WorldPos(DVec3::new(
            p.x + f64::from(look.x),
            p.y + f64::from(look.y),
            p.z + f64::from(look.z),
        ));
        View::perspective(euc_renderer::ViewId(0), position, 1.2, 64, 64).looking_at(target)
    }

    #[test]
    fn blobs_are_culled_by_view_and_distance() {
        let blob = BlobShadow::new(0.5);
        let source = |x: f64, z: f64| BlobSource {
            position: at(x, 0.0, z),
            blob,
            scale: 1.0,
        };
        // Looking down −Z from 2 m up.
        let view = camera_at(at(0.0, 2.0, 0.0), Vec3::new(0.0, -0.2, -1.0));
        let count = |sources: &[BlobSource], limit: f32| {
            let mut out = Vec::new();
            let n = view_records(sources, at(0.0, 0.0, 0.0), &view, limit, &mut out);
            assert_eq!(out.len(), n as usize * BLOB_RECORD_BYTES);
            (n, out)
        };
        // In front, behind, and far.
        assert_eq!(count(&[source(0.0, -10.0)], 100.0).0, 1);
        assert_eq!(count(&[source(0.0, 10.0)], 100.0).0, 0);
        assert_eq!(count(&[source(0.0, -200.0)], 100.0).0, 0);
        // The fade band: whole to 90 m, half at 95 m, none from 100 m.
        let strength = |z: f64| {
            let (n, out) = count(&[source(0.0, z)], 100.0);
            if n == 0 {
                return 0.0;
            }
            f32::from_le_bytes(out[16..20].try_into().unwrap())
        };
        assert!((strength(-50.0) - 0.6).abs() < 1e-6);
        let d95 = (95.0f64 * 95.0 - 4.0).sqrt();
        assert!((strength(-d95) - 0.3).abs() < 1e-3);
        let d100 = (100.0f64 * 100.0 - 4.0).sqrt();
        assert_eq!(strength(-d100 - 0.01), 0.0);
        // Not finite: dropped and not listed.
        let nan = BlobSource {
            position: at(f64::NAN, 0.0, -10.0),
            ..source(0.0, -10.0)
        };
        assert_eq!(count(&[nan], 100.0).0, 0);
        assert_eq!(listed(&[nan, source(0.0, -10.0)]), 1);
        // A faded character's blob: its scale multiplies the strength; 0 draws nothing.
        let faded = BlobSource {
            scale: 0.0,
            ..source(0.0, -10.0)
        };
        assert_eq!(count(&[faded], 100.0).0, 0);
    }

    #[test]
    fn blob_records_pack_relative_to_the_origin() {
        let mut blob = BlobShadow::new(0.75);
        blob.below_m = 0.4;
        blob.above_m = 0.2;
        let origin = at(1000.0, 5.0, -2000.0);
        let source = BlobSource {
            position: at(1001.0, 5.5, -2010.0),
            blob,
            scale: 0.5,
        };
        let view = camera_at(at(1000.0, 7.0, -2000.0), Vec3::new(0.0, -0.2, -1.0));
        let mut out = Vec::new();
        assert_eq!(view_records(&[source], origin, &view, 100.0, &mut out), 1);
        let words: Vec<f32> = out
            .chunks(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert_eq!(words, vec![1.0, 0.5, -10.0, 0.75, 0.3, 0.4, 0.2, 0.0]);
    }

    #[test]
    fn blob_shadow_setters_refuse_bad_values() {
        assert!(BlobShadow::new(0.5).validate().is_ok());
        for bad in [
            BlobShadow::new(0.0),
            BlobShadow::new(-1.0),
            BlobShadow::new(f32::NAN),
            BlobShadow::new(f32::INFINITY),
            BlobShadow {
                strength: 1.5,
                ..BlobShadow::new(0.5)
            },
            BlobShadow {
                strength: f32::NAN,
                ..BlobShadow::new(0.5)
            },
            BlobShadow {
                below_m: -0.1,
                ..BlobShadow::new(0.5)
            },
            BlobShadow {
                above_m: f32::INFINITY,
                ..BlobShadow::new(0.5)
            },
        ] {
            assert!(matches!(
                bad.validate(),
                Err(CharacterError::InvalidBlobShadow)
            ));
        }
        let blobs = BlobShadows::default();
        assert!(blobs.add(at(0.0, 0.0, 0.0), BlobShadow::new(0.0)).is_err());
        let id = blobs.add(at(0.0, 0.0, 0.0), BlobShadow::new(0.5)).unwrap();
        assert!(blobs.set(id, BlobShadow::new(-1.0)).is_err());
        assert!(blobs.remove(id));
        assert!(!blobs.remove(id));
        // A dead id stays dead after its slot is reused.
        let again = blobs.add(at(0.0, 0.0, 0.0), BlobShadow::new(0.5)).unwrap();
        assert_ne!(again, id);
        assert!(matches!(
            blobs.set_position(id, at(1.0, 0.0, 0.0)),
            Err(CharacterError::UnknownBlob(_))
        ));
        assert_eq!(blobs.len(), 1);
    }
}
