//! Shadow maps that keep their still casters from frame to frame (LGT-60), for maps made while
//! playing, which nothing could bake ahead.
//!
//! Every shadow map has a second, kept layer that holds only its still casters. The layer is
//! drawn when what it would hold changes and copied into the map after that; the casters that
//! move are drawn on top each frame, and a map nothing moves in is not touched at all. The sun's
//! cascades are fitted round the camera with room to spare, so a camera that turns or walks a
//! little keeps the same maps.
//!
//! This module is the CPU half and pure: which casters are still, when a cascade is fitted
//! again, what a map's content is (a key) and what each map draws this frame.

use euc_math::{Vec3, WorldPos};
use euc_renderer::{GpuScene, MaskedShadowDraw, Projection, View, ViewId};

use crate::shadow::{facing, slice_sphere, Caster, ShadowMap};

/// How shadow maps keep their still casters (`r.shadow.keep_*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeepSettings {
    /// Room round each cascade, as a share of what it must cover: how far the camera walks
    /// before the cascade is fitted and drawn again.
    pub margin: f32,
    /// Frames without a change before a caster counts as still.
    pub after_frames: u32,
    /// Degrees the sun turns before the kept maps follow it.
    pub sun_deg: f32,
}

/// One mixing step of a 64-bit hash (splitmix64's finaliser).
fn mix(h: u64, v: u64) -> u64 {
    let mut z = (h ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The standard hash of `value`, which is the same in every run.
fn hashed(value: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// A still caster and the hash of everything that decides its shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StillCaster {
    pub caster: Caster,
    pub hash: u64,
}

/// `casters` as the still ones and the rest, each in its order. A caster is still once it has
/// kept its place, shape and joints for `after_frames` frames; a compact static instance always
/// is; and one whose alpha-tested material can change without a write never is.
pub fn split_still(
    casters: &[Caster],
    scene: &GpuScene,
    masked: &[MaskedShadowDraw],
    after_frames: u32,
) -> (Vec<StillCaster>, Vec<Caster>) {
    // Per masked material, what its cut depends on; `None` when it cannot be kept.
    let cuts: std::collections::BTreeMap<_, _> = masked
        .iter()
        .rev()
        .map(|m| (m.material, (m.bind_group, m.pipelines, m.revision)))
        .collect();
    let (mut still, mut moving) = (Vec::with_capacity(casters.len()), Vec::new());
    for c in casters {
        let changed = scene.slot_changed(c.slot).unwrap_or(u64::MAX);
        let settled =
            changed == 0 || scene.frames().saturating_sub(changed) >= u64::from(after_frames);
        let cut = match cuts.get(&c.material) {
            None => Some(0),
            Some((_, _, None)) => None,
            Some((group, pipelines, Some(revision))) => Some(hashed(&(group, pipelines, revision))),
        };
        match (settled, cut, scene.slot_instance(c.slot)) {
            (true, Some(cut), Some(id)) => {
                let words = [
                    id.to_bits(),
                    changed,
                    u64::from(c.first_index) << 32 | u64::from(c.index_count),
                    c.base_vertex as u32 as u64,
                    u64::from(c.material.0),
                    cut,
                    // The range alone does not name the mesh: another can take its place.
                    hashed(&scene.slot_mesh(c.slot)),
                ];
                let hash = words.into_iter().fold(0, mix);
                still.push(StillCaster { caster: *c, hash });
            }
            _ => moving.push(*c),
        }
    }
    (still, moving)
}

/// What a map's kept layer holds: its view and the still casters in it, whatever order they are
/// in (an instance's slot, and so its place in the list, moves when another is despawned).
pub fn map_key(map: &ShadowMap, still: impl Iterator<Item = u64>) -> u64 {
    let v = &map.view;
    let (p, q) = (v.position.0, v.rotation);
    let mut key = [p.x, p.y, p.z]
        .into_iter()
        .map(f64::to_bits)
        .chain([q.x, q.y, q.z, q.w].map(|v| u64::from(v.to_bits())))
        .chain([u64::from(v.width)])
        .fold(1, mix);
    let shape = match v.projection {
        Projection::Perspective { fov_y, near, far } => [fov_y, near, far.unwrap_or(0.0), 0.0],
        Projection::Orthographic { height, near, far } => [height, near, far, 1.0],
    };
    key = shape
        .into_iter()
        .fold(key, |k, v| mix(k, u64::from(v.to_bits())));
    let (sum, count) = still.fold((0u64, 0u64), |(s, n), h| (s.wrapping_add(h), n + 1));
    mix(mix(key, sum), count)
}

/// What one map draws this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapPlan {
    /// Every caster straight into the map, as with nothing kept: what the map holds changed on
    /// this frame and the one before, so a kept layer would not live to be used.
    Whole,
    /// The still casters into the kept layer when `redraw`, the layer into the map when `copy`,
    /// then the moving casters on top.
    Kept { redraw: bool, copy: bool },
}

/// One map's kept layer, from frame to frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeptMap {
    /// The key of what the kept layer holds.
    drawn: Option<u64>,
    /// Last frame's key, and whether it was a change that needed a draw.
    seen: Option<u64>,
    changed: bool,
    /// The map itself holds the kept layer and nothing else.
    clean: bool,
}

impl KeptMap {
    /// Plans a frame whose still casters give `key`, with or without `moving` casters.
    pub fn plan(&mut self, key: u64, moving: bool) -> MapPlan {
        let valid = self.drawn == Some(key);
        let same = self.seen == Some(key);
        self.seen = Some(key);
        if !valid && !same && std::mem::replace(&mut self.changed, true) {
            self.clean = false;
            return MapPlan::Whole;
        }
        self.changed = !valid && !same;
        let copy = !valid || !self.clean;
        self.drawn = Some(key);
        self.clean = !moving;
        MapPlan::Kept {
            redraw: !valid,
            copy,
        }
    }
}

/// What a kept cascade was fitted to.
#[derive(Clone, Debug)]
pub struct KeptCascade {
    /// The camera then, the radius it had to cover and the light's direction.
    centre: WorldPos,
    radius: f32,
    light_dir: Vec3,
    margin: f32,
    view: View,
    texel_m: f32,
    depth_m: f32,
    /// Half the side of the square it covers, across the light and along it.
    reach: f32,
}

/// The sphere round the camera that holds the slice of `main` out to `far` whichever way the
/// camera turns. An orthographic view does not turn about a point, so its slice's own sphere.
fn turning_sphere(main: &View, near: f32, far: f32) -> (WorldPos, f32) {
    match main.projection {
        Projection::Perspective { fov_y, .. } => {
            let (ty, aspect) = ((fov_y * 0.5).tan(), main.aspect());
            let r = far * (1.0 + ty * ty * (1.0 + aspect * aspect)).sqrt();
            (main.position, r)
        }
        Projection::Orthographic { .. } => {
            let (offset, r) = slice_sphere(main, main.position, near, far);
            (main.position.offset(offset), r)
        }
    }
}

impl KeptCascade {
    /// Whether the cascade still serves a slice of radius `radius` about `centre` lit along
    /// `dir`: the slice inside it, no less than half its size (so zooming in keeps the maps and
    /// staying zoomed far in sharpens them), and the sun within `sun_deg`.
    fn serves(&self, centre: WorldPos, radius: f32, dir: Vec3, keep: &KeepSettings) -> bool {
        let d = centre.relative_to(self.centre);
        let room = self.reach - radius;
        // The least turn an `f32` dot product tells apart is about 0.03 degrees, so a sun held
        // still passes whatever `sun_deg` is.
        let turned = self.light_dir.dot(dir).clamp(-1.0, 1.0).acos().to_degrees();
        self.margin == keep.margin
            && d.length() <= room.max(0.0)
            && radius * 2.0 >= self.radius
            && (dir == self.light_dir || turned < keep.sun_deg)
    }

    fn fit(
        centre: WorldPos,
        origin: WorldPos,
        radius: f32,
        dir: Vec3,
        res: u32,
        pullback_m: f32,
        margin: f32,
    ) -> Self {
        let rotation = facing(dir);
        let (right, up) = (rotation.rotate(Vec3::X), rotation.rotate(Vec3::Y));
        let reach = radius * (1.0 + margin);
        // As `fit_cascades`: a spare texel each side, and the centre on whole texels, so the
        // shadow edges stay where they were when the cascade is fitted again.
        let texel = 2.0 * reach / res.saturating_sub(2).max(1) as f32;
        let at = centre.relative_to(origin);
        let snap = |v: f32| (v / texel).floor() * texel - v;
        let snapped = at + right * snap(at.dot(right)) + up * snap(at.dot(up));
        let depth_m = 2.0 * reach + pullback_m;
        let mut view = View::shadow(
            ViewId(0),
            origin.offset(snapped - dir * (reach + pullback_m)),
            texel * res as f32,
            depth_m,
            res,
        );
        view.rotation = rotation;
        Self {
            centre,
            radius,
            light_dir: dir,
            margin,
            view,
            texel_m: texel,
            depth_m,
            reach,
        }
    }

    fn map(&self, origin: WorldPos) -> ShadowMap {
        ShadowMap {
            view: self.view.clone(),
            view_proj: self.view.view_proj(origin),
            texel_m: self.texel_m,
            depth_m: self.depth_m,
            sphere: (self.centre.relative_to(origin), self.reach),
        }
    }
}

/// The sun's cascades for `main` as [`crate::shadow::fit_cascades`] lays them out, but round the
/// camera with `keep.margin` to spare, each taken from `kept` while it still serves.
#[allow(clippy::too_many_arguments)]
pub fn keep_cascades(
    kept: &mut Vec<KeptCascade>,
    main: &View,
    origin: WorldPos,
    light_dir: Vec3,
    splits: &[f32],
    near: f32,
    resolution: u32,
    pullback_m: f32,
    keep: &KeepSettings,
) -> Vec<ShadowMap> {
    let dir = light_dir.normalize_or_zero();
    if dir.length() < 0.5 {
        kept.clear();
        return Vec::new();
    }
    kept.truncate(splits.len());
    let res = resolution.max(1);
    let mut start = near;
    for (i, &end) in splits.iter().enumerate() {
        let (centre, radius) = turning_sphere(main, start, end);
        start = end;
        let held = kept
            .get(i)
            .is_some_and(|k| k.view.width == res && k.serves(centre, radius, dir, keep));
        if held {
            continue;
        }
        let fitted = KeptCascade::fit(centre, origin, radius, dir, res, pullback_m, keep.margin);
        match kept.get_mut(i) {
            Some(slot) => *slot = fitted,
            None => kept.push(fitted),
        }
    }
    kept.iter().map(|k| k.map(origin)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shadow::{cascade_splits, spot_shadow};
    use euc_math::DVec3;
    use euc_renderer::Mat4Ext;

    const KEEP: KeepSettings = KeepSettings {
        margin: 0.25,
        after_frames: 30,
        sun_deg: 0.25,
    };

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    #[test]
    fn a_map_is_drawn_once_and_then_only_where_something_moves() {
        let mut map = KeptMap::default();
        let kept = |redraw, copy| MapPlan::Kept { redraw, copy };
        assert_eq!(map.plan(1, false), kept(true, true));
        // Nothing moves: nothing is drawn or copied.
        assert_eq!(map.plan(1, false), kept(false, false));
        // A caster walks in: it is drawn over the map as it is, then over a fresh copy.
        assert_eq!(map.plan(1, true), kept(false, false));
        assert_eq!(map.plan(1, true), kept(false, true));
        // It leaves: one copy wipes it.
        assert_eq!(map.plan(1, false), kept(false, true));
        assert_eq!(map.plan(1, false), kept(false, false));
        // One change: drawn again once.
        assert_eq!(map.plan(2, false), kept(true, true));
        assert_eq!(map.plan(2, false), kept(false, false));
    }

    #[test]
    fn content_that_changes_every_frame_is_drawn_straight_into_the_map() {
        let mut map = KeptMap::default();
        for _ in 0..2 {
            map.plan(1, false);
        }
        assert!(matches!(
            map.plan(2, false),
            MapPlan::Kept { redraw: true, .. }
        ));
        for key in 3..10 {
            assert_eq!(map.plan(key, false), MapPlan::Whole);
        }
        // Once it holds still for a frame it is kept again.
        assert_eq!(
            map.plan(9, false),
            MapPlan::Kept {
                redraw: true,
                copy: true
            }
        );
        assert_eq!(
            map.plan(9, false),
            MapPlan::Kept {
                redraw: false,
                copy: false
            }
        );
    }

    #[test]
    fn cascades_hold_while_the_camera_turns_and_walks_a_little() {
        let sun = Vec3::new(-0.3, -1.0, -0.2);
        let splits = cascade_splits(0.6, 60.0, 2);
        let mut kept = Vec::new();
        let mut fit = |eye: WorldPos, target: WorldPos, fov: f32, sun: Vec3| {
            let view = View::perspective(ViewId(0), eye, fov, 160, 90).looking_at(target);
            let maps = keep_cascades(
                &mut kept,
                &view,
                WorldPos::ORIGIN,
                sun,
                &splits,
                0.1,
                1024,
                100.0,
                &KEEP,
            );
            // Whatever is held covers the slice's corners.
            let (fwd, right, up) = (
                view.rotation.rotate(Vec3::FORWARD),
                view.rotation.rotate(Vec3::X),
                view.rotation.rotate(Vec3::Y),
            );
            let e = view.position.relative_to(WorldPos::ORIGIN);
            let ty = (fov * 0.5).tan();
            for (map, split) in maps.iter().zip(&splits) {
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let p = e
                        + fwd * *split
                        + right * (sx * ty * view.aspect() * split)
                        + up * (sy * ty * split);
                    let c = map.view_proj.clip_point(p);
                    assert!(c[0].abs() <= 1.0 && c[1].abs() <= 1.0, "{c:?}");
                    assert!(c[2] > 0.0 && c[2] < 1.0, "{c:?}");
                }
            }
            maps
        };
        let first = fit(at(0.0, 2.0, 0.0), at(0.0, 2.0, -10.0), 1.0, sun);
        assert_eq!(first.len(), 2);
        // A full turn, a short step and a zoom keep both.
        for (x, z) in [(10.0, 0.0), (0.0, 10.0), (-10.0, 0.0)] {
            assert_eq!(fit(at(0.0, 2.0, 0.0), at(x, 2.0, z), 1.0, sun), first);
        }
        assert_eq!(fit(at(1.0, 2.0, 0.0), at(9.0, 2.0, 0.0), 1.0, sun), first);
        assert_eq!(fit(at(0.0, 2.0, 0.0), at(9.0, 2.0, 0.0), 0.8, sun), first);
        // A few metres fit the near cascade again and keep the far one.
        let walked = fit(at(4.0, 2.0, 0.0), at(9.0, 2.0, 0.0), 1.0, sun);
        assert_ne!(walked[0], first[0]);
        assert_eq!(walked[1], first[1]);
        // The sun turns a tenth of a degree: held; a degree: both fitted again.
        let turned =
            |deg: f32| euc_math::Quat::from_axis_angle(Vec3::X, deg.to_radians()).rotate(sun);
        let eye = (at(4.0, 2.0, 0.0), at(9.0, 2.0, 0.0));
        assert_eq!(fit(eye.0, eye.1, 1.0, turned(0.1)), walked);
        let noon = fit(eye.0, eye.1, 1.0, turned(1.0));
        assert!(noon[0] != walked[0] && noon[1] != walked[1]);
    }

    #[test]
    fn a_maps_key_follows_its_view_and_casters_in_any_order() {
        let spot = |x: f64| {
            spot_shadow(
                at(x, 5.0, 0.0),
                WorldPos::ORIGIN,
                Vec3::new(0.0, -1.0, 0.0),
                0.5,
                10.0,
                512,
            )
        };
        let key = |x, casters: &[u64]| map_key(&spot(x), casters.iter().copied());
        assert_eq!(key(0.0, &[3, 5, 9]), key(0.0, &[9, 3, 5]));
        assert_ne!(key(0.0, &[3, 5, 9]), key(0.0, &[3, 5]));
        assert_ne!(key(0.0, &[3, 5, 9]), key(0.0, &[3, 5, 8]));
        assert_ne!(key(0.0, &[3]), key(1.0, &[3]));
        assert_ne!(key(0.0, &[]), key(0.0, &[0]));
    }
}
