//! LGT-36: run-time blending between baked time keys. The floor and box of `tests/runtime.rs`
//! baked under two suns (a probe volume and a lightmap atlas a key) and drawn by the renderer
//! with both keys: the end keys reproduce each bake bit for bit, the midpoint matches the CPU
//! twins, the pair and weight follow the sun as LGT-31's relit captures do, one key is
//! today's path, and only the pair's keys are on the GPU. Skipped without an adapter.

use euc_asset_format::f16_to_f32;
use euc_lighting::captures::sun_key_shares;
use euc_lighting::lightmap::LightmapTexel;
use euc_lighting::time_keys::{
    blend_lightmap_texel, blend_probe_entries, key_blend, KeyBlend, LightmapSample,
};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingDebug, LightingFeature, LightingHandle,
    LightingSettings, Lightmap, LightmapId, LightmapReceiver, ProbeVolume, ReflectionMethod,
    ShadowMethod, SkyLight, LIGHTMAP_TARGET, LINEAR_DEPTH, LIT_HDR,
};
use euc_lighting_bake::{
    bake_lightmap, bake_probe_volume, generate_lightmap_uvs, BakeMaterial, BakeScene, BakeSun,
    LightmapInstance, LightmapMesh, LightmapReceivers, LightmapSettings, ProbeBakeSettings,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, InstanceId, MaterialParams, MeshData, QualityTier, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 96;
const SKY: f32 = 400.0;
const SUN_LUX: f32 = 10_000.0;
const BOX_LO: [f32; 3] = [1.5, 0.0, 1.5];
const BOX_HI: [f32; 3] = [2.5, 1.0, 2.5];

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / l)
}

fn vec3(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// Key 0: a high sun; key 1: a low one from the side, whose box shadow falls elsewhere.
fn key_suns() -> [[f32; 3]; 2] {
    [unit([0.3, 1.0, 0.25]), unit([1.0, 0.45, 0.2])]
}

/// One key's bake: the floor's atlas and a probe volume around the box.
#[derive(Clone)]
struct KeyBake {
    lightmap: Lightmap,
    probes: ProbeVolume,
}

struct Baked {
    receivers: LightmapReceivers,
    keys: Vec<KeyBake>,
}

fn bake() -> Baked {
    let settings = LightmapSettings::new().with_density(8.0).with_samples(64);
    let grid = LightmapMesh::grid([4.0, 4.0], 4);
    let uvs = generate_lightmap_uvs(&grid, &settings.uv_settings()).unwrap();
    let receivers = LightmapReceivers {
        meshes: vec![uvs.apply(&grid)],
        instances: vec![LightmapInstance::at(0, [0.0; 3])],
    };
    let keys = key_suns()
        .into_iter()
        .map(|sun| {
            let mut scene = BakeScene::default().with_sky([SKY; 3]);
            scene.sun = Some(BakeSun {
                direction: sun,
                illuminance: [SUN_LUX; 3],
            });
            let floor = scene.material(BakeMaterial::diffuse([0.5; 3]));
            let solid = scene.material(BakeMaterial::diffuse([0.5; 3]).solid());
            scene.cuboid(BOX_LO, BOX_HI, solid);
            receivers.add_to_scene(&mut scene, &[floor]).unwrap();
            let lightmap = bake_lightmap(&scene, &receivers, &settings)
                .unwrap()
                .to_lightmap();
            // Probes off the box, over and around it.
            let origin = WorldPos(DVec3::new(0.25, 0.3, 0.25));
            let probes = bake_probe_volume(
                &scene,
                &ProbeBakeSettings::new(origin, 1.15, [4, 2, 4]).with_rays(64),
            )
            .unwrap();
            KeyBake { lightmap, probes }
        })
        .collect();
    Baked { receivers, keys }
}

fn settings() -> LightingSettings {
    LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        shadow_method: ShadowMethod::Baked,
        reflections: ReflectionMethod::Probes,
        contact_shadows: false,
        volume: false,
        pcf_samples: 1,
        reflection_captures: false,
        ..LightingSettings::for_tier(QualityTier::High)
    }
}

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    view: View,
    floor: Option<InstanceId>,
}

fn spawn(r: &mut Renderer, device: &Device, mesh: &MeshData, at: Vec3) -> InstanceId {
    let handle = r.scene_mut().meshes_mut().upload(device, mesh).unwrap();
    let geometry = r.scene_mut().meshes_mut().single(handle).unwrap();
    let scene = r.scene_mut();
    let material = scene.add_material(MaterialParams {
        base_color: [0.5, 0.5, 0.5, 1.0],
        roughness: 1.0,
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(
        geometry,
        WorldPos(DVec3::new(at.x as f64, at.y as f64, at.z as f64)),
    );
    desc.material = material;
    scene.spawn(desc).unwrap()
}

/// A plain or keyed bake, as the rig shows it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Show {
    /// Key `k` through `add_lightmap` and `set_baked_probes`.
    Plain(usize),
    /// Every key through `add_keyed_lightmap` and `set_keyed_probes`.
    Keyed,
}

/// What a frame showed: the lightmap pass's target and the resolve's indirect light.
#[derive(Clone, PartialEq)]
struct Frame {
    lightmap: Vec<[u32; 4]>,
    indirect: Vec<[f32; 4]>,
}

impl Rig {
    fn new(settings: LightingSettings) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).unwrap();
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).unwrap();
        lighting.request_capture(&[LIT_HDR, LINEAR_DEPTH, LIGHTMAP_TARGET]);
        lighting.set_settings(settings);
        lighting.set_debug(LightingDebug::DiffuseIndirect);
        lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [SKY; 3],
            lower_hemisphere_color: [SKY; 3],
        });
        Some(Self {
            floor: None,
            r,
            lighting,
            view: View::perspective(
                ViewId(0),
                WorldPos(DVec3::new(2.0, 6.5, -1.0)),
                0.9,
                SIZE,
                SIZE,
            )
            .looking_at(WorldPos(DVec3::new(2.0, 0.0, 2.2))),
        })
    }

    /// Spawns the floor (with the bake's lightmap UVs) and the box.
    fn with_content(mut self, b: &Baked) -> Self {
        let device = self.r.device().clone();
        let lm = &b.receivers.meshes[0];
        let mut floor = MeshData::new(lm.positions.clone(), lm.indices.clone());
        floor.normals = vec![[0.0, 1.0, 0.0]; lm.positions.len()];
        floor.uvs = vec![[0.0; 2]; lm.positions.len()];
        floor.uv1 = lm.uvs.clone().unwrap();
        self.floor = Some(spawn(&mut self.r, &device, &floor, Vec3::ZERO));
        spawn(
            &mut self.r,
            &device,
            &MeshData::cube(0.5),
            Vec3::new(2.0, 0.5, 2.0),
        );
        self
    }

    /// The frame's directional light, travelling away from unit `to_sun`.
    fn sun(&self, to_sun: [f32; 3]) {
        self.lighting.set_light(
            1,
            LightDesc::directional(vec3(to_sun) * -1.0, SUN_LUX).with_shadows(true),
        );
    }

    /// Places `show`'s probes and atlas, the floor its receiver; returns the atlas.
    fn show(&self, b: &Baked, show: Show, receivers: bool) -> LightmapId {
        let keys: Vec<Vec3> = key_suns().iter().map(|k| vec3(*k)).collect();
        let id = match show {
            Show::Plain(k) => {
                self.lighting
                    .set_baked_probes(b.keys[k].probes.clone(), &[])
                    .unwrap();
                self.lighting
                    .add_lightmap(b.keys[k].lightmap.clone(), &[])
                    .unwrap()
            }
            Show::Keyed => {
                let volumes = b.keys.iter().map(|k| k.probes.clone()).collect();
                self.lighting.set_keyed_probes(&keys, volumes, &[]).unwrap();
                let atlases = b.keys.iter().map(|k| k.lightmap.clone()).collect();
                self.lighting
                    .add_keyed_lightmap(&keys, atlases, &[])
                    .unwrap()
            }
        };
        if receivers {
            self.lighting
                .set_receiver(1, LightmapReceiver::new(self.floor.unwrap(), id, 0));
        } else {
            self.lighting.remove_receiver(1);
        }
        id
    }

    fn render(&mut self) -> Frame {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(&self.view),
                time: 0.0,
            })
            .unwrap();
        let device = self.r.device();
        let words = self
            .lighting
            .read_capture(device, self.view.id, LIGHTMAP_TARGET)
            .map(|d| {
                d.bytes
                    .as_chunks::<16>()
                    .0
                    .iter()
                    .map(|t| {
                        std::array::from_fn(|k| {
                            u32::from_le_bytes([t[k * 4], t[k * 4 + 1], t[k * 4 + 2], t[k * 4 + 3]])
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let indirect = self
            .lighting
            .read_capture(device, self.view.id, LIT_HDR)
            .unwrap()
            .to_f32()
            .unwrap();
        Frame {
            lightmap: words,
            indirect,
        }
    }

    /// The captured linear depth.
    fn depth(&self) -> Vec<[f32; 4]> {
        self.lighting
            .read_capture(self.r.device(), self.view.id, LINEAR_DEPTH)
            .unwrap()
            .to_f32()
            .unwrap()
    }

    /// The world point at pixel `(x, y)` from `depth`, if something is there.
    fn world(&self, depth: &[[f32; 4]], x: u32, y: u32) -> Option<[f32; 3]> {
        let d = depth[(y * SIZE + x) as usize][0];
        if d <= 0.0 {
            return None;
        }
        let p = self.view.projection_matrix();
        let ndc_x = (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
        let ndc_y = 1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0;
        let local = Vec3::new(ndc_x * d / p.at(0, 0), ndc_y * d / p.at(1, 1), -d);
        let w = self.view.rotation.rotate(local) + self.view.position.relative_to(WorldPos::ORIGIN);
        Some([w.x, w.y, w.z])
    }
}

/// The frame of key `k` drawn plainly, on a rig of its own.
fn plain(b: &Baked, k: usize, receivers: bool) -> Option<Frame> {
    let mut rig = Rig::new(settings())?.with_content(b);
    rig.sun(key_suns()[0]);
    rig.show(b, Show::Plain(k), receivers);
    rig.render();
    Some(rig.render())
}

fn same_bits(a: &[[f32; 4]], b: &[[f32; 4]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.iter().zip(y).all(|(p, q)| p.to_bits() == q.to_bits()))
}

#[test]
fn end_keys_reproduce_each_bake() {
    let b = bake();
    assert_eq!(b.keys[0].lightmap.rects, b.keys[1].lightmap.rects);
    let Some(want0) = plain(&b, 0, true) else {
        eprintln!("no adapter; skipped");
        return;
    };
    let want1 = plain(&b, 1, true).unwrap();
    assert!(want0 != want1, "the two keys' bakes look the same");
    let mut rig = Rig::new(settings()).unwrap().with_content(&b);
    rig.sun(key_suns()[0]);
    rig.show(&b, Show::Keyed, true);
    let suns = key_suns();
    for (k, want) in [(0, &want0), (1, &want1), (0, &want0)] {
        rig.lighting.set_key_sun(Some(vec3(suns[k])));
        rig.render();
        let got = rig.render();
        let stats = rig.lighting.time_key_stats();
        assert_eq!(stats.probe_keys, Some(KeyBlend::single(k)), "{stats:?}");
        assert_eq!(stats.lightmap_keys[0].1, KeyBlend::single(k), "{stats:?}");
        assert!(stats.resident_keys <= 2);
        assert_eq!(got.lightmap, want.lightmap, "key {k}'s lightmap texels");
        assert!(
            same_bits(&got.indirect, &want.indirect),
            "key {k}'s indirect light"
        );
    }
}

/// The atlas's textures decoded on the CPU, row-major: irradiance, direction, mask.
struct Decoded {
    width: u32,
    height: u32,
    irradiance: Vec<[f32; 4]>,
    direction: Vec<[f32; 4]>,
    mask: Vec<[f32; 4]>,
}

fn decode(l: &Lightmap) -> Decoded {
    let halves = l.irradiance.level_rgba16f(0).unwrap();
    let irradiance = halves
        .as_chunks::<8>()
        .0
        .iter()
        .map(|t| std::array::from_fn(|c| f16_to_f32(u16::from_le_bytes([t[c * 2], t[c * 2 + 1]]))))
        .collect();
    let bytes = |t: &euc_asset_format::CookedTexture| -> Vec<[f32; 4]> {
        t.level_rgba8(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p.map(|v| f32::from(v) / 255.0))
            .collect()
    };
    Decoded {
        width: l.width,
        height: l.height,
        irradiance,
        direction: bytes(&l.direction),
        mask: bytes(&l.shadow),
    }
}

impl Decoded {
    /// Bilinear, clamped, as the GPU's linear sampler reads `uv`.
    fn at(&self, texels: &[[f32; 4]], uv: [f32; 2]) -> [f32; 4] {
        let (w, h) = (self.width, self.height);
        let (x, y) = (uv[0] * w as f32 - 0.5, uv[1] * h as f32 - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let at = |dx: i64, dy: i64| {
            let xi = (x0 as i64 + dx).clamp(0, w as i64 - 1);
            let yi = (y0 as i64 + dy).clamp(0, h as i64 - 1);
            texels[(yi * w as i64 + xi) as usize]
        };
        let lerp = |a: [f32; 4], b: [f32; 4], t: f32| -> [f32; 4] {
            std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
        };
        lerp(
            lerp(at(0, 0), at(1, 0), fx),
            lerp(at(0, 1), at(1, 1), fx),
            fy,
        )
    }

    fn sample(&self, uv: [f32; 2]) -> LightmapSample {
        let e = self.at(&self.irradiance, uv);
        LightmapSample {
            irradiance: [e[0], e[1], e[2]],
            direction: self.at(&self.direction, uv),
            mask: self.at(&self.mask, uv),
        }
    }
}

/// The floor's lightmap UV at world point `p` on it, in the atlas.
fn atlas_uv(b: &Baked, p: [f32; 3]) -> Option<[f32; 2]> {
    let mesh = &b.receivers.meshes[0];
    let uvs = mesh.uvs.as_ref().unwrap();
    for t in mesh.indices.chunks(3) {
        let c = [0, 1, 2].map(|k| mesh.positions[t[k] as usize]);
        let (a, bb, cc) = ([c[0][0], c[0][2]], [c[1][0], c[1][2]], [c[2][0], c[2][2]]);
        let d = (bb[0] - a[0]) * (cc[1] - a[1]) - (cc[0] - a[0]) * (bb[1] - a[1]);
        let b1 = ((p[0] - a[0]) * (cc[1] - a[1]) - (cc[0] - a[0]) * (p[2] - a[1])) / d;
        let b2 = ((bb[0] - a[0]) * (p[2] - a[1]) - (p[0] - a[0]) * (bb[1] - a[1])) / d;
        let b0 = 1.0 - b1 - b2;
        if b0 >= -1e-5 && b1 >= -1e-5 && b2 >= -1e-5 {
            let uv = [0, 1].map(|k| {
                b0 * uvs[t[0] as usize][k] + b1 * uvs[t[1] as usize][k] + b2 * uvs[t[2] as usize][k]
            });
            let so = b.keys[0].lightmap.scale_offset(0);
            return Some([uv[0] * so[0] + so[2], uv[1] * so[1] + so[3]]);
        }
    }
    None
}

/// Floor points away from its edges and the box's foot by `margin`.
fn inner_floor(p: [f32; 3], margin: f32) -> bool {
    let inside = |v: f32, lo: f32, hi: f32| v > lo - margin && v < hi + margin;
    p[1].abs() < 0.02
        && (margin..4.0 - margin).contains(&p[0])
        && (margin..4.0 - margin).contains(&p[2])
        && !(inside(p[0], BOX_LO[0], BOX_HI[0]) && inside(p[2], BOX_LO[2], BOX_HI[2]))
}

/// A volume whose GPU entries are `entries` (as `blend_probe_entries` gives them) over `like`'s
/// grid.
fn volume_of(like: &ProbeVolume, entries: &[[f32; 4]]) -> ProbeVolume {
    let mut v = like.clone();
    let channels = v.shadow_channels();
    for (i, probe) in entries.chunks(9).enumerate() {
        for (k, e) in probe.iter().enumerate() {
            v.probes[i].coeffs[k] = [e[0], e[1], e[2]];
        }
        v.valid[i] = probe[0][3] > 0.5;
        if channels > 0 {
            v.shadow[i] = std::array::from_fn(|c| if c < channels { probe[c + 1][3] } else { 0.0 });
        }
    }
    assert_eq!(v.gpu_coefficients(), entries);
    v
}

#[test]
fn midpoint_matches_the_cpu_twin() {
    let b = bake();
    let Some(rig) = Rig::new(settings()) else {
        eprintln!("no adapter; skipped");
        return;
    };
    let mut rig = rig.with_content(&b);
    let suns = key_suns();
    rig.sun(suns[0]);
    rig.show(&b, Show::Keyed, true);
    let mid = unit(std::array::from_fn(|c| suns[0][c] + suns[1][c]));
    rig.lighting.set_key_sun(Some(vec3(mid)));
    rig.render();
    let got = rig.render();
    let stats = rig.lighting.time_key_stats();
    let blend = stats.lightmap_keys[0].1;
    assert_eq!(blend.keys(), [0, 1]);
    assert!((blend.weight - 0.5).abs() < 1e-3, "{blend:?}");
    assert_eq!(stats.probe_keys, Some(blend));
    assert!(stats.probe_blends >= 1);

    // The lightmap texels against the twin of the two decoded atlases.
    let (a, c) = (decode(&b.keys[0].lightmap), decode(&b.keys[1].lightmap));
    let n = [0.0, 1.0, 0.0];
    let mut pairs = Vec::new();
    let depth = rig.depth();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let Some(p) = rig.world(&depth, x, y).filter(|p| inner_floor(*p, 0.15)) else {
                continue;
            };
            let t = LightmapTexel::from_words(got.lightmap[(y * SIZE + x) as usize]);
            assert_eq!(t.lightmap, Some(0), "pixel ({x}, {y}) has no lightmap");
            let uv = atlas_uv(&b, p).unwrap();
            pairs.push((
                t,
                blend_lightmap_texel(a.sample(uv), c.sample(uv), blend.weight, n),
            ));
        }
    }
    let brightest = pairs.iter().flat_map(|(_, e)| e.0).fold(1e-3f32, f32::max);
    let (mut e_sum, mut e_worst, mut m_sum, mut m_worst) = (0.0, 0.0f32, 0.0, 0.0f32);
    for (t, (lit, mask)) in &pairs {
        for (g, w) in t.irradiance.iter().zip(lit) {
            let err = (g - w).abs() / brightest;
            e_sum += err;
            e_worst = e_worst.max(err);
        }
        let err = (t.mask[0] - mask[0]).abs();
        m_sum += err;
        m_worst = m_worst.max(err);
    }
    let count = pairs.len().max(1) as f32;
    let (e_mean, m_mean) = (e_sum / (3.0 * count), m_sum / count);
    eprintln!(
        "{} floor pixels at weight {}: irradiance mean {e_mean}, worst {e_worst}; sun mask mean {m_mean}, worst {m_worst}",
        pairs.len(),
        blend.weight
    );
    assert!(pairs.len() > 1000, "only {} floor pixels", pairs.len());
    // LGT-21's bounds for one key against the CPU bake.
    assert!(
        e_mean < 0.01 && e_worst < 0.04,
        "irradiance mean {e_mean}, worst {e_worst}"
    );
    assert!(
        m_mean < 0.01 && m_worst < 0.05,
        "mask mean {m_mean}, worst {m_worst}"
    );

    // The probes: the blend pass's buffer against a volume blended on the CPU, drawn plainly.
    // Without receivers the floor reads the probes too.
    rig.show(&b, Show::Keyed, false);
    rig.render();
    let keyed = rig.render().indirect;
    let entries = blend_probe_entries(
        &b.keys[0].probes.gpu_coefficients(),
        &b.keys[1].probes.gpu_coefficients(),
        blend.weight,
    );
    let mut twin = Rig::new(settings()).unwrap().with_content(&b);
    twin.sun(suns[0]);
    twin.lighting
        .set_baked_probes(volume_of(&b.keys[0].probes, &entries), &[])
        .unwrap();
    twin.render();
    let want = twin.render().indirect;
    let scale = want
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .fold(1e-3f32, f32::max);
    let worst = keyed
        .iter()
        .zip(&want)
        .flat_map(|(g, w)| (0..3).map(move |c| (g[c] - w[c]).abs() / scale))
        .fold(0.0f32, f32::max);
    eprintln!("probes: worst {worst} of the brightest against the CPU twin");
    // One f32 rounding of the blend (a fused multiply-add on the GPU), carried through the
    // resolve's sum.
    assert!(worst < 1e-5, "probe blend worst {worst}");
    // And not a key alone.
    let key0 = plain(&b, 0, false).unwrap().indirect;
    assert!(!same_bits(&keyed, &key0));
}

#[test]
fn weight_follows_the_sun_like_relit_captures() {
    let b = bake();
    let Some(rig) = Rig::new(LightingSettings {
        time_key_hysteresis_deg: 0.0,
        probe_blend_step: 1.0 / 4096.0,
        ..settings()
    }) else {
        eprintln!("no adapter; skipped");
        return;
    };
    let mut rig = rig.with_content(&b);
    let suns = key_suns();
    rig.show(&b, Show::Keyed, true);
    let keys: Vec<Vec3> = suns.iter().map(|k| vec3(*k)).collect();
    // From past key 0 to past key 1 along the arc through both: the frame's sun drives the
    // blend, as it drives the captures' relight.
    for step in 0..=12 {
        let t = step as f32 / 10.0 - 0.1;
        let to_sun = vec3(unit(std::array::from_fn(|c| {
            suns[0][c] * (1.0 - t) + suns[1][c] * t
        })));
        rig.sun([to_sun.x, to_sun.y, to_sun.z]);
        rig.render();
        let stats = rig.lighting.time_key_stats();
        let want = key_blend(&keys, &[true, true], to_sun).unwrap();
        let shares = sun_key_shares(&keys, to_sun);
        let share = |k: usize| shares.iter().find(|(i, _)| *i == k).map_or(0.0, |s| s.1);
        // The light's direction is renormalised on the way: within a few f32 steps.
        let got = stats.lightmap_keys[0].1;
        assert_eq!(got.keys(), want.keys(), "t = {t}");
        assert!(
            (got.weight - want.weight).abs() < 1e-5,
            "t = {t}: {got:?} {want:?}"
        );
        if want.first != want.second {
            assert_eq!(want.weight, share(want.second));
        }
        let probes = stats.probe_keys.unwrap();
        assert_eq!(probes.keys(), want.keys());
        assert!(
            (probes.weight - want.weight).abs() < 1.0 / 4096.0,
            "{probes:?} {want:?}"
        );
    }
}

#[test]
fn one_key_is_a_no_op() {
    let b = bake();
    let Some(want) = plain(&b, 0, true) else {
        eprintln!("no adapter; skipped");
        return;
    };
    let mut rig = Rig::new(settings()).unwrap().with_content(&b);
    rig.sun(key_suns()[0]);
    let key = [vec3(key_suns()[1])];
    rig.lighting
        .set_keyed_probes(&key, vec![b.keys[0].probes.clone()], &[])
        .unwrap();
    let id = rig
        .lighting
        .add_keyed_lightmap(&key, vec![b.keys[0].lightmap.clone()], &[])
        .unwrap();
    rig.lighting
        .set_receiver(1, LightmapReceiver::new(rig.floor.unwrap(), id, 0));
    rig.render();
    let got = rig.render();
    let stats = rig.lighting.time_key_stats();
    assert_eq!(stats.probe_keys, None);
    assert_eq!(stats.probe_blends, 0);
    assert!(stats.lightmap_keys.is_empty());
    assert_eq!(stats.key_uploads, 0);
    assert_eq!(got.lightmap, want.lightmap);
    assert!(same_bits(&got.indirect, &want.indirect));
}

#[test]
fn only_two_keys_are_resident() {
    let b = bake();
    let Some(rig) = Rig::new(settings()) else {
        eprintln!("no adapter; skipped");
        return;
    };
    let mut rig = rig.with_content(&b);
    rig.sun(key_suns()[0]);
    // Four keys along an arc from the east horizon to overhead (two bakes, alternated: the
    // residency does not look at what they hold).
    let arc = |deg: f32| {
        let r = deg.to_radians();
        Vec3::new(r.cos(), r.sin(), 0.0)
    };
    let keys: Vec<Vec3> = [10.0, 35.0, 60.0, 85.0].map(arc).to_vec();
    let volumes = (0..4).map(|k| b.keys[k % 2].probes.clone()).collect();
    rig.lighting.set_keyed_probes(&keys, volumes, &[]).unwrap();
    let atlases = (0..4).map(|k| b.keys[k % 2].lightmap.clone()).collect();
    let id = rig
        .lighting
        .add_keyed_lightmap(&keys, atlases, &[])
        .unwrap();
    rig.lighting
        .set_receiver(1, LightmapReceiver::new(rig.floor.unwrap(), id, 0));
    let mut pairs = Vec::new();
    for step in 0..=40 {
        rig.lighting
            .set_key_sun(Some(arc(5.0 + step as f32 * 2.25)));
        rig.render();
        let stats = rig.lighting.time_key_stats();
        assert!(stats.resident_keys <= 2, "step {step}: {stats:?}");
        let pair = stats.lightmap_keys[0].1.keys();
        if pairs.last() != Some(&pair) {
            pairs.push(pair);
        }
    }
    // Each key goes up once per set as the sun passes: probes and the atlas. Beyond the end
    // keys the two nearest still blend, as LGT-31's rule has it.
    let stats = rig.lighting.time_key_stats();
    assert_eq!(pairs, [[0, 1], [1, 2], [2, 3]], "{pairs:?}");
    assert_eq!(stats.key_uploads, 8, "{stats:?}");
    // Removing the atlas frees its keys.
    rig.lighting.remove_lightmap(id);
    rig.lighting
        .set_baked_probes(b.keys[0].probes.clone(), &[])
        .unwrap();
    rig.render();
    assert_eq!(rig.lighting.time_key_stats().resident_keys, 0);
}

#[test]
fn blend_off_takes_the_nearest_key() {
    let b = bake();
    let Some(want0) = plain(&b, 0, true) else {
        eprintln!("no adapter; skipped");
        return;
    };
    let want1 = plain(&b, 1, true).unwrap();
    let mut rig = Rig::new(LightingSettings {
        time_key_blend: false,
        ..settings()
    })
    .unwrap()
    .with_content(&b);
    let suns = key_suns();
    rig.sun(suns[0]);
    rig.show(&b, Show::Keyed, true);
    for (t, want) in [(0.3, &want0), (0.7, &want1)] {
        let to_sun = unit(std::array::from_fn(|c| {
            suns[0][c] * (1.0 - t) + suns[1][c] * t
        }));
        rig.lighting.set_key_sun(Some(vec3(to_sun)));
        rig.render();
        let got = rig.render();
        assert_eq!(got.lightmap, want.lightmap, "t = {t}");
        assert!(same_bits(&got.indirect, &want.indirect), "t = {t}");
        assert!(rig.lighting.time_key_stats().resident_keys <= 1);
    }
}

/// The costs the Built paragraph states: the lightmap pass reading one key and two, and
/// `lighting.probe_blend` over the largest cell volume LGT-22 places (32,768 probes). GPU
/// timestamps where the adapter has them; prints, records nothing.
#[test]
#[ignore = "prints costs; run by hand"]
fn measure_time_key_costs() {
    let _alone = euc_verify_harness::bench::exclusive();
    let b = bake();
    let Some(rig) = Rig::new(LightingSettings {
        probe_blend_step: 1.0 / 4096.0,
        ..settings()
    }) else {
        println!("no adapter");
        return;
    };
    let mut rig = rig.with_content(&b);
    rig.lighting.set_debug(LightingDebug::None);
    let suns = key_suns();
    rig.sun(suns[0]);
    let big = |seed: f32| {
        let mut v = ProbeVolume::new(WorldPos(DVec3::new(-30.0, -1.0, -30.0)), 2.0, [32, 32, 32]);
        for (i, p) in v.probes.iter_mut().enumerate() {
            for (k, c) in p.coeffs.iter_mut().enumerate() {
                *c = [(i + k) as f32 * 1e-3 + seed; 3];
            }
        }
        v
    };
    let keys: Vec<Vec3> = suns.iter().map(|k| vec3(*k)).collect();
    rig.lighting
        .set_keyed_probes(&keys, vec![big(1.0), big(2.0)], &[])
        .unwrap();
    let atlases = b.keys.iter().map(|k| k.lightmap.clone()).collect();
    let id = rig
        .lighting
        .add_keyed_lightmap(&keys, atlases, &[])
        .unwrap();
    rig.lighting
        .set_receiver(1, LightmapReceiver::new(rig.floor.unwrap(), id, 0));
    let device = rig.r.device().clone();
    let frames = 9;
    let measure = |rig: &mut Rig, to_sun: &dyn Fn(usize) -> [f32; 3]| {
        let mut out: Vec<(String, Vec<f64>)> = Vec::new();
        for f in 0..frames {
            rig.lighting.set_key_sun(Some(vec3(to_sun(f))));
            rig.render();
            for (name, ms) in rig.lighting.pass_timings(&device) {
                match out.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, v)) => v.push(ms),
                    None => out.push((name, vec![ms])),
                }
            }
        }
        out
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    println!("adapter: {}", device.info().name);
    let one = measure(&mut rig, &|_| suns[0]);
    let two = measure(&mut rig, &|f| {
        // The weight moves every frame, so the probes are blended every frame.
        let t = 0.3 + 0.02 * f as f32;
        unit(std::array::from_fn(|c| {
            suns[0][c] * (1.0 - t) + suns[1][c] * t
        }))
    });
    for (label, rows) in [("one key", one), ("two keys, blending", two)] {
        for (name, v) in rows {
            if name.contains("lightmap") || name.contains("probe_blend") {
                println!(
                    "{label}: {name} median {:.4} ms over {}",
                    median(v.clone()),
                    v.len()
                );
            }
        }
    }
}
