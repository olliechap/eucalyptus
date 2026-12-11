//! SDF GI's screen probes (LGT-40): placement at depth edges, the ray allotment, the screen
//! trace reading last frame's light, the gather against an analytic sky, the history's response,
//! SH, the GPU against the twin, memory at 1440p, the feature running the passes, and their cost.
//!
//! The G-buffer is ray-cast here against the same axis-aligned boxes the caches hold (an
//! analytic distance field quantised as LGT-08's step stores one, cards on the faces as LGT-29's
//! step places them), as in `tests/radiance_cache.rs`. No game content.

use euc_lighting::radiance_cache::RadiancePlan;
use euc_lighting::screen_probes::{
    oct_encode_normal, project_sh, sh_irradiance, SP_ADAPTIVE, SP_DISOCCLUDED, SP_VALID,
};
use euc_lighting::sdf_clipmap::ClipmapSettings;
use euc_lighting::surface_cache::{
    capture_cards, CacheLighting, CpuSurfaceCache, FramePlan, GiInstance, GiMeshDesc, SurfaceCache,
    SurfaceCacheSettings,
};
use euc_lighting::{
    CardAxis, CpuRadianceCache, CpuScreenProbes, GiMethod, LightingFeature, LightingSettings,
    MeshCard, MeshCards, MeshSdf, RadianceCache, RadianceCacheGpu, RadianceCacheSettings,
    ScreenInputs, ScreenProbeLayout, ScreenProbeSettings, ScreenProbesGpu, ScreenTextures,
    ScreenView, SunState, SurfaceCacheGpu, SCREEN_PROBE_PASSES,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{View, ViewId};
use euc_rhi::{
    f16_to_f32, f32_to_f16, Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage,
};

const PI: f32 = std::f32::consts::PI;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

// ----- boxes (as tests/surface_cache.rs) -----

fn box_mesh(h: [f32; 3]) -> (Vec<[f32; 3]>, Vec<u32>) {
    let p = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { -h[0] } else { h[0] },
                if i & 2 == 0 { -h[1] } else { h[1] },
                if i & 4 == 0 { -h[2] } else { h[2] },
            ]
        })
        .collect();
    #[rustfmt::skip]
    let idx = vec![
        1, 3, 7, 1, 7, 5,
        0, 4, 6, 0, 6, 2,
        2, 6, 7, 2, 7, 3,
        0, 1, 5, 0, 5, 4,
        4, 5, 7, 4, 7, 6,
        0, 2, 3, 0, 3, 1,
    ];
    (p, idx)
}

fn box_distance(h: [f32; 3], p: [f32; 3]) -> f32 {
    let q = [0, 1, 2].map(|k| p[k].abs() - h[k]);
    let outside = q.map(|v| v.max(0.0));
    (outside[0] * outside[0] + outside[1] * outside[1] + outside[2] * outside[2]).sqrt()
        + q[0].max(q[1]).max(q[2]).min(0.0)
}

fn box_sdf(h: [f32; 3], voxel: f32) -> MeshSdf {
    let band = 4.0f32;
    let lo = h.map(|v| -v - (band + 1.0) * voxel);
    let cells = h.map(|v| ((2.0 * v + 2.0 * (band + 1.0) * voxel) / voxel).ceil() as u32);
    let bricks = cells.map(|c| c.div_ceil(7));
    let mut index = Vec::new();
    let mut data = Vec::new();
    for bz in 0..bricks[2] {
        for by in 0..bricks[1] {
            for bx in 0..bricks[0] {
                let b = [bx, by, bz];
                let mut samples = Vec::with_capacity(512);
                let mut near = false;
                for z in 0..8 {
                    for y in 0..8 {
                        for x in 0..8 {
                            let s = [x, y, z];
                            let p = [0, 1, 2].map(|k| lo[k] + (b[k] * 7 + s[k]) as f32 * voxel);
                            let d = box_distance(h, p);
                            near |= d.abs() <= band * voxel;
                            samples.push(((d / (band * voxel)).clamp(-1.0, 1.0) * 127.0).round() as i8);
                        }
                    }
                }
                if near {
                    index.push((data.len() / 512) as u32);
                    data.extend(samples);
                } else {
                    let c = [0, 1, 2].map(|k| lo[k] + (b[k] * 7) as f32 * voxel + 3.5 * voxel);
                    let d = box_distance(h, c);
                    let half_diag = 3.5 * voxel * 3f32.sqrt();
                    let bound = ((d.abs() - half_diag).max(0.0) / voxel).floor() as u32;
                    let inside = if d < 0.0 { 1 << 30 } else { 0 };
                    index.push((1 << 31) | inside | bound.min(0xFFFF));
                }
            }
        }
    }
    MeshSdf {
        mesh_min: h.map(|v| -v),
        mesh_max: h,
        lattice_min: lo,
        voxel,
        band_voxels: band,
        two_sided: false,
        bricks,
        index,
        data,
    }
}

fn pow2_res(side: f32, texels_per_m: f32) -> u8 {
    let n = (side * texels_per_m).ceil().clamp(4.0, 64.0) as u32;
    n.next_power_of_two().trailing_zeros() as u8
}

fn box_cards(h: [f32; 3], texels_per_m: f32) -> MeshCards {
    let cards = CardAxis::ALL
        .iter()
        .map(|&axis| {
            let k = axis.component();
            let (ua, va) = axis.uv_axes();
            let mut lo = h.map(|v| -v);
            let mut hi = h;
            if axis.positive() {
                lo[k] = h[k];
            } else {
                hi[k] = -h[k];
            }
            MeshCard {
                axis,
                obb_min: lo,
                obb_max: hi,
                resolution_log2: [
                    pow2_res(2.0 * h[ua], texels_per_m),
                    pow2_res(2.0 * h[va], texels_per_m),
                ],
            }
        })
        .collect();
    MeshCards {
        mesh_min: h.map(|v| -v),
        mesh_max: h,
        coverage: 1.0,
        sdf_fallback: false,
        cards,
    }
}

fn box_desc(h: [f32; 3], albedo: [f32; 3], emissive: [f32; 3]) -> GiMeshDesc {
    let (p, idx) = box_mesh(h);
    let cards = box_cards(h, 4.0);
    let n = idx.len() / 3;
    let captures =
        capture_cards(&p, &idx, &vec![albedo; n], &vec![emissive; n], &cards).expect("capture");
    GiMeshDesc {
        cards,
        sdf: box_sdf(h, 0.125),
        captures,
        gpu: None,
    }
}

// ----- scenes -----

/// An axis-aligned box the caches and the G-buffer both hold.
#[derive(Clone, Copy)]
struct Boxed {
    centre: [f64; 3],
    h: [f32; 3],
    albedo: [f32; 3],
    /// Last frame's lit colour the G-buffer's history holds for it.
    hdr: [f32; 3],
}

fn add_boxes(cache: &mut SurfaceCache, boxes: &[Boxed]) {
    for (i, b) in boxes.iter().enumerate() {
        let mesh = cache
            .add_mesh(box_desc(b.h, b.albedo, [0.0; 3]))
            .expect("mesh");
        cache
            .set_instance(
                i as u64 + 1,
                GiInstance {
                    mesh,
                    position: at(b.centre[0], b.centre[1], b.centre[2]),
                    rotation: Quat::IDENTITY,
                    scale: 1.0,
                },
            )
            .expect("instance");
    }
}

/// A room corner: a floor, a back wall, a box on the floor.
fn room() -> Vec<Boxed> {
    vec![
        Boxed {
            centre: [0.0, -0.125, 0.0],
            h: [4.0, 0.125, 4.0],
            albedo: [0.6; 3],
            hdr: [120.0, 110.0, 100.0],
        },
        Boxed {
            centre: [0.0, 1.5, -2.125],
            h: [4.0, 1.5, 0.125],
            albedo: [0.7, 0.3, 0.2],
            hdr: [40.0, 900.0, 40.0],
        },
        Boxed {
            centre: [0.75, 0.5, -0.5],
            h: [0.5, 0.5, 0.5],
            albedo: [0.5; 3],
            hdr: [300.0, 300.0, 300.0],
        },
    ]
}

fn small() -> SurfaceCacheSettings {
    SurfaceCacheSettings {
        budget_mb: 16,
        update_texels: 1 << 20,
        lod_bias: 0,
        bounce_rays: 4,
        lod_distance_m: 16.0,
        clipmap: ClipmapSettings {
            resolution: 32,
            voxel_m: 0.25,
            update_cells: 1 << 14,
        },
    }
}

fn rc_settings() -> RadianceCacheSettings {
    RadianceCacheSettings {
        probes: 8,
        spacing_m: 0.5,
        update_probes: 1 << 20,
    }
}

fn sun(lux: f32) -> SunState {
    SunState {
        to_sun: Vec3::new(0.3, 0.8, 0.5).normalize_or_zero(),
        angular_radius_rad: 0.0,
        color: [1.0, 1.0, 1.0],
        illuminance_lux: lux,
        casts_shadows: true,
    }
}

fn camera(eye: WorldPos, target: WorldPos, w: u32, h: u32) -> View {
    View::perspective(ViewId(0), eye, 1.0, w, h).looking_at(target)
}

fn round16(v: f32) -> f32 {
    f16_to_f32(f32_to_f16(v))
}

/// A camera-relative world direction through pixel position `px` whose view depth is 1.
fn pixel_dir(sv: &ScreenView, px: [f32; 2]) -> [f32; 3] {
    let nx = px[0] / sv.width as f32 * 2.0 - 1.0;
    let ny = 1.0 - px[1] / sv.height as f32 * 2.0;
    let v = [
        (nx + sv.proj[2]) / sv.proj[0],
        (ny + sv.proj[3]) / sv.proj[1],
        -1.0,
    ];
    let r = &sv.rotation;
    std::array::from_fn(|k| r[0][k] * v[0] + r[1][k] * v[1] + r[2][k] * v[2])
}

/// The render UV of a camera-relative world point.
fn uv_of(sv: &ScreenView, p: [f32; 3]) -> [f32; 2] {
    let r = &sv.rotation;
    let v: [f32; 3] = std::array::from_fn(|k| r[k][0] * p[0] + r[k][1] * p[1] + r[k][2] * p[2]);
    let w = -v[2];
    let nx = (sv.proj[0] * v[0] + sv.proj[2] * v[2]) / w;
    let ny = (sv.proj[1] * v[1] + sv.proj[3] * v[2]) / w;
    [nx * 0.5 + 0.5, 0.5 - ny * 0.5]
}

/// A ray-cast G-buffer.
struct GBuffer {
    depth: Vec<f32>,
    normal: Vec<[f32; 2]>,
    motion: Vec<[f32; 2]>,
    /// The box each pixel shows.
    hit: Vec<Option<usize>>,
    /// World points.
    points: Vec<[f64; 3]>,
}

fn cast(
    boxes: &[Boxed],
    view: &View,
    sv: &ScreenView,
    prev: Option<(&View, &ScreenView)>,
) -> GBuffer {
    let (w, h) = (sv.width, sv.height);
    let eye = view.position.0;
    let mut g = GBuffer {
        depth: vec![0.0; (w * h) as usize],
        normal: vec![[0.0; 2]; (w * h) as usize],
        motion: vec![[0.0; 2]; (w * h) as usize],
        hit: vec![None; (w * h) as usize],
        points: vec![[0.0; 3]; (w * h) as usize],
    };
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let d = pixel_dir(sv, [x as f32 + 0.5, y as f32 + 0.5]);
            let mut best: Option<(f32, usize, [f32; 3])> = None;
            for (bi, b) in boxes.iter().enumerate() {
                let c = [0, 1, 2].map(|k| (b.centre[k] - [eye.x, eye.y, eye.z][k]) as f32);
                let (mut t0, mut t1, mut axis) = (0.0f32, f32::MAX, None);
                let mut ok = true;
                for k in 0..3 {
                    if d[k].abs() < 1e-9 {
                        if (c[k] - b.h[k]) > 0.0 || (c[k] + b.h[k]) < 0.0 {
                            ok = false;
                        }
                        continue;
                    }
                    let a = (c[k] - b.h[k]) / d[k];
                    let bb = (c[k] + b.h[k]) / d[k];
                    let (lo, hi) = (a.min(bb), a.max(bb));
                    if lo > t0 {
                        t0 = lo;
                        axis = Some(k);
                    }
                    t1 = t1.min(hi);
                }
                if !ok || t0 > t1 || t0 <= 0.0 {
                    continue;
                }
                let Some(k) = axis else { continue };
                let mut n = [0.0f32; 3];
                n[k] = if d[k] > 0.0 { -1.0 } else { 1.0 };
                if best.is_none_or(|(bt, _, _)| t0 < bt) {
                    best = Some((t0, bi, n));
                }
            }
            if let Some((t, bi, n)) = best {
                g.depth[i] = t;
                g.normal[i] = oct_encode_normal(n).map(round16);
                g.hit[i] = Some(bi);
                let p = [0, 1, 2].map(|k| [eye.x, eye.y, eye.z][k] + f64::from(d[k] * t));
                g.points[i] = p;
                if let Some((pview, psv)) = prev {
                    let pe = pview.position.0;
                    let rel = [0, 1, 2].map(|k| (p[k] - [pe.x, pe.y, pe.z][k]) as f32);
                    let then = uv_of(psv, rel);
                    let now = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
                    g.motion[i] = [round16(now[0] - then[0]), round16(now[1] - then[1])];
                }
            }
        }
    }
    g
}

/// Last frame's lit HDR as the G-buffer shows it: each box's colour.
fn hdr_of(boxes: &[Boxed], g: &GBuffer) -> Vec<[f32; 3]> {
    g.hit
        .iter()
        .map(|h| h.map_or([0.0; 3], |b| boxes[b].hdr.map(round16)))
        .collect()
}

/// The caches and the twins of one scene.
struct Rig {
    boxes: Vec<Boxed>,
    cache: SurfaceCache,
    rc: RadianceCache,
    sc_twin: CpuSurfaceCache,
    rc_twin: CpuRadianceCache,
    lighting: CacheLighting,
}

impl Rig {
    fn new(boxes: Vec<Boxed>, lighting: CacheLighting) -> Self {
        let mut cache = SurfaceCache::new(small());
        add_boxes(&mut cache, &boxes);
        let rc = RadianceCache::new(rc_settings());
        let sc_twin = CpuSurfaceCache::new(&cache);
        let rc_twin = CpuRadianceCache::new(&rc);
        Self {
            boxes,
            cache,
            rc,
            sc_twin,
            rc_twin,
            lighting,
        }
    }

    /// A frame of both caches' twins from `eye`.
    fn caches(&mut self, eye: WorldPos) -> (FramePlan, RadiancePlan) {
        let plan = self.cache.plan(eye);
        let rplan = self.rc.plan(&plan);
        self.rc_twin.begin_frame(&rplan);
        self.sc_twin
            .apply_with(&self.cache, &plan, &self.lighting, Some(&self.rc_twin));
        self.rc_twin
            .apply(&self.cache, &plan, &rplan, &self.sc_twin, &self.lighting);
        (plan, rplan)
    }

    /// A frame of the caches and the screen probes' twin.
    fn frame(
        &mut self,
        sp: &mut CpuScreenProbes,
        view: &View,
        sv: &ScreenView,
        g: &GBuffer,
        hdr: Option<&[[f32; 3]]>,
    ) -> (FramePlan, RadiancePlan) {
        let plans = self.caches(view.position);
        let inputs = ScreenInputs {
            depth: &g.depth,
            normal: &g.normal,
            motion: &g.motion,
            hdr_history: hdr,
        };
        sp.update(
            sv,
            &inputs,
            &self.cache,
            &plans.0,
            &self.sc_twin,
            Some(&self.rc_twin),
            &self.lighting,
        );
        plans
    }
}

fn sky_only(up: f32) -> CacheLighting {
    CacheLighting {
        sun: None,
        sky: ([up; 3], [0.0; 3]),
        lights: Vec::new(),
    }
}

fn settings(spacing_px: u32, rays: u32) -> ScreenProbeSettings {
    ScreenProbeSettings { spacing_px, rays }
}

// ----- the twin -----

#[test]
fn placement_adds_probes_at_depth_edges() {
    // A flat floor, seen from above: every uniform probe serves its tile, so no adaptive one.
    let floor = vec![room()[0]];
    let mut rig = Rig::new(floor, sky_only(500.0));
    let view = camera(at(0.0, 3.0, 0.01), at(0.0, 0.0, 0.0), 64, 48);
    let sv = ScreenView::new(&view, 1).unwrap();
    let g = cast(&rig.boxes, &view, &sv, None);
    let mut sp = CpuScreenProbes::new(settings(8, 32), 64, 48);
    rig.frame(&mut sp, &view, &sv, &g, None);
    let s = sp.stats();
    assert_eq!(s.uniform, 8 * 6, "{s:?}");
    assert_eq!(s.adaptive, 0, "{s:?}");
    // The box on it adds adaptive probes along its silhouette.
    let mut boxes = vec![room()[0]];
    boxes.push(Boxed {
        centre: [0.0, 0.5, 0.0],
        h: [0.5, 0.5, 0.5],
        albedo: [0.5; 3],
        hdr: [1.0; 3],
    });
    let mut rig = Rig::new(boxes, sky_only(500.0));
    let view = camera(at(1.5, 3.0, 1.5), at(0.0, 0.0, 0.0), 64, 48);
    let sv = ScreenView::new(&view, 1).unwrap();
    let g = cast(&rig.boxes, &view, &sv, None);
    rig.frame(&mut sp, &view, &sv, &g, None);
    let s = sp.stats();
    assert!(s.adaptive > 0, "{s:?}");
    let layout = sp.layout();
    for p in sp.probes().iter().filter(|p| p.flags & SP_ADAPTIVE != 0) {
        // Each adaptive probe is within a sub-tile of a pixel showing the other surface (a
        // depth or normal edge).
        let here = g.hit[(p.pixel[1] * 64 + p.pixel[0]) as usize];
        let n = layout.spacing as i32;
        let mut edge = false;
        for dy in -n..=n {
            for dx in -n..=n {
                let (x, y) = (p.pixel[0] as i32 + dx, p.pixel[1] as i32 + dy);
                if (0..64).contains(&x) && (0..48).contains(&y) {
                    edge |= g.hit[(y * 64 + x) as usize] != here;
                }
            }
        }
        assert!(edge, "adaptive probe at {:?} with no edge near", p.pixel);
    }
}

#[test]
fn rays_follow_the_budget_and_disocclusions_get_more() {
    let mut rig = Rig::new(room(), sky_only(500.0));
    let view = camera(at(0.5, 2.0, 2.5), at(0.0, 0.5, -1.0), 64, 48);
    let sv = ScreenView::new(&view, 1).unwrap();
    let g = cast(&rig.boxes, &view, &sv, None);
    let mut sp = CpuScreenProbes::new(settings(8, 32), 64, 48);
    rig.frame(&mut sp, &view, &sv, &g, None);
    // The first frame has no history: every probe is disoccluded and has twice the rays.
    let placed: Vec<_> = sp
        .probes()
        .iter()
        .filter(|p| p.flags & SP_VALID != 0)
        .copied()
        .collect();
    assert!(placed
        .iter()
        .all(|p| p.flags & SP_DISOCCLUDED != 0 && p.rays == 64));
    let s1 = sp.stats();
    assert!(
        s1.rays <= 64 * placed.len() as u64 && s1.rays >= 32 * placed.len() as u64,
        "{s1:?}"
    );
    // The same view again: the history holds everywhere.
    let sv2 = ScreenView::new(&view, 2).unwrap();
    rig.frame(&mut sp, &view, &sv2, &g, None);
    let placed: Vec<_> = sp
        .probes()
        .iter()
        .filter(|p| p.flags & SP_VALID != 0)
        .copied()
        .collect();
    let dis = placed
        .iter()
        .filter(|p| p.flags & SP_DISOCCLUDED != 0)
        .count();
    assert_eq!(dis, 0);
    assert!(placed.iter().all(|p| p.rays == 32));
    // A camera that moved sideways uncovers the floor behind the box's edge.
    let view3 = camera(at(1.0, 2.0, 2.5), at(0.5, 0.5, -1.0), 64, 48);
    let sv3 = ScreenView::new(&view3, 3).unwrap();
    let g3 = cast(&rig.boxes, &view3, &sv3, Some((&view, &sv2)));
    rig.frame(&mut sp, &view3, &sv3, &g3, None);
    let s3 = sp.stats();
    assert!(
        s3.disoccluded > 0 && s3.disoccluded < s3.uniform + s3.adaptive,
        "{s3:?}"
    );
}

#[test]
fn the_screen_trace_reads_last_frames_light() {
    // The wall's history is green; its cards are lit only by a dim sky. Probes on the floor in
    // front of it see green toward the wall when the screen trace runs, and not without it.
    let mut rig = Rig::new(room(), sky_only(50.0));
    let view = camera(at(0.0, 1.2, 2.0), at(0.0, 0.6, -2.0), 64, 48);
    let sv = ScreenView::new(&view, 1).unwrap();
    let g = cast(&rig.boxes, &view, &sv, None);
    let hdr = hdr_of(&rig.boxes, &g);
    let green = |sp: &CpuScreenProbes| -> f32 {
        let mut sum = 0.0;
        let mut n = 0.0;
        for (slot, p) in sp.probes().iter().enumerate() {
            if p.flags & SP_VALID == 0 || p.normal[1] < 0.9 || p.pos[2] > -0.5 {
                continue;
            }
            // Toward the wall: -z, a little up.
            let t = euc_lighting::radiance_cache::octahedral_texel([0.0, 0.3, -1.0]);
            let c =
                euc_lighting::radiance_cache::unpack_rgb9e5(sp.radiance()[slot * 64 + t as usize]);
            sum += c[1] / c[0].max(1e-3);
            n += 1.0;
        }
        assert!(n > 0.0);
        sum / n
    };
    let mut with = CpuScreenProbes::new(settings(8, 64), 64, 48);
    rig.frame(&mut with, &view, &sv, &g, Some(&hdr));
    let mut without = CpuScreenProbes::new(settings(8, 64), 64, 48);
    rig.frame(&mut without, &view, &sv, &g, None);
    let (a, b) = (green(&with), green(&without));
    eprintln!("green over red toward the wall: {a:.2} with the screen trace, {b:.2} without");
    // Not every ray of the texel reaches the wall on screen (some pass behind the box or leave
    // the screen), so the ratio is well under the history's 22.
    assert!(a > 2.5 && b < 1.5, "{a} {b}");
}

#[test]
fn a_floor_under_the_sky_gathers_the_sky() {
    let sky = 400.0;
    let floor = vec![Boxed {
        centre: [0.0, -0.125, 0.0],
        h: [8.0, 0.125, 8.0],
        albedo: [0.0; 3],
        hdr: [0.0; 3],
    }];
    let mut rig = Rig::new(floor, sky_only(sky));
    let view = camera(at(0.0, 2.0, 0.01), at(0.0, 0.0, 0.0), 48, 48);
    let mut sp = CpuScreenProbes::new(settings(8, 64), 48, 48);
    let sv = ScreenView::new(&view, 1).unwrap();
    let g = cast(&rig.boxes, &view, &sv, None);
    rig.frame(&mut sp, &view, &sv, &g, None);
    let want = PI * sky;
    let mut worst = 0.0f32;
    for y in 8..40 {
        for x in 8..40 {
            let d = sp.diffuse()[y * 48 + x];
            assert!(d[3] > 0.99, "validity {d:?}");
            worst = worst.max((d[0] - want).abs() / want);
        }
    }
    eprintln!("worst {worst:.4} against π L_sky = {want}");
    assert!(worst < 0.03, "{worst}");
}

#[test]
fn the_history_converges_and_follows_changes() {
    let mut rig = Rig::new(
        room(),
        CacheLighting {
            sun: Some(sun(20_000.0)),
            sky: ([300.0; 3], [0.0; 3]),
            lights: Vec::new(),
        },
    );
    let view = camera(at(0.5, 2.0, 2.5), at(0.0, 0.5, -1.0), 48, 36);
    let mut sp = CpuScreenProbes::new(settings(8, 32), 48, 36);
    let mut frame = 0;
    let mut run = |rig: &mut Rig, sp: &mut CpuScreenProbes, n: u32| {
        for _ in 0..n {
            frame += 1;
            let sv = ScreenView::new(&view, frame).unwrap();
            let g = cast(&rig.boxes, &view, &sv, Some((&view, &sv)));
            rig.frame(sp, &view, &sv, &g, None);
        }
        sp.diffuse().iter().map(|d| d[0] + d[1] + d[2]).sum::<f32>()
    };
    // The surface cache's bounces accumulate over frames, so the light settles slowly.
    let lit = run(&mut rig, &mut sp, 30);
    let lit2 = run(&mut rig, &mut sp, 4);
    assert!((lit2 - lit).abs() < 0.05 * lit, "{lit} then {lit2}");
    // The sun goes out.
    rig.lighting.sun = None;
    let dark_ref = {
        let mut r2 = Rig::new(room(), rig.lighting.clone());
        let mut s2 = CpuScreenProbes::new(settings(8, 32), 48, 36);
        let mut f = 0;
        let mut total = 0.0;
        for _ in 0..30 {
            f += 1;
            let sv = ScreenView::new(&view, f).unwrap();
            let g = cast(&r2.boxes, &view, &sv, Some((&view, &sv)));
            r2.frame(&mut s2, &view, &sv, &g, None);
            total = s2.diffuse().iter().map(|d| d[0] + d[1] + d[2]).sum::<f32>();
        }
        total
    };
    let after = run(&mut rig, &mut sp, 4);
    let reached = (lit - after) / (lit - dark_ref);
    eprintln!(
        "lit {lit}, converged dark {dark_ref}, after 4 frames {after}: {reached:.3} of the change"
    );
    assert!(reached > 0.9, "{reached}");
}

#[test]
fn sh_projection_is_exact_for_a_constant_and_a_hemisphere() {
    let c = [[100.0f32, 50.0, 25.0]; 64];
    let sh = project_sh(&c);
    for n in [[0.0, 1.0, 0.0], [0.6, 0.0, -0.8], [0.0, -1.0, 0.0]] {
        let e = sh_irradiance(&sh, n);
        for k in 0..3 {
            let want = PI * c[0][k];
            assert!((e[k] - want).abs() < 1e-3 * want, "{e:?}");
        }
    }
    // Light from the upper hemisphere: L1 gives π L at the pole exactly in the limit; the 8 × 8
    // map's texels straddle the horizon, within 10%.
    let mut up = [[0.0f32; 3]; 64];
    for (t, v) in up.iter_mut().enumerate() {
        let d = euc_lighting::radiance_cache::octahedral_dir(t as u32 % 8, t as u32 / 8);
        if d[1] > 0.0 {
            *v = [100.0; 3];
        }
    }
    let e = sh_irradiance(&project_sh(&up), [0.0, 1.0, 0.0]);
    assert!((e[0] - PI * 100.0).abs() < 0.1 * PI * 100.0, "{e:?}");
}

#[test]
fn memory_fits_160_mb_at_1440p() {
    for (w, h, s) in [
        (2560, 1440, 16),
        (1920, 1080, 16),
        (2560, 1440, 8),
        (3840, 2160, 32),
    ] {
        let l = ScreenProbeLayout::new(settings(s, 64), w, h);
        let mb = l.bytes() as f64 / 1e6;
        eprintln!("{w}×{h} at {s} px: {mb:.1} MB");
        if s >= 16 && w <= 2560 {
            assert!(l.bytes() <= 160_000_000, "{w}×{h}: {mb} MB");
        }
    }
}

// ----- the GPU -----

fn upload(device: &Device, label: &str, w: u32, h: u32, format: Format, bytes: &[u8]) -> Texture {
    let t = device
        .create_texture(&TextureDesc::d2(
            label,
            w,
            h,
            format,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))
        .unwrap();
    device
        .write_texture(t, &TextureRegion::full(w, h), bytes, None)
        .unwrap();
    t
}

fn halves(v: impl IntoIterator<Item = f32>) -> Vec<u8> {
    v.into_iter()
        .flat_map(|x| f32_to_f16(x).to_le_bytes())
        .collect()
}

fn textures(
    device: &Device,
    w: u32,
    h: u32,
    g: &GBuffer,
    hdr: Option<&[[f32; 3]]>,
) -> ScreenTextures {
    let depth: Vec<u8> = g.depth.iter().flat_map(|d| d.to_le_bytes()).collect();
    let normal = halves(g.normal.iter().flat_map(|n| [n[0], n[1], 0.0, 0.0]));
    let motion = halves(g.motion.iter().flat_map(|m| [m[0], m[1]]));
    ScreenTextures {
        depth: upload(device, "depth", w, h, Format::R32Float, &depth),
        normal: upload(device, "normal", w, h, Format::Rgba16Float, &normal),
        motion: upload(device, "motion", w, h, Format::Rg16Float, &motion),
        hdr_history: hdr.map(|c| {
            let b = halves(c.iter().flat_map(|c| [c[0], c[1], c[2], 1.0]));
            upload(device, "hdr", w, h, Format::Rgba16Float, &b)
        }),
    }
}

fn free(device: &Device, t: ScreenTextures) {
    for x in [Some(t.depth), Some(t.normal), Some(t.motion), t.hdr_history]
        .into_iter()
        .flatten()
    {
        device.destroy_texture(x);
    }
}

#[test]
fn the_gpu_matches_the_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let (w, h) = (64u32, 48u32);
    let mut rig = Rig::new(
        room(),
        CacheLighting {
            sun: Some(sun(20_000.0)),
            sky: ([300.0, 400.0, 500.0], [20.0; 3]),
            lights: Vec::new(),
        },
    );
    let mut sc_gpu = SurfaceCacheGpu::new(&device, r.shaders(), &rig.cache).expect("gpu");
    let mut rc_gpu = RadianceCacheGpu::new(&device, r.shaders(), &rig.rc).expect("gpu");
    let s = settings(8, 32);
    let mut twin = CpuScreenProbes::new(s, w, h);
    let mut gpu = ScreenProbesGpu::new(&device, r.shaders(), s, w, h).expect("gpu");
    let mut prev: Option<(View, ScreenView, GBuffer)> = None;
    for f in 1..=3u64 {
        let view = camera(at(0.5 + 0.1 * f as f64, 2.0, 2.5), at(0.0, 0.5, -1.0), w, h);
        let sv = ScreenView::new(&view, f).unwrap();
        let g = cast(
            &rig.boxes,
            &view,
            &sv,
            prev.as_ref().map(|(v, s, _)| (v, s)),
        );
        let hdr = prev.as_ref().map(|(_, _, pg)| hdr_of(&rig.boxes, pg));
        let (plan, rplan) = rig.frame(&mut twin, &view, &sv, &g, hdr.as_deref());
        rc_gpu
            .update(
                &device,
                &mut sc_gpu,
                &rig.cache,
                &plan,
                &rig.lighting,
                &rplan,
                None,
            )
            .expect("caches");
        let tex = textures(&device, w, h, &g, hdr.as_deref());
        gpu.update(&device, &sv, &tex, &sc_gpu, &rc_gpu, None)
            .expect("probes");
        free(&device, tex);
        prev = Some((view, sv, g));
    }
    assert!(device.take_validation_errors().is_empty());
    // Placement exactly.
    let probes = gpu.read_probes(&device).unwrap();
    let want = twin.probes();
    assert_eq!(probes.len(), want.len());
    let mut placed = 0;
    for (i, (g, t)) in probes.iter().zip(want).enumerate() {
        assert_eq!(
            (g.flags, g.rays, g.pixel),
            (t.flags, t.rays, t.pixel),
            "slot {i}"
        );
        if t.flags & SP_VALID != 0 {
            placed += 1;
            assert!(
                (0..3).all(|k| (g.pos[k] - t.pos[k]).abs() < 1e-4),
                "slot {i}"
            );
        }
    }
    // Texels within 1% (or 0.5 nits) for 99%.
    let rad = gpu.read_radiance(&device).unwrap();
    let (mut texels, mut off) = (0usize, 0usize);
    for (slot, p) in want.iter().enumerate() {
        if p.flags & SP_VALID == 0 {
            continue;
        }
        for t in 0..64 {
            let i = slot * 64 + t;
            let (a, b) = (
                euc_lighting::radiance_cache::unpack_rgb9e5(rad[i]),
                euc_lighting::radiance_cache::unpack_rgb9e5(twin.radiance()[i]),
            );
            texels += 1;
            if (0..3).any(|k| (a[k] - b[k]).abs() / b[k].abs().max(50.0) > 0.01) {
                off += 1;
            }
        }
    }
    // SH within 1% of each probe's own scale.
    let sh = gpu.read_sh(&device).unwrap();
    let mut sh_off = 0;
    for (slot, p) in want.iter().enumerate() {
        if p.flags & SP_VALID == 0 {
            continue;
        }
        let (a, b) = (sh[slot], twin.sh()[slot]);
        let scale = b.iter().map(|c| c[0].abs()).fold(1.0, f32::max);
        if (0..3).any(|c| (0..4).any(|k| (a[c][k] - b[c][k]).abs() > 0.01 * scale)) {
            sh_off += 1;
        }
    }
    // The gather within 2% for 99% of pixels.
    let diffuse = gpu.read_diffuse(&device).unwrap();
    let (mut pixels, mut px_off) = (0usize, 0usize);
    for (a, b) in diffuse.iter().zip(twin.diffuse()) {
        if b[3] == 0.0 && a[3] == 0.0 {
            continue;
        }
        pixels += 1;
        let scale = b[0].max(b[1]).max(b[2]).max(50.0);
        if (0..3).any(|k| (a[k] - b[k]).abs() > 0.02 * scale) || (a[3] - b[3]).abs() > 0.02 {
            px_off += 1;
        }
    }
    // Each uniform tile's change statistics (LGT-46): the frames since its last change exactly,
    // the mean and the relative variance within 1%.
    let tiles = gpu.read_tiles(&device).unwrap();
    assert_eq!(tiles.len(), twin.tiles().len());
    let mut tiles_off = 0;
    for (i, (a, b)) in tiles.iter().zip(twin.tiles()).enumerate() {
        assert_eq!(a[2], b[2], "tile {i}: {a:?} {b:?}");
        if (a[0] - b[0]).abs() > 0.01 * b[0].abs().max(1.0)
            || (a[1] - b[1]).abs() > 0.01 * b[1].abs().max(1e-4)
        {
            tiles_off += 1;
        }
    }
    eprintln!(
        "{placed} probes; texels {off} of {texels} apart; SH {sh_off} apart; pixels {px_off} of {pixels} apart; tiles {tiles_off} of {} apart",
        tiles.len()
    );
    assert!(tiles_off * 100 <= tiles.len().max(100), "{tiles_off}");
    assert!(placed > 40);
    assert!(off * 100 <= texels, "{off} of {texels}");
    assert!(sh_off * 100 <= placed.max(100), "{sh_off} of {placed}");
    assert!(px_off * 100 <= pixels, "{px_off} of {pixels}");
    gpu.destroy(&device);
    sc_gpu.destroy(&device);
    rc_gpu.destroy(&device);
}

fn render(r: &mut euc_renderer::Renderer, eye: WorldPos) -> Vec<String> {
    let view = View::perspective(ViewId(0), eye, 1.0, 64, 48).looking_at(at(0.0, 0.0, 0.0));
    let report = r
        .render(&euc_renderer::FrameInput {
            views: &[view],
            time: 0.0,
        })
        .expect("render");
    report
        .passes
        .into_iter()
        .map(|p| p.rsplit('/').next().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn the_feature_runs_screen_probes_with_the_caches() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let feature = LightingFeature::new();
    let lighting = feature.handle();
    r.add_feature(Box::new(feature)).expect("lighting feature");
    let screen = LightingSettings {
        gi_method: GiMethod::Screen,
        surface_cache: false,
        sdf_clipmap_resolution: 32,
        radiance_cache_probes: 8,
        radiance_cache_update_probes: 512,
        probe_spacing: 8,
        rays_per_probe: 16,
        ..LightingSettings::default()
    };
    let mesh = lighting
        .add_gi_mesh(box_desc([3.0, 0.1, 3.0], [0.5; 3], [0.0; 3]))
        .unwrap();
    lighting
        .set_gi_instance(
            1,
            GiInstance {
                mesh,
                position: at(0.0, -0.1, 0.0),
                rotation: Quat::IDENTITY,
                scale: 1.0,
            },
        )
        .unwrap();
    // The renderer draws the same floor, so the G-buffer shows it.
    let cube = r
        .scene_mut()
        .meshes_mut()
        .upload(&device, &euc_renderer::MeshData::cube(0.5))
        .expect("mesh");
    let cube = r.scene_mut().meshes_mut().single(cube).expect("geometry");
    let scene = r.scene_mut();
    let material = scene.add_material(euc_renderer::MaterialParams {
        base_color: [0.5, 0.5, 0.5, 1.0],
        roughness: 1.0,
        ..euc_renderer::MaterialParams::default()
    });
    let mut desc = euc_renderer::InstanceDesc::new(cube, at(0.0, -0.1, 0.0));
    desc.scale = Vec3::new(6.0, 0.2, 6.0);
    desc.material = material;
    scene.spawn(desc).expect("floor");
    lighting.set_settings(screen);
    let eye = at(0.5, 2.0, 2.0);
    let passes = render(&mut r, eye);
    assert!(
        !passes
            .iter()
            .any(|p| SCREEN_PROBE_PASSES.contains(&p.as_str())),
        "{passes:?}"
    );
    assert!(lighting.screen_probe_layout().is_none());
    lighting.set_settings(LightingSettings {
        surface_cache: true,
        ..screen
    });
    lighting.set_sky(euc_lighting::SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [500.0; 3],
        lower_hemisphere_color: [50.0; 3],
    });
    for _ in 0..4 {
        let passes = render(&mut r, eye);
        for name in SCREEN_PROBE_PASSES {
            assert_eq!(
                passes.iter().filter(|p| *p == name).count(),
                1,
                "{name}: {passes:?}"
            );
        }
    }
    assert!(device.take_validation_errors().is_empty());
    let layout = lighting.screen_probe_layout().expect("running");
    assert_eq!(layout.tiles, [8, 6]);
    let out = lighting.read_screen_probes(&device).unwrap();
    // The floor fills the lower part of the view: those pixels are served and lit by the sky.
    let valid = out.iter().filter(|d| d[3] > 0.0).count();
    let maxg = out.iter().map(|d| d[1]).fold(0.0f32, f32::max);
    eprintln!("valid {valid}, max {maxg}");
    let lit = out.iter().filter(|d| d[3] > 0.5 && d[1] > 100.0).count();
    assert!(lit > 500, "{lit} of {}", out.len());
}

// ----- cost -----

#[test]
fn measure_screen_probes() {
    let _bench = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let r = euc_renderer::Renderer::new(&device, euc_renderer::RendererDesc::default())
        .expect("renderer");
    let timer = euc_lighting::timing::GpuTimer::new(&device);
    let (w, h) = (320u32, 180u32);
    let mut rig = Rig::new(
        room(),
        CacheLighting {
            sun: Some(sun(20_000.0)),
            sky: ([300.0; 3], [20.0; 3]),
            lights: Vec::new(),
        },
    );
    let mut sc_gpu = SurfaceCacheGpu::new(&device, r.shaders(), &rig.cache).expect("gpu");
    let mut rc_gpu = RadianceCacheGpu::new(&device, r.shaders(), &rig.rc).expect("gpu");
    let mut gpu = ScreenProbesGpu::new(&device, r.shaders(), settings(16, 64), w, h).expect("gpu");
    let view = camera(at(0.5, 2.0, 2.5), at(0.0, 0.5, -1.0), w, h);
    let mut times = Vec::new();
    for f in 1..=4u64 {
        let sv = ScreenView::new(&view, f).unwrap();
        let g = cast(&rig.boxes, &view, &sv, Some((&view, &sv)));
        let hdr = hdr_of(&rig.boxes, &g);
        let (plan, rplan) = rig.caches(view.position);
        rc_gpu
            .update(
                &device,
                &mut sc_gpu,
                &rig.cache,
                &plan,
                &rig.lighting,
                &rplan,
                None,
            )
            .expect("caches");
        let tex = textures(&device, w, h, &g, Some(&hdr));
        gpu.update(
            &device,
            &sv,
            &tex,
            &sc_gpu,
            &rc_gpu,
            (f > 1).then_some(&timer),
        )
        .expect("probes");
        if f > 1 {
            times.push(timer.read(&device));
        }
        free(&device, tex);
    }
    eprintln!(
        "screen probes {w}×{h} at 16 px, 64 rays, on {} (timestamps {}): {:?} (GPU ms a pass)",
        device.info().name,
        timer.enabled(),
        times
    );
    gpu.destroy(&device);
    sc_gpu.destroy(&device);
    rc_gpu.destroy(&device);
}
