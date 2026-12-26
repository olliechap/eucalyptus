//! Shadow maps: stabilised cascades for the sun, perspective maps for spot lights and cube faces
//! for point lights, and the CPU caster culling that fills their draw lists.

use std::collections::BTreeMap;

use euc_geometry::{CasterForm, CasterSwitch, ImpostorId};
use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::math::look_rotation;
use euc_renderer::shaders::draw_entry;
use euc_renderer::{
    GpuScene, Mat4, MaterialId, Projection, View, ViewId, ViewKind, FLAG_CAST_SHADOW, FLAG_HIDDEN,
    MATERIAL_FLAG_TRANSLUCENT,
};

/// Cascade split distances: `count` far planes spaced logarithmically from `near` to `far`.
pub fn cascade_splits(near: f32, far: f32, count: u32) -> Vec<f32> {
    if count == 0 || far <= near || near <= 0.0 {
        return Vec::new();
    }
    (1..=count)
        .map(|i| {
            let t = i as f32 / count as f32;
            near * (far / near).powf(t)
        })
        .collect()
}

/// The cascade that covers view-space distance `depth`: the first whose far split is beyond
/// it. `None` past the last split, where the sun is unshadowed.
pub fn select_cascade(splits: &[f32], depth: f32) -> Option<usize> {
    splits.iter().position(|split| depth < *split)
}

/// The near plane the cascade splits start from: the log split puts the first split too close
/// to the camera when it starts at the camera's 0.1 m, so it starts at 1/100 of the shadow
/// distance, at least the camera's near plane.
pub fn split_near(camera_near: f32, distance: f32) -> f32 {
    camera_near.max(distance / 100.0).max(0.01)
}

/// One shadow map: the light's view, its clip-from-world matrix (relative to the GPU scene
/// origin) and the world size of one texel (at 1 m for perspective maps).
#[derive(Clone, Debug, PartialEq)]
pub struct ShadowMap {
    pub view: View,
    pub view_proj: Mat4,
    pub texel_m: f32,
    /// Depth range in metres for orthographic maps; near plane for perspective ones.
    pub depth_m: f32,
    /// Bounding sphere of what the map covers (cascades), relative to the origin.
    pub sphere: (Vec3, f32),
}

/// A rotation whose −Z is `forward`.
pub(crate) fn facing(forward: Vec3) -> Quat {
    let forward = forward.normalize_or_zero();
    let up = if forward.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    look_rotation(Vec3::ZERO, forward, up)
}

/// The squared tangent from the view axis to the picture's farthest corner, over the squared
/// tangent of half its height.
pub(crate) fn lens_spread(main: &View) -> f32 {
    let [x, y] = main.lens_ndc().map(|v| 1.0 + v.abs());
    let x = main.aspect() * x;
    y * y + x * x
}

/// The bounding sphere of the slice of `main` between view distances `near` and `far`, centred
/// on the view axis; its radius does not change as the camera turns.
pub fn slice_sphere(main: &View, origin: WorldPos, near: f32, far: f32) -> (Vec3, f32) {
    let eye = main.position.relative_to(origin);
    let forward = main.rotation.rotate(Vec3::FORWARD);
    match main.projection {
        Projection::Perspective { fov_y, .. } => {
            let ty = (fov_y * 0.5).tan();
            let k2 = ty * ty * lens_spread(main);
            let mut zc = (far + near) * (1.0 + k2) * 0.5;
            if zc > far {
                zc = far;
            }
            let b2 = k2 * far * far;
            let r = ((far - zc) * (far - zc) + b2).sqrt();
            (eye + forward * zc, r)
        }
        Projection::Orthographic { height, .. } => {
            let [x, y] = main.lens_ndc().map(|v| 1.0 + v.abs());
            let h = height * 0.5;
            let w = h * main.aspect() * x;
            let h = h * y;
            let half_depth = (far - near) * 0.5;
            (
                eye + forward * (near + half_depth),
                (w * w + h * h + half_depth * half_depth).sqrt(),
            )
        }
    }
}

/// Stabilised cascades for a sun whose light travels along `light_dir`. Each covers its slice's
/// bounding sphere, `resolution` texels across, with its centre snapped to whole texels in light
/// space, so neither turning nor moving the camera makes the shadow edges crawl. The light's eye
/// sits `pullback_m` beyond the sphere so casters between the sun and the slice are drawn.
pub fn fit_cascades(
    main: &View,
    origin: WorldPos,
    light_dir: Vec3,
    splits: &[f32],
    near: f32,
    resolution: u32,
    pullback_m: f32,
) -> Vec<ShadowMap> {
    let dir = light_dir.normalize_or_zero();
    if dir.length() < 0.5 {
        return Vec::new();
    }
    let rotation = facing(dir);
    let right = rotation.rotate(Vec3::X);
    let up = rotation.rotate(Vec3::Y);
    let res = resolution.max(1);
    let mut start = near;
    splits
        .iter()
        .map(|&end| {
            let (center, radius) = slice_sphere(main, origin, start, end);
            start = end;
            // One spare texel on each side keeps the sphere inside after snapping.
            let texel = 2.0 * radius / res.saturating_sub(2).max(1) as f32;
            let (cx, cy) = (center.dot(right), center.dot(up));
            let snap = |v: f32| (v / texel).floor() * texel - v;
            let snapped = center + right * snap(cx) + up * snap(cy);
            let eye = snapped - dir * (radius + pullback_m);
            let depth = 2.0 * radius + pullback_m;
            let extent = texel * res as f32;
            let mut view = View::shadow(ViewId(0), origin.offset(eye), extent, depth, res);
            view.rotation = rotation;
            let view_proj = view.view_proj(origin);
            ShadowMap {
                view,
                view_proj,
                texel_m: texel,
                depth_m: depth,
                sphere: (snapped, radius),
            }
        })
        .collect()
}

/// Near plane of local light shadow maps.
pub const LOCAL_NEAR_M: f32 = 0.05;

fn perspective_map(
    position: WorldPos,
    origin: WorldPos,
    rotation: Quat,
    fov: f32,
    range: f32,
    res: u32,
) -> ShadowMap {
    let res = res.max(1);
    let far = range.max(LOCAL_NEAR_M * 2.0);
    let view = View {
        id: ViewId(0),
        kind: ViewKind::Shadow,
        position,
        rotation,
        projection: Projection::Perspective {
            fov_y: fov,
            near: LOCAL_NEAR_M,
            far: Some(far),
        },
        width: res,
        height: res,
        output_width: res,
        output_height: res,
        alloc_width: res,
        alloc_height: res,
        jitter: [0.0; 2],
        lens_shift: [0.0; 2],
        target: Default::default(),
        fade: Default::default(),
    };
    let view_proj = view.view_proj(origin);
    let p = position.relative_to(origin);
    ShadowMap {
        view,
        view_proj,
        texel_m: 2.0 * (fov * 0.5).tan() / res as f32,
        depth_m: LOCAL_NEAR_M,
        sphere: (p, far),
    }
}

/// The shadow map of a spot light: a perspective view down its axis, a little wider than its
/// cone so filtering at the edge stays inside the map.
pub fn spot_shadow(
    position: WorldPos,
    origin: WorldPos,
    direction: Vec3,
    outer_angle: f32,
    range: f32,
    res: u32,
) -> ShadowMap {
    let margin = 4.0 / res.max(1) as f32;
    let fov = (2.0 * outer_angle + margin).clamp(0.05, 3.0);
    perspective_map(position, origin, facing(direction), fov, range, res)
}

/// Cube face axes in the order the shaders index them: +X, −X, +Y, −Y, +Z, −Z.
pub const CUBE_AXES: [Vec3; 6] = [
    Vec3::X,
    Vec3::new(-1.0, 0.0, 0.0),
    Vec3::Y,
    Vec3::new(0.0, -1.0, 0.0),
    Vec3::Z,
    Vec3::new(0.0, 0.0, -1.0),
];

/// The face of a cube map that direction `v` lands on.
pub fn cube_face(v: Vec3) -> usize {
    let a = Vec3::new(v.x.abs(), v.y.abs(), v.z.abs());
    if a.x >= a.y && a.x >= a.z {
        if v.x >= 0.0 {
            0
        } else {
            1
        }
    } else if a.y >= a.z {
        if v.y >= 0.0 {
            2
        } else {
            3
        }
    } else if v.z >= 0.0 {
        4
    } else {
        5
    }
}

/// The six shadow maps of a point light, one per cube face, each a little wider than 90° so
/// filtering near a face edge stays inside it.
pub fn point_shadow(position: WorldPos, origin: WorldPos, range: f32, res: u32) -> [ShadowMap; 6] {
    let fov = 2.0 * (1.0 + 4.0 / res.max(1) as f32).atan();
    CUBE_AXES.map(|axis| perspective_map(position, origin, facing(axis), fov, range, res))
}

/// A shadow caster from the GPU scene: its slot, LOD 0 mesh range and bounding sphere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caster {
    pub material: MaterialId,
    pub skinned: bool,
    pub first_index: u32,
    pub base_vertex: i32,
    pub index_count: u32,
    pub slot: u32,
    pub center: Vec3,
    pub radius: f32,
    /// The impostor's share in sixteenths while the caster cross-fades to its impostor
    /// (LGT-19), carried in its draw entry; 0 otherwise.
    pub fade: u32,
}

impl Caster {
    /// Its entry in a map's visible list: the slot at LOD 0, with its share while it fades
    /// (`euc_renderer::shaders::draw_entry`).
    pub fn entry(&self) -> u32 {
        draw_entry(self.slot, 0, self.fade).unwrap_or(self.slot)
    }
}

/// A caster drawn as its geometry's impostor (LGT-19): the impostor, its draw entry (the slot,
/// with the impostor's share while it fades) and the caster's bounding sphere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpostorCaster {
    pub impostor: ImpostorId,
    pub entry: u32,
    pub center: Vec3,
    pub radius: f32,
}

/// `casters` as a view whose camera is at `eye` casts them through `switch` (LGT-19): the
/// meshes, the meshes that cross-fade with their impostor (each with its share), and the
/// impostors, sorted by impostor. `band_m` is the cross-fade band, 0 for the hard switch.
/// Each caster's distance is measured once, from `eye` to its bounds' centre, as the instance
/// cull measures it. An empty switch returns `casters` as they are.
pub fn switch_casters(
    casters: &[Caster],
    switch: &CasterSwitch,
    eye: Vec3,
    band_m: f32,
) -> (Vec<Caster>, Vec<Caster>, Vec<ImpostorCaster>) {
    if switch.is_empty() {
        return (casters.to_vec(), Vec::new(), Vec::new());
    }
    let mut meshes = Vec::with_capacity(casters.len());
    let mut fading = Vec::new();
    let mut impostors = Vec::new();
    for c in casters {
        let impostor = |impostor, fade| ImpostorCaster {
            impostor,
            entry: draw_entry(c.slot, 0, fade).unwrap_or(c.slot),
            center: c.center,
            radius: c.radius,
        };
        match switch.form(c.slot, (c.center - eye).length(), band_m) {
            CasterForm::Mesh => meshes.push(*c),
            CasterForm::Impostor(id) => impostors.push(impostor(id, 0)),
            CasterForm::Fading(id, fade) => {
                fading.push(Caster { fade, ..*c });
                impostors.push(impostor(id, fade));
            }
        }
    }
    impostors.sort_by_key(|c| c.impostor);
    (meshes, fading, impostors)
}

/// One caster group after the impostor switch: its meshes and its cross-fading meshes.
pub type SwitchedGroup = (Vec<Caster>, Vec<Caster>);

/// [`group_casters`]' groups through `switch` from a camera at `eye` (LGT-19): per group, its
/// meshes and its cross-fading meshes; and every group's impostor casters, sorted by impostor.
/// Group 0 (solid casters) takes the switch's band. Masked groups take the hard switch: the
/// materials' alpha-tested shadow stage does not leave an impostor's texels, so a masked
/// caster is its mesh before its impostor distance and its impostor from it.
pub fn switch_groups(
    groups: Vec<Vec<Caster>>,
    switch: &CasterSwitch,
    eye: Vec3,
) -> (Vec<SwitchedGroup>, Vec<ImpostorCaster>) {
    let mut out = Vec::with_capacity(groups.len());
    let mut impostors = Vec::new();
    for (group, list) in groups.into_iter().enumerate() {
        if switch.is_empty() {
            out.push((list, Vec::new()));
            continue;
        }
        let band = if group == 0 { switch.band_m() } else { 0.0 };
        let (meshes, fading, casters) = switch_casters(&list, switch, eye, band);
        impostors.extend(casters);
        out.push((meshes, fading));
    }
    impostors.sort_by_key(|c| c.impostor);
    (out, impostors)
}

/// One map's impostor draws: `(impostor, first entry, casters)`, a run of draw entries each.
pub type ImpostorRuns = Vec<(ImpostorId, u32, u32)>;

/// Culls `casters` (sorted by impostor) against every map and appends each kept one's draw entry
/// to `entries`, in one run per impostor and map. Returns each map's runs.
pub fn build_impostor_draws(
    casters: &[ImpostorCaster],
    maps: &[[[f32; 4]; 6]],
    entries: &mut Vec<u8>,
) -> Vec<ImpostorRuns> {
    maps.iter()
        .map(|planes| {
            let mut runs: ImpostorRuns = Vec::new();
            for c in casters {
                if !sphere_in_frustum(planes, c.center, c.radius) {
                    continue;
                }
                let at = (entries.len() / 4) as u32;
                entries.extend(c.entry.to_le_bytes());
                match runs.last_mut() {
                    Some((id, _, n)) if *id == c.impostor => *n += 1,
                    _ => runs.push((c.impostor, at, 1)),
                }
            }
            runs
        })
        .collect()
}

/// Every visible instance that casts shadows, sorted by mesh so draws group.
pub fn collect_casters(scene: &GpuScene) -> Vec<Caster> {
    let mut casters: Vec<Caster> = scene
        .draw_items()
        .filter(|(_, _, flags)| flags & FLAG_CAST_SHADOW != 0 && flags & FLAG_HIDDEN == 0)
        // Translucent instances cast no shadow (REND-07); the shadow pipelines drop them too.
        .filter(|(slot, _, _)| {
            scene
                .slot_material(*slot)
                .is_none_or(|m| scene.uploaded_material_flags(m) & MATERIAL_FLAG_TRANSLUCENT == 0)
        })
        .filter_map(|(slot, geometry, _)| {
            let range = scene.meshes().lod_range(geometry, 0)?;
            let (center, radius) = scene.slot_bounds(slot)?;
            Some(Caster {
                material: scene.slot_material(slot).unwrap_or_default(),
                skinned: range.skinned,
                first_index: range.first_index,
                base_vertex: range.base_vertex,
                index_count: range.index_count,
                slot,
                center,
                radius,
                fade: 0,
            })
        })
        .collect();
    casters.sort_by_key(|c| {
        (
            c.skinned,
            c.first_index,
            c.base_vertex,
            c.index_count,
            c.slot,
        )
    });
    casters
}

/// `casters` by shadow pipeline, in one pass (MAT-21): group 0 draws solid, group `k + 1` with
/// the alpha-tested pipeline of `masked[k]`, the first entry for its material. Each group keeps
/// the casters' order, so draws still group by mesh.
pub fn group_casters(casters: &[Caster], masked: &[MaterialId]) -> Vec<Vec<Caster>> {
    let mut group_of: BTreeMap<MaterialId, usize> = BTreeMap::new();
    for (k, material) in masked.iter().enumerate() {
        group_of.entry(*material).or_insert(k + 1);
    }
    let mut groups = vec![Vec::new(); masked.len() + 1];
    for c in casters {
        groups[group_of.get(&c.material).copied().unwrap_or(0)].push(*c);
    }
    groups
}

/// True when the sphere is not entirely outside any of `planes`.
pub fn sphere_in_frustum(planes: &[[f32; 4]; 6], center: Vec3, radius: f32) -> bool {
    planes
        .iter()
        .all(|p| p[0] * center.x + p[1] * center.y + p[2] * center.z + p[3] >= -radius)
}

/// One shadow map's draws: `(byte offset into the args buffer, draw count)` for static and
/// skinned meshes.
pub type LayerDraws = [(u64, u32); 2];

/// Bytes per indexed indirect draw.
const ARGS_STRIDE: usize = 20;

/// Culls `casters` against every map and appends indexed indirect args (one instanced draw per
/// mesh) and visible entries ([`Caster::entry`]: the slot at LOD 0) for each. Returns each
/// map's draws.
pub fn build_caster_draws(
    casters: &[Caster],
    maps: &[[[f32; 4]; 6]],
    args: &mut Vec<u8>,
    visible: &mut Vec<u8>,
) -> Vec<LayerDraws> {
    let mut out = Vec::with_capacity(maps.len());
    for planes in maps {
        let mut draws: LayerDraws = [(0, 0); 2];
        for (bin, skinned) in [false, true].into_iter().enumerate() {
            let offset = args.len() as u64;
            let mut count = 0u32;
            let mut run: Option<(Caster, u32, u32)> = None; // (key caster, first, instances)
            let flush = |run: Option<(Caster, u32, u32)>, args: &mut Vec<u8>, count: &mut u32| {
                if let Some((c, first, n)) = run {
                    for word in [c.index_count, n, c.first_index, c.base_vertex as u32, first] {
                        args.extend(word.to_le_bytes());
                    }
                    *count += 1;
                }
            };
            for c in casters.iter().filter(|c| c.skinned == skinned) {
                if !sphere_in_frustum(planes, c.center, c.radius) {
                    continue;
                }
                let entry = (visible.len() / 4) as u32;
                visible.extend(c.entry().to_le_bytes());
                run = match run {
                    Some((k, first, n))
                        if (k.first_index, k.base_vertex, k.index_count)
                            == (c.first_index, c.base_vertex, c.index_count) =>
                    {
                        Some((k, first, n + 1))
                    }
                    other => {
                        flush(other, args, &mut count);
                        Some((*c, entry, 1))
                    }
                };
            }
            flush(run, args, &mut count);
            debug_assert_eq!(
                args.len() as u64 - offset,
                count as u64 * ARGS_STRIDE as u64
            );
            draws[bin] = (offset, count);
        }
        out.push(draws);
    }
    out
}

/// Picks the shadowed local lights: those whose reach touches the camera frustum, best score
/// first (importance times intensity over squared distance), until `max_lights` are taken.
pub fn pick_shadowed<T>(
    candidates: impl IntoIterator<Item = (T, Vec3, f32, f32, f32)>,
    planes: &[[f32; 4]; 6],
    eye: Vec3,
    max_lights: u32,
) -> Vec<T> {
    // (item, position, range, intensity, importance weight)
    let mut scored: Vec<(f32, T)> = candidates
        .into_iter()
        .filter(|(_, p, range, _, _)| sphere_in_frustum(planes, *p, *range))
        .map(|(item, p, range, intensity, weight)| {
            let d = ((p - eye).length() - range * 0.5).max(1.0);
            (weight * intensity / (d * d), item)
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .take(max_lights as usize)
        .map(|(_, item)| item)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;
    use euc_renderer::Mat4Ext;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    /// The grouping `group_casters` replaced: every group filters every caster through a
    /// search of the masked list.
    fn group_by_search(casters: &[Caster], masked: &[MaterialId]) -> Vec<Vec<Caster>> {
        let group_of = |c: &Caster| {
            masked
                .iter()
                .position(|m| *m == c.material)
                .map_or(0, |k| k + 1)
        };
        (0..=masked.len())
            .map(|g| {
                casters
                    .iter()
                    .filter(|c| group_of(c) == g)
                    .copied()
                    .collect()
            })
            .collect()
    }

    #[test]
    fn casters_group_by_masked_material_in_one_pass() {
        let caster = |material: u32, slot: u32| Caster {
            material: MaterialId(material),
            skinned: slot.is_multiple_of(5),
            first_index: slot % 7 * 36,
            base_vertex: 0,
            index_count: 36,
            slot,
            center: Vec3::ZERO,
            radius: 1.0,
            fade: 0,
        };
        // 2,000 casters over 300 materials, 120 of them masked, one listed twice.
        let casters: Vec<Caster> = (0..2000).map(|i| caster(i * 7 % 300, i)).collect();
        let mut masked: Vec<MaterialId> = (0..120).map(|k| MaterialId(k * 2 + 1)).collect();
        masked.push(MaterialId(1));
        let groups = group_casters(&casters, &masked);
        assert_eq!(groups, group_by_search(&casters, &masked));
        assert_eq!(groups.iter().map(Vec::len).sum::<usize>(), casters.len());
        assert!(
            groups[masked.len()].is_empty(),
            "a material listed twice keeps its first group"
        );
        assert!(groups[0].iter().all(|c| !masked.contains(&c.material)));
        assert_eq!(group_casters(&casters, &[]), vec![casters.clone()]);
    }

    #[test]
    fn splits_are_logarithmic_and_cascades_are_chosen_by_distance() {
        let splits = cascade_splits(1.0, 100.0, 2);
        assert_eq!(splits.len(), 2);
        assert!((splits[0] - 10.0).abs() < 1e-4 && (splits[1] - 100.0).abs() < 1e-3);
        assert!(cascade_splits(1.0, 0.5, 2).is_empty());
        let splits = cascade_splits(1.5, 150.0, 4);
        assert_eq!(select_cascade(&splits, 0.2), Some(0));
        assert_eq!(select_cascade(&splits, 5.0), Some(1));
        assert_eq!(select_cascade(&splits, 20.0), Some(2));
        assert_eq!(select_cascade(&splits, 149.0), Some(3));
        assert_eq!(select_cascade(&splits, 151.0), None);
    }

    #[test]
    fn cascades_cover_their_slice_and_do_not_change_size_when_the_camera_turns() {
        let splits = cascade_splits(1.0, 80.0, 3);
        let sun = Vec3::new(-0.3, -1.0, -0.2);
        let fit = |target: WorldPos, eye: WorldPos| {
            let view = View::perspective(ViewId(0), eye, 1.0, 160, 90).looking_at(target);
            (
                view.clone(),
                fit_cascades(&view, WorldPos::ORIGIN, sun, &splits, 0.1, 1024, 50.0),
            )
        };
        let (view, a) = fit(at(10.0, 0.0, -10.0), at(0.0, 2.0, 0.0));
        let (_, b) = fit(at(-10.0, -3.0, 4.0), at(0.0, 2.0, 0.0));
        for (x, y) in a.iter().zip(&b) {
            assert!((x.sphere.1 - y.sphere.1).abs() < 1e-4);
            assert!((x.texel_m - y.texel_m).abs() < 1e-6);
        }
        // Every corner of each slice projects inside its cascade, in front of the light's eye.
        let fwd = view.rotation.rotate(Vec3::FORWARD);
        let right = view.rotation.rotate(Vec3::X);
        let up = view.rotation.rotate(Vec3::Y);
        let eye = view.position.relative_to(WorldPos::ORIGIN);
        let ty = 0.5f32.tan();
        let tx = ty * view.aspect();
        let mut near = 0.1;
        for (i, cascade) in a.iter().enumerate() {
            for d in [near, splits[i]] {
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let p = eye + fwd * d + right * (sx * tx * d) + up * (sy * ty * d);
                    let c = cascade.view_proj.clip_point(p);
                    assert!(c[0].abs() <= 1.0 && c[1].abs() <= 1.0, "cascade {i} {c:?}");
                    assert!(c[2] > 0.0 && c[2] < 1.0, "cascade {i} depth {c:?}");
                }
            }
            near = splits[i];
        }
        // Moving the camera by less than a texel moves the snapped centre by whole texels.
        let (_, c) = fit(at(10.3, 0.0, -10.0), at(0.3, 2.0, 0.0));
        let rot = facing(sun);
        let (r, u) = (rot.rotate(Vec3::X), rot.rotate(Vec3::Y));
        for (x, y) in a.iter().zip(&c) {
            let delta = y.sphere.0 - x.sphere.0;
            for axis in [r, u] {
                let texels = delta.dot(axis) / x.texel_m;
                assert!((texels - texels.round()).abs() < 1e-2, "{texels}");
            }
        }
    }

    #[test]
    fn cube_faces_and_spot_maps_see_what_they_should() {
        let faces = point_shadow(at(0.0, 3.0, 0.0), WorldPos::ORIGIN, 10.0, 256);
        for (i, axis) in CUBE_AXES.iter().enumerate() {
            let p = Vec3::new(0.0, 3.0, 0.0) + *axis * 5.0 + Vec3::new(0.1, 0.05, -0.07);
            assert_eq!(cube_face(p - Vec3::new(0.0, 3.0, 0.0)), i);
            let c = faces[i].view_proj.clip_point(p);
            assert!(
                (c[0] / c[3]).abs() < 0.1 && (c[1] / c[3]).abs() < 0.1,
                "face {i}"
            );
            assert!(c[2] / c[3] > 0.0 && c[2] / c[3] < 1.0);
        }
        let spot = spot_shadow(
            at(0.0, 5.0, 0.0),
            WorldPos::ORIGIN,
            Vec3::new(0.0, -1.0, 0.0),
            0.5,
            10.0,
            512,
        );
        let below = spot.view_proj.clip_point(Vec3::new(0.0, 0.0, 0.0));
        assert!((below[0] / below[3]).abs() < 1e-4);
        let edge = spot
            .view_proj
            .clip_point(Vec3::new(5.0 * 0.5f32.tan() * 0.99, 0.0, 0.0));
        assert!((edge[0] / edge[3]).abs() < 1.0);
    }

    #[test]
    fn caster_draws_group_by_mesh_and_skip_maps_they_miss() {
        let caster = |slot: u32, first_index: u32, x: f32| Caster {
            material: MaterialId::DEFAULT,
            skinned: false,
            first_index,
            base_vertex: 0,
            index_count: 36,
            slot,
            center: Vec3::new(x, 0.0, 0.0),
            radius: 0.5,
            fade: 0,
        };
        let casters = [
            caster(0, 0, 0.0),
            caster(1, 0, 1.0),
            caster(2, 36, 0.5),
            caster(3, 0, 50.0),
        ];
        let mut view = View::shadow(ViewId(0), at(0.0, 10.0, 0.0), 10.0, 20.0, 64);
        view.rotation = facing(Vec3::new(0.0, -1.0, 0.0));
        let planes = view.view_proj(WorldPos::ORIGIN).frustum_planes();
        let (mut args, mut visible) = (Vec::new(), Vec::new());
        let draws = build_caster_draws(&casters, &[planes], &mut args, &mut visible);
        assert_eq!(draws[0][0], (0, 2));
        assert_eq!(draws[0][1].1, 0);
        let words: Vec<u32> = args
            .chunks(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        // Slots 0 and 1 share a mesh: one draw of two instances; the far one is culled.
        assert_eq!(&words[..5], &[36, 2, 0, 0, 0]);
        assert_eq!(&words[5..], &[36, 1, 36, 0, 2]);
        assert_eq!(visible.len(), 12);
        let picked = pick_shadowed(
            [
                ("near", Vec3::new(0.0, 0.0, -5.0), 5.0, 10.0, 1.0),
                ("far", Vec3::new(0.0, 0.0, -40.0), 5.0, 10.0, 1.0),
            ],
            &View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 64, 64)
                .view_proj(WorldPos::ORIGIN)
                .frustum_planes(),
            Vec3::ZERO,
            1,
        );
        assert_eq!(picked, vec!["near"]);
    }

    #[test]
    fn casters_switch_to_impostors_and_draw_in_runs() {
        let caster = |slot: u32, z: f32| Caster {
            material: MaterialId::DEFAULT,
            skinned: false,
            first_index: 0,
            base_vertex: 0,
            index_count: 36,
            slot,
            center: Vec3::new(0.0, 0.0, -z),
            radius: 0.5,
            fade: 0,
        };
        // Slots 0 to 5 at 10 m to 60 m; 1, 2, 4 and 5 switch at 25 m (impostor 9, 4 and 4
        // with a band of 8 m), slot 3 has no impostor.
        let casters: Vec<Caster> = (0..6).map(|i| caster(i, 10.0 + 10.0 * i as f32)).collect();
        let (a, b) = (ImpostorId(9), ImpostorId(4));
        let switch = CasterSwitch::new(
            6,
            &[(1, 25.0, a), (2, 25.0, b), (4, 25.0, b), (5, 25.0, a)],
            8.0,
        );
        let (meshes, fading, impostors) = switch_casters(&casters, &switch, Vec3::ZERO, 8.0);
        // 20 m: before; 30 m: 5 m into the band (share 1 + 15 * 5 / 8 = 10); 40 m on: past it.
        assert_eq!(
            meshes.iter().map(|c| c.slot).collect::<Vec<_>>(),
            vec![0, 1, 3]
        );
        assert_eq!(fading.len(), 1);
        assert_eq!((fading[0].slot, fading[0].fade), (2, 10));
        assert_eq!(fading[0].entry(), draw_entry(2, 0, 10).unwrap());
        assert_eq!(
            impostors
                .iter()
                .map(|c| (c.impostor, c.entry))
                .collect::<Vec<_>>(),
            vec![(b, draw_entry(2, 0, 10).unwrap()), (b, 4), (a, 5)]
        );
        // The hard switch: no fading, slot 2 its impostor alone.
        let (meshes, fading, impostors) = switch_casters(&casters, &switch, Vec3::ZERO, 0.0);
        assert_eq!(meshes.len(), 3);
        assert!(fading.is_empty());
        assert_eq!(
            impostors.iter().map(|c| c.entry).collect::<Vec<_>>(),
            vec![2, 4, 5]
        );
        // No switch: the casters as they were.
        let (meshes, fading, impostors) =
            switch_casters(&casters, &CasterSwitch::default(), Vec3::ZERO, 8.0);
        assert_eq!(meshes, casters);
        assert!(fading.is_empty() && impostors.is_empty());

        // Runs per map and impostor; a map that misses slot 5 drops it.
        let (_, _, impostors) = switch_casters(&casters, &switch, Vec3::ZERO, 8.0);
        let mut view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 64, 64);
        let all = view.view_proj(WorldPos::ORIGIN).frustum_planes();
        if let Projection::Perspective { far, .. } = &mut view.projection {
            *far = Some(55.0);
        }
        let near = view.view_proj(WorldPos::ORIGIN).frustum_planes();
        let mut entries = Vec::new();
        let runs = build_impostor_draws(&impostors, &[all, near], &mut entries);
        assert_eq!(runs[0], vec![(b, 0, 2), (a, 2, 1)]);
        assert_eq!(runs[1], vec![(b, 3, 2)]);
        assert_eq!(entries.len(), 5 * 4);

        // Groups: the solid group fades, a masked group switches hard at the distance.
        let masked: Vec<Caster> = casters
            .iter()
            .map(|c| Caster {
                material: MaterialId(5),
                ..*c
            })
            .collect();
        let (groups, impostors) = switch_groups(vec![casters.clone(), masked], &switch, Vec3::ZERO);
        assert_eq!(groups[0].1.len(), 1);
        assert!(groups[1].1.is_empty());
        assert_eq!(
            groups[1].0.iter().map(|c| c.slot).collect::<Vec<_>>(),
            vec![0, 1, 3]
        );
        // Solid: 2 (fading), 4 and 5; masked: 2, 4 and 5 at full, sorted by impostor.
        assert_eq!(
            impostors
                .iter()
                .map(|c| (c.impostor, c.entry))
                .collect::<Vec<_>>(),
            vec![
                (b, draw_entry(2, 0, 10).unwrap()),
                (b, 4),
                (b, 2),
                (b, 4),
                (a, 5),
                (a, 5)
            ]
        );
    }
}
