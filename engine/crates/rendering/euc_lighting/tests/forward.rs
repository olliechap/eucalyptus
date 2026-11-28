//! Forward lighting v2 (LGT-14): what lighting publishes to the renderer's forward-lighting
//! contract. The GPU tests run on whatever adapter is present (lavapipe in CI) and return early
//! without one; the golden is the opaque resolve itself, against the same surface drawn
//! translucent at full opacity.

mod common;

use common::{base_settings, stored, text, with};
use euc_lighting::settings::{
    AO_METHOD, AREA_SHADING, CONTACT_SHADOWS, EMISSIVE_MESHES, GI_METHOD, MAX_LOCAL_LIGHTS,
    REFLECTION_METHOD, SHADOW_CASCADES,
};
use euc_lighting::units::{
    brdf_cos, distance_attenuation, luminance, spot_attenuation, SurfaceParams,
};
use euc_lighting::{
    ltc, ClusterGrid, GpuLight, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ProbeCellDesc, ProbeVolume, SunOcclusion, LIT_HDR,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::forward_light::twin;
use euc_renderer::{
    ForwardLocalLight, ForwardProbeGrid, ForwardSunOcclusion, ForwardViewLight, FrameInput,
    InstanceDesc, InstanceId, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
    FLAG_CAST_SHADOW, FLAG_HIDDEN, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::{Device, Format, TextureDesc, TextureRegion, TextureUsage};

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x as f64, y as f64, z as f64))
}

fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= tol * a[i].abs().max(b[i].abs()).max(1.0))
}

// ---------- CPU ----------

fn one_of_each() -> Vec<LightDesc> {
    vec![
        LightDesc::point(at(0.3, 0.2, 0.5), 800.0, 4.0),
        LightDesc::spot(
            at(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -1.0),
            1200.0,
            6.0,
            20f32.to_radians(),
            40f32.to_radians(),
        ),
        LightDesc::rect(
            at(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, 0.0),
            0.6,
            0.3,
            30.0,
            4.0,
        ),
        LightDesc::rect(
            at(0.2, -0.3, -0.5),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            0.4,
            0.4,
            20.0,
            3.0,
        )
        .with_two_sided(true),
        LightDesc::disc(
            at(0.2, 0.5, 0.0),
            Vec3::new(0.0, -0.3, -1.0),
            0.2,
            25.0,
            4.0,
        ),
        // One facing the grid, one facing away.
        LightDesc::triangle(
            at(-0.5, -0.5, 0.2),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            40.0,
            4.0,
        ),
        LightDesc::triangle(
            at(-0.5, -0.5, 0.2),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            40.0,
            4.0,
        ),
    ]
}

#[test]
fn gpu_light_is_the_forward_record() {
    for light in one_of_each() {
        let g = GpuLight::pack(&light, WorldPos::ORIGIN).expect("local light");
        let f = ForwardLocalLight::from(g);
        let mut bytes = Vec::new();
        g.to_bytes(&mut bytes);
        assert_eq!(f.to_bytes().as_slice(), bytes.as_slice(), "{light:?}");
        assert_eq!(f.kind(), g.kind_code(), "{light:?}");
    }
}

#[test]
fn forward_local_twin_matches_the_lighting_oracles() {
    let normals = [
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.3, 0.4, 0.866).normalize_or_zero(),
    ];
    let v = Vec3::new(0.0, 0.0, 1.0);
    let base = [0.9, 0.5, 0.1];
    let mut lit = 0;
    for light in one_of_each() {
        let g = GpuLight::pack(&light, WorldPos::ORIGIN).unwrap();
        let f = ForwardLocalLight::from(g);
        for (xi, yi) in (0..5).flat_map(|x| (0..5).map(move |y| (x, y))) {
            let p = Vec3::new(-1.0 + 0.5 * xi as f32, -1.0 + 0.5 * yi as f32, -1.0);
            for n in normals {
                for roughness in [0.2, 0.7] {
                    for metallic in [0.0, 1.0] {
                        let surface = SurfaceParams {
                            base_color: base,
                            roughness,
                            metallic,
                        };
                        let (d, s) = twin::local(&f, p, n, v, base, roughness, metallic);
                        let got = [d[0] + s[0], d[1] + s[1], d[2] + s[2]];
                        let want = if g.is_area() {
                            let normal = g.face_normal().unwrap();
                            let in_front = normal.dot(p - g.position()) > 0.0;
                            if in_front || g.two_sided() {
                                ltc::area_radiance_point(&g, p, n, v, &surface)
                            } else {
                                [0.0; 3]
                            }
                        } else {
                            let to = g.position() - p;
                            let l = to.normalize_or_zero();
                            let mut a = distance_attenuation(to.length(), g.range());
                            if g.is_spot() {
                                a *= spot_attenuation(
                                    (l * -1.0).dot(Vec3::new(
                                        g.dir_kind[0],
                                        g.dir_kind[1],
                                        g.dir_kind[2],
                                    )),
                                    g.cone[1],
                                    g.cone[2],
                                );
                            }
                            let b = brdf_cos(n, v, l, &surface);
                            [0, 1, 2].map(|i| b[i] * g.color[i] * a)
                        };
                        assert!(
                            close(got, want, 1e-5),
                            "{light:?} at {p:?} n {n:?} r {roughness} m {metallic}: {got:?} {want:?}"
                        );
                        if luminance(want) > 0.0 {
                            lit += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(lit > 500, "{lit} lit samples");
}

#[test]
fn forward_probe_twin_matches_probe_volume_sample() {
    let mut vol = ProbeVolume::new(at(-1.0, 0.5, -2.0), 1.5, [3, 2, 2]);
    // Fixed pseudo-random coefficients.
    let mut seed = 0x2545_f491u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) * 2.0 - 0.5
    };
    for probe in &mut vol.probes {
        for c in &mut probe.coeffs {
            *c = [next(), next(), next()];
        }
    }
    vol.valid[4] = false;
    let view = ForwardViewLight {
        probes: Some(ForwardProbeGrid {
            origin: vol.origin.relative_to(WorldPos::ORIGIN),
            spacing_m: vol.spacing_m,
            dims: vol.dims,
            paged: false,
        }),
        ..ForwardViewLight::default()
    };
    let gpu = vol.gpu_coefficients();
    let extent = Vec3::new(3.0, 1.5, 1.5);
    let mut points: Vec<Vec3> = (0..20)
        .map(|i| {
            let t = |k: u32| ((i * 7 + k * 3) % 20) as f32 / 19.0;
            vol.origin.relative_to(WorldPos::ORIGIN)
                + Vec3::new(extent.x * t(1), extent.y * t(2), extent.z * t(5))
        })
        .collect();
    points.extend([
        Vec3::new(-1.1, 1.0, -1.0),
        Vec3::new(0.0, 2.1, -1.0),
        Vec3::new(0.0, 1.0, 0.0),
    ]);
    let mut inside = 0;
    for p in points {
        let got = twin::probe_sh(&view, &gpu, p);
        let want = vol.sample(at(p.x, p.y, p.z));
        match (got, want) {
            (None, None) => {}
            (Some(g), Some(w)) => {
                inside += 1;
                for (k, (a, b)) in g.iter().zip(&w.coeffs).enumerate() {
                    assert!(close(*a, *b, 1e-5), "{p:?} coefficient {k}");
                }
                for d in [
                    Vec3::new(0.0, 1.0, 0.0),
                    Vec3::new(0.6, -0.48, 0.64),
                    Vec3::new(-1.0, 0.0, 0.0),
                ] {
                    assert!(close(twin::sh_irradiance(&g, d), w.irradiance(d), 1e-5));
                    let r = w.radiance(d).map(|c| c.max(0.0));
                    assert!(close(twin::sh_radiance(&g, d), r, 1e-5));
                }
            }
            (g, w) => panic!("{p:?}: twin {g:?}, volume {w:?}"),
        }
    }
    assert!(inside >= 18, "{inside} points inside");
}

// ---------- GPU ----------

const SIZE: u32 = 96;

/// Test 12's settings: under them the resolve computes exactly the forward terms.
fn settings(changes: &[(&str, SettingValue)]) -> LightingSettings {
    let mut all = vec![
        (GI_METHOD, text("baked")),
        (AO_METHOD, text("off")),
        (REFLECTION_METHOD, text("probes")),
        (CONTACT_SHADOWS, SettingValue::Bool(false)),
        (MAX_LOCAL_LIGHTS, SettingValue::Int(0)),
        (AREA_SHADING, text("point")),
        (EMISSIVE_MESHES, SettingValue::Bool(false)),
    ];
    all.extend(changes.iter().cloned());
    with(base_settings(), &all)
}

/// An axis-aligned `cube(0.5)` scaled.
#[derive(Clone, Copy, Debug)]
struct Cuboid {
    centre: Vec3,
    scale: Vec3,
}

impl Cuboid {
    fn local(&self, p: Vec3) -> Vec3 {
        let d = p - self.centre;
        Vec3::new(d.x / self.scale.x, d.y / self.scale.y, d.z / self.scale.z)
    }

    /// Entry distance and the entered face's axis, slab test.
    fn hit(&self, origin: Vec3, dir: Vec3) -> Option<(f32, usize)> {
        let o = self.local(origin);
        let d = Vec3::new(
            dir.x / self.scale.x,
            dir.y / self.scale.y,
            dir.z / self.scale.z,
        );
        let (o, d) = ([o.x, o.y, o.z], [d.x, d.y, d.z]);
        let (mut near, mut far, mut axis) = (f32::NEG_INFINITY, f32::INFINITY, 0);
        for i in 0..3 {
            if d[i].abs() < 1e-12 {
                if o[i].abs() > 0.5 {
                    return None;
                }
                continue;
            }
            let (a, b) = ((-0.5 - o[i]) / d[i], (0.5 - o[i]) / d[i]);
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            if lo > near {
                (near, axis) = (lo, i);
            }
            far = far.min(hi);
        }
        (near <= far && near > 0.0).then_some((near, axis))
    }
}

const PANE: Cuboid = Cuboid {
    centre: Vec3::new(0.0, 1.0, -1.0),
    scale: Vec3::new(2.4, 1.6, 0.02),
};
const SLAT: Cuboid = Cuboid {
    centre: Vec3::new(0.0, 2.6, -0.4),
    scale: Vec3::new(3.0, 0.08, 0.6),
};

fn sun_dir() -> Vec3 {
    Vec3::new(0.0, -1.0, -0.5).normalize_or_zero()
}

#[derive(Clone, Copy)]
struct Run {
    translucent: bool,
    alpha: f32,
    slat: bool,
    locals: bool,
    cascades: u32,
    /// A sun occlusion map ([`OCCLUSION_SIZE`]², [`occlusion_texel`]) over the scene (ENV-26).
    occluded: bool,
    /// The probes are four streamed cells' pages, not one volume (LGT-37).
    paged: bool,
}

const A: Run = Run {
    translucent: false,
    alpha: 1.0,
    slat: true,
    locals: true,
    cascades: 0,
    occluded: false,
    paged: false,
};

const OCCLUSION_SIZE: u32 = 8;

/// The test's sun occlusion map: 0.2 to 0.9 across x, a little across z.
fn occlusion_texel(x: u32, z: u32) -> f32 {
    0.2 + 0.1 * x as f32 + 0.01 * z as f32
}

/// Where the test's map lies, relative to the world origin: 4 m above the ground, over the
/// pane and the ground under it, fully faded in 1 m above the plane.
fn occlusion_frame() -> ForwardSunOcclusion {
    ForwardSunOcclusion {
        centre: Vec3::new(0.0, 4.0, 0.0),
        extent_m: 4.0,
        to_light: sun_dir() * -1.0,
        fade_m: 1.0,
    }
}

struct Shot {
    hdr: Vec<[f32; 4]>,
    counters: Vec<(&'static str, u64)>,
    view_light: Option<ForwardViewLight>,
    origin: WorldPos,
    errors: usize,
}

impl Shot {
    fn counter(&self, name: &str) -> u64 {
        self.counters
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| *v)
    }
}

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
}

impl Rig {
    fn new(settings: LightingSettings) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting feature");
        lighting.request_capture(&[LIT_HDR]);
        lighting.set_settings(settings);
        Some(Self { r, lighting })
    }

    fn add(&mut self, shape: Cuboid, params: MaterialParams, translucent: bool) -> InstanceId {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let material = scene.add_material(params);
        if translucent {
            scene
                .set_material_flags(material, MATERIAL_FLAG_TRANSLUCENT)
                .unwrap();
        }
        let c = shape.centre;
        let mut desc = InstanceDesc::new(geometry, at(c.x, c.y, c.z));
        desc.scale = shape.scale;
        desc.material = material;
        desc.flags = FLAG_CAST_SHADOW;
        scene.spawn(desc).unwrap()
    }

    fn render(&mut self, views: &[View], frames: u32) -> Vec<[f32; 4]> {
        for _ in 0..frames {
            self.r
                .render(&FrameInput { views, time: 0.0 })
                .expect("frame");
        }
        self.r.device().wait_idle().expect("idle");
        self.lighting
            .read_capture(self.r.device(), views[0].id, LIT_HDR)
            .expect("capture")
            .to_f32()
            .expect("float texels")
    }
}

fn pane_view() -> View {
    View::perspective(ViewId(0), at(0.4, 1.0, 2.2), 1.0, SIZE, SIZE).looking_at(at(0.0, 1.0, -1.0))
}

fn probes(dims: [u32; 3], origin: WorldPos, spacing: f32) -> ProbeVolume {
    let mut vol = ProbeVolume::new(origin, spacing, dims);
    for (i, probe) in vol.probes.iter_mut().enumerate() {
        probe.coeffs[0] = [0.25 + 0.01 * i as f32, 0.22, 0.20];
        probe.coeffs[1] = [0.05, 0.05, 0.08];
    }
    vol
}

/// One run of test 12's scene in a fresh renderer, 3 frames.
fn shoot(run: Run) -> Option<Shot> {
    let changes: Vec<(&str, SettingValue)> = if run.cascades > 0 {
        vec![(SHADOW_CASCADES, SettingValue::Int(run.cascades as i64))]
    } else {
        Vec::new()
    };
    let mut rig = Rig::new(settings(&changes))?;
    rig.add(
        Cuboid {
            centre: Vec3::new(0.0, -0.5, 0.0),
            scale: Vec3::new(20.0, 1.0, 20.0),
        },
        MaterialParams {
            base_color: [stored(0.5), stored(0.5), stored(0.5), 1.0],
            roughness: 0.8,
            ..MaterialParams::default()
        },
        false,
    );
    rig.add(
        PANE,
        MaterialParams {
            base_color: [stored(0.6), stored(0.45), stored(0.3), run.alpha],
            emissive: [0.0; 3],
            roughness: 0.5,
            metallic: 0.0,
            occlusion: 1.0,
        },
        run.translucent,
    );
    let slat = rig.add(SLAT, MaterialParams::default(), false);
    if !run.slat {
        rig.r
            .scene_mut()
            .set_flags(slat, FLAG_CAST_SHADOW | FLAG_HIDDEN)
            .unwrap();
    }
    let h = &rig.lighting;
    h.set_light(
        1,
        LightDesc::directional(sun_dir(), 20.0)
            .with_shadows(true)
            .with_contact_shadows(false),
    );
    if run.locals {
        h.set_light(2, LightDesc::point(at(0.9, 0.9, -0.2), 300.0, 6.0));
        let spot = Vec3::new(-1.0, 1.6, 0.6);
        let mut s = LightDesc::spot(
            at(spot.x, spot.y, spot.z),
            Vec3::new(-0.3, 1.0, -1.0) - spot,
            600.0,
            8.0,
            15f32.to_radians(),
            30f32.to_radians(),
        );
        s.casts_shadows = false;
        h.set_light(3, s);
        h.set_light(
            4,
            LightDesc::rect(
                at(0.4, 0.5, -0.5),
                Vec3::new(0.0, 0.0, -1.0),
                Vec3::new(1.0, 0.0, 0.0),
                0.4,
                0.2,
                40.0,
                4.0,
            ),
        );
        if run.paged {
            // Four 4 m cells meeting under the pane, at two spacings, each its own light.
            for (i, (x0, z0)) in [(-4.0, -4.0), (0.0, -4.0), (-4.0, 0.0), (0.0, 0.0)]
                .into_iter()
                .enumerate()
            {
                let spacing = if i % 2 == 0 { 1.0 } else { 2.0 };
                let n = (4.0 / spacing) as u32;
                let half = spacing * 0.5;
                let mut vol = probes(
                    [n, (4.0 / spacing) as u32, n],
                    at(x0 + half, -0.5 + half, z0 + half),
                    spacing,
                );
                for (k, p) in vol.probes.iter_mut().enumerate() {
                    p.coeffs[0] = [0.2 + 0.05 * i as f32 + 0.002 * k as f32, 0.22, 0.18];
                }
                let key = i as u64;
                h.set_probe_cell(
                    key,
                    ProbeCellDesc {
                        footprint_min: at(x0, 0.0, z0),
                        footprint_max: at(x0 + 4.0, 0.0, z0 + 4.0),
                        keys: vec![Vec3::Y],
                        points: Vec::new(),
                    },
                )
                .unwrap();
                h.set_probe_cell_key(key, 0, Some(vol)).unwrap();
            }
        } else {
            h.set_probes(Some(probes([3, 3, 3], at(-2.0, -0.5, -3.0), 2.0)));
        }
    }
    if run.occluded {
        let n = OCCLUSION_SIZE;
        let device = rig.r.device().clone();
        let texture = device
            .create_texture(&TextureDesc::d2(
                "test.sun_occlusion",
                n,
                n,
                Format::R32Float,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST,
            ))
            .unwrap();
        let bytes: Vec<u8> = (0..n * n)
            .flat_map(|i| occlusion_texel(i % n, i / n).to_le_bytes())
            .collect();
        device
            .write_texture(texture, &TextureRegion::full(n, n), &bytes, None)
            .unwrap();
        let frame = occlusion_frame();
        let c = frame.centre;
        h.set_sun_occlusion(Some(SunOcclusion {
            texture,
            size: n,
            centre: at(c.x, c.y, c.z),
            extent_m: frame.extent_m,
            to_light: frame.to_light,
            fade_m: frame.fade_m,
        }));
    }
    let hdr = rig.render(&[pane_view()], 3);
    Some(Shot {
        hdr,
        counters: rig.r.feature_counters("renderer.translucency"),
        view_light: rig.lighting.forward_view_light(ViewId(0)),
        origin: rig.r.scene().origin(),
        errors: rig.r.device().take_validation_errors().len(),
    })
}

/// The ray through the centre of pixel `(x, y)`.
fn pixel_ray(view: &View, x: u32, y: u32) -> (Vec3, Vec3) {
    let inv = view.view_proj(WorldPos::ORIGIN).inverse().unwrap();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let far = inv.project_point(Vec3::new(ndc_x, ndc_y, 0.5));
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    (eye, (far - eye).normalize_or_zero())
}

fn shadowed(p: Vec3) -> bool {
    SLAT.hit(p, sun_dir() * -1.0).is_some()
}

/// Compared pixels with whether each is in the slat's shadow.
fn compared(view: &View) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (eye, dir) = pixel_ray(view, x, y);
            let Some((t, axis)) = PANE.hit(eye, dir) else {
                continue;
            };
            let hit = eye + dir * t;
            let local = PANE.local(hit);
            if axis != 2 || dir.z >= 0.0 || local.x.abs() >= 0.47 || local.y.abs() >= 0.47 {
                continue;
            }
            let s = shadowed(hit);
            let up = Vec3::new(0.0, 0.05, 0.0);
            if shadowed(hit + up) != s || shadowed(hit - up) != s {
                continue;
            }
            out.push(((y * SIZE + x) as usize, s));
        }
    }
    out
}

fn lum(c: [f32; 4]) -> f32 {
    luminance([c[0], c[1], c[2]])
}

#[test]
fn translucent_at_full_opacity_matches_its_opaque_twin() {
    let Some(a) = shoot(A) else { return };
    let b_run = Run {
        translucent: true,
        ..A
    };
    let b = shoot(b_run).unwrap();
    // The shadow control runs sun-only: next to the local lights the sun is a few percent of
    // the light, so the slat's shadow shows as a ratio only without them.
    let sun_only = Run {
        locals: false,
        ..b_run
    };
    let b_sun = shoot(sun_only).unwrap();
    let c = shoot(Run {
        slat: false,
        ..sun_only
    })
    .unwrap();
    let d = shoot(Run { locals: false, ..A }).unwrap();
    let pixels = compared(&pane_view());
    let shadow = pixels.iter().filter(|p| p.1).count();
    println!("{} compared, {shadow} shadowed", pixels.len());
    assert!(pixels.len() >= 1200, "{} compared pixels", pixels.len());
    assert!(
        shadow >= 250 && pixels.len() - shadow >= 250,
        "{shadow} shadowed"
    );

    let mut tight = 0;
    let mut worst = (0.0f32, 0);
    for &(i, _) in &pixels {
        let (av, bv) = (a.hdr[i], b.hdr[i]);
        let excess = |slack: f32, rel: f32| {
            (0..3)
                .map(|ch| (bv[ch] - av[ch]).abs() - (slack + rel * av[ch].abs()))
                .fold(f32::NEG_INFINITY, f32::max)
        };
        if excess(3e-3, 2e-2) <= 0.0 {
            tight += 1;
        }
        let e = excess(1e-2, 0.1);
        if e > worst.0 || worst.1 == 0 {
            worst = (e, i);
        }
    }
    println!(
        "{tight} of {} within the tight bound; worst excess {:?} at {} ({:?} vs {:?})",
        pixels.len(),
        worst.0,
        worst.1,
        b.hdr[worst.1],
        a.hdr[worst.1]
    );
    assert!(
        tight * 100 >= pixels.len() * 98,
        "{tight} of {}",
        pixels.len()
    );
    assert!(worst.0 <= 0.0, "pixel {} exceeds the loose bound", worst.1);

    let darker = pixels
        .iter()
        .filter(|p| p.1 && lum(b_sun.hdr[p.0]) < 0.95 * lum(c.hdr[p.0]))
        .count();
    assert!(
        darker * 10 >= shadow * 9,
        "{darker} of {shadow} shadowed pixels darker"
    );
    let differs = pixels
        .iter()
        .filter(|p| {
            let (la, ld) = (lum(a.hdr[p.0]), lum(d.hdr[p.0]));
            (la - ld).abs() > 0.05 * la.max(ld)
        })
        .count();
    assert!(
        differs * 10 >= pixels.len() * 9,
        "{differs} of {} differ with the locals",
        pixels.len()
    );
    assert_eq!(
        (
            b.counter("translucent.forward_lit"),
            b.counter("translucent.instances"),
            b.counter("translucent.fallback")
        ),
        (1, 1, 1)
    );
    assert_eq!(
        (a.errors, b.errors, b_sun.errors, c.errors, d.errors),
        (0, 0, 0, 0, 0)
    );
}

/// The tight and loose comparison of test 12 between an opaque and a translucent shot.
fn translucent_matches(a: &Shot, b: &Shot, pixels: &[(usize, bool)]) {
    let mut tight = 0;
    let mut worst = (0.0f32, 0);
    for &(i, _) in pixels {
        let (av, bv) = (a.hdr[i], b.hdr[i]);
        let excess = |slack: f32, rel: f32| {
            (0..3)
                .map(|ch| (bv[ch] - av[ch]).abs() - (slack + rel * av[ch].abs()))
                .fold(f32::NEG_INFINITY, f32::max)
        };
        if excess(3e-3, 2e-2) <= 0.0 {
            tight += 1;
        }
        let e = excess(1e-2, 0.1);
        if e > worst.0 || worst.1 == 0 {
            worst = (e, i);
        }
    }
    println!(
        "{tight} of {} within the tight bound; worst {:?}",
        pixels.len(),
        worst
    );
    assert!(
        tight * 100 >= pixels.len() * 98,
        "{tight} of {}",
        pixels.len()
    );
    assert!(worst.0 <= 0.0, "pixel {} exceeds the loose bound", worst.1);
}

/// LGT-37: with the probes paged over four streamed cells, the resolve's reads (`probe_sh`)
/// and the forward ones (`fwd_probe_sh`) still agree: the pane across the cells' borders
/// drawn translucent at full opacity matches its opaque twin. A paged run differs from the
/// flat one, so the pages are what is read.
#[test]
fn paged_probes_match_between_resolve_and_forward() {
    let run = Run { paged: true, ..A };
    let Some(a) = shoot(run) else { return };
    let b = shoot(Run {
        translucent: true,
        ..run
    })
    .unwrap();
    let flat = shoot(A).unwrap();
    let pixels = compared(&pane_view());
    translucent_matches(&a, &b, &pixels);
    let differs = pixels
        .iter()
        .filter(|p| (lum(a.hdr[p.0]) - lum(flat.hdr[p.0])).abs() > 1e-3)
        .count();
    assert!(
        differs * 2 >= pixels.len(),
        "{differs} of {} differ",
        pixels.len()
    );
    let grid = a
        .view_light
        .as_ref()
        .and_then(|v| v.probes)
        .expect("probes");
    assert!(grid.paged);
    assert_eq!(grid.dims, [2, 1, 2]);
    assert_eq!((a.errors, b.errors), (0, 0));
}

#[test]
fn one_cascade_still_shadows_translucent_surfaces() {
    let run = Run {
        translucent: true,
        alpha: 0.6,
        // Sun-only, as test 12's shadow control.
        locals: false,
        cascades: 1,
        ..A
    };
    let Some(b1) = shoot(run) else { return };
    let c1 = shoot(Run { slat: false, ..run }).unwrap();
    let pixels = compared(&pane_view());
    let shadow: Vec<usize> = pixels.iter().filter(|p| p.1).map(|p| p.0).collect();
    assert!(shadow.len() >= 250, "{} shadowed", shadow.len());
    let darker = shadow
        .iter()
        .filter(|&&i| lum(b1.hdr[i]) < 0.95 * lum(c1.hdr[i]))
        .count();
    assert!(
        darker * 10 >= shadow.len() * 9,
        "{darker} of {}",
        shadow.len()
    );
    assert_eq!(b1.view_light.expect("published").cascades.len(), 1);
    assert_eq!((b1.errors, c1.errors), (0, 0));
}

#[test]
fn a_cloud_shadow_dims_translucent_surfaces_as_it_dims_opaque_ones() {
    // ENV-26: sun only, no slat, under lighting's sun occlusion map. With no ambient light the
    // pane is the sun alone, so the occluded pane over the clear one is the map at the pane.
    let run = Run {
        slat: false,
        locals: false,
        occluded: true,
        ..A
    };
    let Some(opaque) = shoot(run) else { return };
    let glass = Run {
        translucent: true,
        ..run
    };
    let b = shoot(glass).unwrap();
    let clear = shoot(Run {
        occluded: false,
        ..glass
    })
    .unwrap();

    // Lighting published the map's frame, relative to the scene origin.
    let frame = occlusion_frame();
    let published = b
        .view_light
        .as_ref()
        .and_then(|v| v.sun_occlusion)
        .expect("a sun occlusion frame");
    let c = frame.centre;
    let centre = at(c.x, c.y, c.z).relative_to(b.origin);
    assert!(
        (published.centre - centre).length() <= 1e-4,
        "{published:?}"
    );
    assert_eq!(
        (published.extent_m, published.to_light, published.fade_m),
        (frame.extent_m, frame.to_light, frame.fade_m)
    );
    assert!(clear.view_light.unwrap().sun_occlusion.is_none());

    let twin_view = ForwardViewLight {
        sun_occlusion: Some(frame),
        ..ForwardViewLight::default()
    };
    let n = OCCLUSION_SIZE;
    let texels: Vec<f32> = (0..n * n).map(|i| occlusion_texel(i % n, i / n)).collect();
    let view = pane_view();
    let pixels = compared(&view);
    assert!(pixels.len() >= 1200, "{} compared pixels", pixels.len());
    let (mut tight, mut matches, mut worst) = (0, 0, 0.0f32);
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for &(i, _) in &pixels {
        // The translucent pane against the opaque resolve, test 12's bound.
        let (av, bv) = (opaque.hdr[i], b.hdr[i]);
        let within = (0..3).all(|ch| (bv[ch] - av[ch]).abs() <= 3e-3 + 2e-2 * av[ch].abs());
        tight += usize::from(within);
        // The occluded pane over the clear one against the twin's map at the pane.
        let (x, y) = (i as u32 % SIZE, i as u32 / SIZE);
        let (eye, dir) = pixel_ray(&view, x, y);
        let (t, _) = PANE.hit(eye, dir).unwrap();
        let want = twin::sun_occlusion(&twin_view, n, &texels, eye + dir * t);
        (lo, hi) = (lo.min(want), hi.max(want));
        let got = lum(b.hdr[i]) / lum(clear.hdr[i]).max(1e-6);
        let err = (got - want).abs();
        worst = worst.max(err);
        matches += usize::from(err <= 0.01 + 0.02 * want);
    }
    println!(
        "{} compared: {tight} within the opaque bound, {matches} on the twin's map \
         (worst {worst}), the map {lo} to {hi} over the pane",
        pixels.len()
    );
    assert!(hi - lo >= 0.2, "the map varies over the pane: {lo} to {hi}");
    assert!(
        tight * 100 >= pixels.len() * 98,
        "{tight} of {}",
        pixels.len()
    );
    assert!(
        matches * 100 >= pixels.len() * 98,
        "{matches} of {}",
        pixels.len()
    );
    assert!(worst <= 0.05, "worst {worst}");
    assert_eq!((opaque.errors, b.errors, clear.errors), (0, 0, 0));
}

#[test]
fn forward_view_light_follows_the_view() {
    let s = settings(&[(SHADOW_CASCADES, SettingValue::Int(3))]);
    let Some(mut rig) = Rig::new(s) else {
        return;
    };
    rig.add(
        Cuboid {
            centre: Vec3::new(0.0, -0.5, 0.0),
            scale: Vec3::new(20.0, 1.0, 20.0),
        },
        MaterialParams::default(),
        false,
    );
    rig.lighting.set_light(
        1,
        LightDesc::directional(sun_dir(), 20.0).with_shadows(true),
    );
    let vol = probes([2, 2, 2], at(-1.0, 0.0, -2.0), 1.5);
    rig.lighting.set_probes(Some(vol.clone()));
    let view =
        View::perspective(ViewId(0), at(0.0, 1.0, 2.0), 1.0, 64, 64).looking_at(at(0.0, 0.5, -1.0));
    let shadow_view = View::shadow(ViewId(1), at(0.0, 6.0, 0.0), 8.0, 20.0, 64);
    rig.render(&[view.clone(), shadow_view.clone()], 1);
    let published = rig
        .lighting
        .forward_view_light(ViewId(0))
        .expect("published");
    assert_eq!(published.cascades.len(), 3);
    for pair in published.cascades.windows(2) {
        assert!(pair[0].far_m < pair[1].far_m, "{published:?}");
    }
    assert!((published.cascades[2].far_m - s.shadow_distance_m).abs() <= 1e-3);
    let grid = ClusterGrid::for_view(&rig.lighting.cluster_config(), 64, 64);
    let froxels = published.froxels.expect("froxels");
    assert_eq!(froxels.dims, [grid.x, grid.y, grid.z]);
    assert_eq!(froxels.max_per_froxel, s.max_per_froxel);
    assert_eq!(published.shadow.samples, s.pcf_samples);
    assert_eq!(published.shadow.resolution, s.shadow_resolution);
    let origin = vol.origin.relative_to(rig.r.scene().origin());
    let p = published.probes.expect("probes");
    assert!((p.origin - origin).length() <= 1e-4, "{p:?} {origin:?}");
    assert_eq!((p.spacing_m, p.dims), (vol.spacing_m, vol.dims));
    assert!(rig.lighting.forward_view_light(ViewId(1)).is_none());

    // A sun without shadows and no probes.
    rig.lighting.set_light(
        1,
        LightDesc::directional(sun_dir(), 20.0).with_shadows(false),
    );
    rig.lighting.set_probes(None);
    rig.render(&[view], 1);
    let published = rig
        .lighting
        .forward_view_light(ViewId(0))
        .expect("published");
    assert!(published.cascades.is_empty());
    assert!(published.probes.is_none());
    assert!(published.froxels.is_some());
}
