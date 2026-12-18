//! SDF GI in the resolve (LGT-41): the resolve reads the screen probes in the view the GI
//! caches follow and blends them to the baked fallback as the CPU twin (`euc_lighting::sdf_gi`)
//! does, a frame or view without them runs as `screen`, a camera cut resets the probes'
//! history, the debug views show the caches, and the GI's memory is reported.
//!
//! The renderer draws boxes the caches also hold (an analytic distance field quantised as
//! LGT-08's step stores one, cards as LGT-29's step places them), as `tests/screen_probes.rs`
//! does. No game content.

use euc_lighting::surface_cache::{capture_cards, GiInstance, GiMeshDesc};
use euc_lighting::{
    sdf_gi_reach_m, sdf_gi_weight, CardAxis, GiDebugView, GiMethod, LightingDebug, LightingFeature,
    LightingHandle, LightingSettings, MeshCard, MeshCards, MeshSdf, SkyLight, LIT_HDR,
    SCREEN_PROBE_DEBUG_PASS, SCREEN_PROBE_PASSES,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, Projection, QualityTier, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const PI: f32 = std::f32::consts::PI;
const SKY_UP: f32 = 500.0;
const SKY_DOWN: f32 = 50.0;
const W: u32 = 64;
const H: u32 = 48;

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

// ----- the renderer -----

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    cube: euc_renderer::GeometryId,
    instances: u64,
}

/// Small caches, so a test frame is quick on lavapipe.
fn sdf(method: GiMethod) -> LightingSettings {
    LightingSettings {
        gi_method: method,
        surface_cache: method == GiMethod::Sdf,
        sdf_clipmap_resolution: 32,
        radiance_cache_probes: 8,
        radiance_cache_update_probes: 512,
        probe_spacing: 8,
        rays_per_probe: 16,
        ..LightingSettings::default()
    }
}

impl Rig {
    fn new(settings: LightingSettings) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting feature");
        lighting.set_settings(settings);
        lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [SKY_UP; 3],
            lower_hemisphere_color: [SKY_DOWN; 3],
        });
        lighting.request_capture(&[LIT_HDR]);
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        Some(Self {
            r,
            lighting,
            cube,
            instances: 0,
        })
    }

    /// A box of half extents `h` centred at `c`, drawn by the renderer and, with `gi`, held by
    /// the GI caches.
    fn add_box(&mut self, c: [f64; 3], h: [f32; 3], albedo: f32, gi: bool) {
        let scene = self.r.scene_mut();
        let material = scene.add_material(MaterialParams {
            base_color: [albedo, albedo, albedo, 1.0],
            roughness: 1.0,
            ..MaterialParams::default()
        });
        let mut desc = InstanceDesc::new(self.cube, at(c[0], c[1], c[2]));
        desc.scale = Vec3::new(2.0 * h[0], 2.0 * h[1], 2.0 * h[2]);
        desc.material = material;
        scene.spawn(desc).expect("instance");
        if gi {
            let mesh = self
                .lighting
                .add_gi_mesh(box_desc(h, [albedo; 3], [0.0; 3]))
                .expect("gi mesh");
            self.instances += 1;
            self.lighting
                .set_gi_instance(
                    self.instances,
                    GiInstance {
                        mesh,
                        position: at(c[0], c[1], c[2]),
                        rotation: Quat::IDENTITY,
                        scale: 1.0,
                    },
                )
                .expect("gi instance");
        }
    }

    /// A floor, and a tall wall beside the view that hides part of the sky from it.
    fn room(&mut self, gi: bool) {
        self.add_box([0.0, -0.1, 0.0], [3.0, 0.1, 3.0], 0.5, gi);
        self.add_box([-1.2, 1.5, 0.0], [0.1, 1.5, 3.0], 0.5, gi);
    }

    fn render_views(&mut self, views: &[View]) -> Vec<String> {
        self.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("render")
            .passes
            .clone()
    }

    fn render(&mut self, frames: u32) -> Vec<String> {
        let mut passes = Vec::new();
        for _ in 0..frames {
            passes = self.render_views(&[main_view()]);
        }
        passes
    }

    fn hdr(&self) -> Vec<[f32; 4]> {
        self.lighting
            .read_capture(self.r.device(), ViewId(0), LIT_HDR)
            .expect("capture")
            .to_f32()
            .expect("float texels")
    }
}

fn main_view() -> View {
    View::perspective(ViewId(0), at(0.5, 1.5, 2.5), 1.0, W, H).looking_at(at(0.0, 0.0, 0.0))
}

fn count(passes: &[String], name: &str) -> usize {
    passes
        .iter()
        .filter(|p| p.rsplit('/').next() == Some(name))
        .count()
}

fn magenta(c: [f32; 4]) -> bool {
    c[0] > 0.5 && c[2] > 0.5 && c[1] < 0.1 * c[0].max(c[2])
}

// ----- tests -----

#[test]
fn sdf_and_hwrt_select_sdf_gi() {
    for (tier, method) in [
        (QualityTier::Low, GiMethod::Baked),
        (QualityTier::Medium, GiMethod::Sdf),
        (QualityTier::High, GiMethod::Sdf),
        (QualityTier::Ultra, GiMethod::Sdf),
    ] {
        let s = LightingSettings::for_tier(tier);
        assert_eq!(s.gi_method, method, "{tier:?}");
        assert_eq!(s.surface_cache, method == GiMethod::Sdf, "{tier:?}");
        assert!(!s.screen_probe_gtao);
    }
    let mut s = LightingSettings::for_tier(QualityTier::Low);
    for (value, method) in [
        ("sdf", GiMethod::Sdf),
        ("hwrt", GiMethod::Sdf),
        ("screen", GiMethod::Screen),
        ("baked", GiMethod::Baked),
    ] {
        assert!(s.apply("r.gi.method", &SettingValue::Text(value.into())));
        assert_eq!(s.gi_method, method, "{value}");
    }
    assert!(s.apply("r.gi.screen_probe_gtao", &SettingValue::Bool(true)));
    assert!(s.screen_probe_gtao);
    for (value, view) in [
        ("surface_cache", GiDebugView::SurfaceCache),
        ("radiance_probes", GiDebugView::RadianceProbes),
        ("light_complexity", GiDebugView::LightComplexity),
        ("hit_types", GiDebugView::Off),
        ("off", GiDebugView::Off),
    ] {
        assert!(s.apply("r.gi.debug_view", &SettingValue::Text(value.into())));
        assert_eq!(s.debug_view, view, "{value}");
    }
}

#[test]
fn the_resolve_reads_the_screen_probes() {
    let Some(mut rig) = Rig::new(sdf(GiMethod::Sdf)) else {
        return;
    };
    rig.room(true);
    rig.lighting.set_debug(LightingDebug::DiffuseIndirect);
    for _ in 0..6 {
        let passes = rig.render(1);
        assert_eq!(count(&passes, "lighting.ssgi"), 0, "{passes:?}");
        for name in SCREEN_PROBE_PASSES {
            assert_eq!(count(&passes, name), 1, "{name}: {passes:?}");
        }
        assert_eq!(count(&passes, SCREEN_PROBE_DEBUG_PASS), 0);
    }
    assert!(rig.r.device().take_validation_errors().is_empty());
    assert_eq!(rig.lighting.sdf_gi_views(), 1);
    // The debug view is the blended irradiance over π; the twin blends the probes' read-back
    // output with the sky's irradiance at the floor's normal, the fallback here.
    let hdr = rig.hdr();
    let probes = rig
        .lighting
        .read_screen_probes(rig.r.device())
        .expect("probes");
    assert_eq!(hdr.len(), probes.len());
    let reach = sdf_gi_reach_m(&rig.lighting.settings());
    assert!(reach > 10.0, "{reach}");
    let fallback = PI * SKY_UP;
    let (mut checked, mut off, mut shaded) = (0, 0, 0);
    for (i, (c, p)) in hdr.iter().zip(&probes).enumerate() {
        // Floor pixels: lit from above, not the wall. The scene is within a fifth of the
        // reach, so the weight is the validity.
        let (x, y) = (i as u32 % W, i as u32 / W);
        if y < H / 2 || x < W / 4 || p[3] <= 0.0 {
            continue;
        }
        // The fallback is the sky alone: any probe serving the pixel is taken whole.
        let w = sdf_gi_weight(p[3], 0.0, reach, false);
        let want = fallback * (1.0 - w) + p[1] * w;
        let got = c[1] * PI;
        checked += 1;
        if (got - want).abs() > 0.02 * want {
            off += 1;
        }
        // Where the wall hides the sky the probes see less than the open sky.
        if p[3] > 0.9 && got < 0.9 * fallback {
            shaded += 1;
        }
    }
    let lum: Vec<f32> = probes.iter().filter(|p| p[3] > 0.9).map(|p| p[1]).collect();
    eprintln!(
        "checked {checked}, off {off}, shaded {shaded}; probes {:.0} to {:.0}, sky {fallback:.0}",
        lum.iter().copied().fold(f32::MAX, f32::min),
        lum.iter().copied().fold(0.0, f32::max)
    );
    assert!(checked > 300, "{checked}");
    assert!(off * 100 <= checked, "{off} of {checked}");
    assert!(
        shaded > 20,
        "the probes' light is not in the resolve: {shaded}"
    );
}

#[test]
fn no_gi_instances_runs_as_screen() {
    let shot = |method: GiMethod| {
        let mut rig = Rig::new(sdf(method))?;
        rig.room(false);
        let passes = rig.render(1);
        Some((passes, rig.hdr()))
    };
    let Some((sdf_passes, sdf_hdr)) = shot(GiMethod::Sdf) else {
        return;
    };
    let (screen_passes, screen_hdr) = shot(GiMethod::Screen).expect("device");
    assert_eq!(count(&sdf_passes, "lighting.ssgi"), 1, "{sdf_passes:?}");
    for name in SCREEN_PROBE_PASSES {
        assert_eq!(count(&sdf_passes, name), 0, "{name}");
    }
    assert_eq!(sdf_passes, screen_passes);
    let bits = |v: &[[f32; 4]]| v.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();
    assert!(bits(&sdf_hdr) == bits(&screen_hdr), "the image changed");
}

#[test]
fn other_views_fall_back() {
    let Some(mut rig) = Rig::new(sdf(GiMethod::Sdf)) else {
        return;
    };
    rig.room(true);
    let mut top = View::perspective(ViewId(1), at(0.0, 10.0, 0.0), 1.0, 32, 32)
        .looking_at(at(0.0, 0.0, 0.01));
    top.projection = Projection::Orthographic {
        height: 8.0,
        near: 0.1,
        far: 50.0,
    };
    for _ in 0..3 {
        let passes = rig.render_views(&[main_view(), top.clone()]);
        // The main view reads the probes; the orthographic one runs SSGI.
        assert_eq!(count(&passes, "lighting.ssgi"), 1, "{passes:?}");
        assert!(
            passes.iter().any(|p| p == "view1/lighting.ssgi"),
            "{passes:?}"
        );
        for name in SCREEN_PROBE_PASSES {
            assert_eq!(count(&passes, name), 1, "{name}: {passes:?}");
        }
        assert_eq!(rig.lighting.sdf_gi_views(), 1);
    }
    assert!(rig.r.device().take_validation_errors().is_empty());
}

#[test]
fn a_camera_cut_resets_the_probe_history() {
    let Some(mut rig) = Rig::new(sdf(GiMethod::Sdf)) else {
        return;
    };
    rig.room(true);
    rig.render(3);
    assert_eq!(rig.lighting.screen_probe_history_resets(), 1);
    rig.r.reset_history();
    rig.render(1);
    assert_eq!(rig.lighting.screen_probe_history_resets(), 2);
    rig.render(2);
    assert_eq!(rig.lighting.screen_probe_history_resets(), 2);
    // No black frame after the cut: the floor is lit by that frame's probes.
    rig.r.reset_history();
    rig.render(1);
    let lit = rig
        .lighting
        .read_screen_probes(rig.r.device())
        .expect("probes")
        .iter()
        .filter(|p| p[3] > 0.5 && p[1] > 100.0)
        .count();
    assert!(lit > 300, "{lit}");
    // A frame the probes skip (only an orthographic view drawn) starts their history over.
    let mut top = View::perspective(ViewId(1), at(0.0, 10.0, 0.0), 1.0, 32, 32)
        .looking_at(at(0.0, 0.0, 0.01));
    top.projection = Projection::Orthographic {
        height: 8.0,
        near: 0.1,
        far: 50.0,
    };
    let before = rig.lighting.screen_probe_history_resets();
    let passes = rig.render_views(&[top]);
    assert_eq!(count(&passes, SCREEN_PROBE_PASSES[0]), 0, "{passes:?}");
    rig.render(1);
    assert_eq!(rig.lighting.screen_probe_history_resets(), before + 1);
}

#[test]
fn the_debug_views_show_the_caches() {
    let Some(mut rig) = Rig::new(sdf(GiMethod::Sdf)) else {
        return;
    };
    rig.room(true);
    for (view, name) in [
        (GiDebugView::SurfaceCache, "surface_cache"),
        (GiDebugView::RadianceProbes, "radiance_probes"),
    ] {
        rig.lighting.set_settings(LightingSettings {
            debug_view: view,
            ..sdf(GiMethod::Sdf)
        });
        let passes = rig.render(6);
        assert_eq!(count(&passes, SCREEN_PROBE_DEBUG_PASS), 1, "{passes:?}");
        let hdr = rig.hdr();
        let (mut floor, mut shown) = (0, 0);
        for (i, c) in hdr.iter().enumerate() {
            let (x, y) = (i as u32 % W, i as u32 / W);
            if y < H * 3 / 4 || x < W / 4 {
                continue;
            }
            floor += 1;
            if !magenta(*c) && c[1] > 1.0 {
                shown += 1;
            }
        }
        eprintln!("{name}: {shown} of {floor}");
        assert!(shown * 10 >= floor * 9, "{name}: {shown} of {floor}");
    }
    // Outside the SDF GI view the views show magenta.
    rig.lighting.set_settings(LightingSettings {
        debug_view: GiDebugView::SurfaceCache,
        ..sdf(GiMethod::Screen)
    });
    let passes = rig.render(1);
    assert_eq!(count(&passes, SCREEN_PROBE_DEBUG_PASS), 0);
    let hdr = rig.hdr();
    let marked = hdr.iter().filter(|c| magenta(**c)).count();
    assert!(marked * 2 > hdr.len(), "{marked} of {}", hdr.len());
    assert!(rig.r.device().take_validation_errors().is_empty());
}

#[test]
fn gi_memory_is_reported() {
    let Some(mut rig) = Rig::new(sdf(GiMethod::Sdf)) else {
        return;
    };
    assert_eq!(rig.lighting.gi_memory().total(), 0);
    rig.room(true);
    rig.render(2);
    let m = rig.lighting.gi_memory();
    let layout = rig.lighting.screen_probe_layout().expect("running");
    eprintln!("{m:?}, layout {}", layout.bytes());
    assert!(m.surface_cache > 0 && m.radiance_cache > 0, "{m:?}");
    // The layout's estimate leaves out the uniform and a 1 × 1 texture.
    assert!(m.screen_probes >= layout.bytes(), "{m:?}");
    assert!(m.screen_probes <= layout.bytes() + 4096, "{m:?}");
    // Off, it goes back.
    rig.lighting.set_settings(sdf(GiMethod::Screen));
    rig.render(1);
    assert_eq!(rig.lighting.gi_memory().total(), 0);
}
