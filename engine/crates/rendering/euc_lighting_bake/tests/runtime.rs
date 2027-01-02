//! LGT-21: lightmaps at run time. A floor baked by LGT-20 (whose goldens hold the bake against
//! the path-traced reference, LGT-03) drawn by the renderer with its lightmap: the lightmap
//! pass's irradiance and shadow mask against the CPU bake, the resolve reading them, baked
//! casters leaving the cascades while dynamic ones stay, and `r.shadow.method` changing nothing
//! on content without lightmaps. Skipped without an adapter.

use std::f32::consts::PI;

use euc_asset_format::f16_to_f32;
use euc_lighting::lightmap::{lightmap_irradiance, LightmapTexel};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightKey, LightingDebug, LightingFeature, LightingHandle,
    LightingSettings, LightingStats, Lightmap, LightmapReceiver, ReflectionMethod, ShadowMethod,
    SkyLight, LIGHTMAP_TARGET, LINEAR_DEPTH, LIT_HDR,
};
use euc_lighting_bake::{
    bake_lightmap, generate_lightmap_uvs, BakeMaterial, BakePoint, BakeScene, BakeSun,
    LightmapInstance, LightmapMesh, LightmapReceivers, LightmapSettings,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, InstanceId, MaterialParams, MeshData, QualityTier, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 128;
const SKY: f32 = 400.0;
const SUN_LUX: f32 = 10_000.0;
const LAMP_CD: f32 = 500.0;
const LAMP: [f32; 3] = [3.5, 0.5, 3.5];
const BOX_LO: [f32; 3] = [1.5, 0.0, 1.5];
const BOX_HI: [f32; 3] = [2.5, 1.0, 2.5];

fn to_sun() -> [f32; 3] {
    let v: [f32; 3] = [0.5, 1.0, 0.2];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / l)
}

/// A 4 m floor with a solid box on it, lit by the sky, the sun and one lamp, baked with the
/// floor as the one receiver: the box is in the scene as a caster only.
struct Baked {
    receivers: LightmapReceivers,
    lightmap: Lightmap,
}

fn bake() -> Baked {
    let mut scene = BakeScene::default().with_sky([SKY; 3]);
    scene.sun = Some(BakeSun {
        direction: to_sun(),
        illuminance: [SUN_LUX; 3],
    });
    scene.points.push(BakePoint {
        position: LAMP,
        intensity: [LAMP_CD; 3],
    });
    let floor = scene.material(BakeMaterial::diffuse([0.5; 3]));
    let solid = scene.material(BakeMaterial::diffuse([0.5; 3]).solid());
    scene.cuboid(BOX_LO, BOX_HI, solid);
    bake_receiver(scene, &LightmapMesh::grid([4.0, 4.0], 4), floor)
}

/// `scene` with `mesh` of `material` in it, baked with that mesh as the one receiver.
fn bake_receiver(mut scene: BakeScene, mesh: &LightmapMesh, material: u32) -> Baked {
    let settings = LightmapSettings::new().with_density(8.0).with_samples(256);
    let uvs = generate_lightmap_uvs(mesh, &settings.uv_settings()).unwrap();
    let receivers = LightmapReceivers {
        meshes: vec![uvs.apply(mesh)],
        instances: vec![LightmapInstance::at(0, [0.0; 3])],
    };
    receivers.add_to_scene(&mut scene, &[material]).unwrap();
    let baked = bake_lightmap(&scene, &receivers, &settings).unwrap();
    Baked {
        receivers,
        lightmap: baked.to_lightmap(),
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
    /// Bilinear, clamped, as the GPU's linear sampler reads `uv` in the atlas.
    fn sample(texels: &[[f32; 4]], w: u32, h: u32, uv: [f32; 2]) -> [f32; 4] {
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
}

/// The floor's lightmap UV at world point `p` (on the floor), in the atlas.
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
            let so = b.lightmap.scale_offset(0);
            return Some([uv[0] * so[0] + so[2], uv[1] * so[1] + so[3]]);
        }
    }
    None
}

fn settings(gi: GiMethod, shadows: ShadowMethod) -> LightingSettings {
    LightingSettings {
        ao: AoMethod::Off,
        gi_method: gi,
        shadow_method: shadows,
        reflections: ReflectionMethod::Probes,
        contact_shadows: false,
        volume: false,
        pcf_samples: 1,
        ..LightingSettings::for_tier(QualityTier::High)
    }
}

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    view: View,
}

/// What to put in the rig.
#[derive(Clone, Copy)]
struct Content {
    /// The floor's lightmap and the box's caster entry.
    lightmapped: bool,
    /// The floor's vertex normals, unit.
    floor_normal: [f32; 3],
    /// A dynamic block on the floor, in no lightmap.
    dynamic_block: bool,
    /// The receiver turned inside out by its scale, about the plane x = 2.
    mirrored: bool,
}

const PLAIN: Content = Content {
    lightmapped: true,
    floor_normal: [0.0, 1.0, 0.0],
    dynamic_block: false,
    mirrored: false,
};

fn spawn(r: &mut Renderer, device: &Device, mesh: &MeshData, at: Vec3, scale: Vec3) -> InstanceId {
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
    desc.scale = scale;
    desc.material = material;
    scene.spawn(desc).unwrap()
}

impl Rig {
    fn new(b: &Baked, settings: LightingSettings, content: Content) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).unwrap();
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).unwrap();
        lighting.request_capture(&[LIT_HDR, LINEAR_DEPTH, LIGHTMAP_TARGET]);
        lighting.set_settings(settings);
        lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [SKY; 3],
            lower_hemisphere_color: [SKY; 3],
        });
        let s = to_sun();
        lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(-s[0], -s[1], -s[2]), SUN_LUX),
        );
        let lamp = WorldPos(DVec3::new(LAMP[0] as f64, LAMP[1] as f64, LAMP[2] as f64));
        lighting.set_light(
            2,
            LightDesc::point(lamp, LAMP_CD * 4.0 * PI, 30.0).with_shadows(true),
        );
        let lm = &b.receivers.meshes[0];
        let mut floor = MeshData::new(lm.positions.clone(), lm.indices.clone());
        floor.normals = vec![content.floor_normal; lm.positions.len()];
        floor.uvs = vec![[0.0; 2]; lm.positions.len()];
        floor.uv1 = lm.uvs.clone().unwrap();
        let (at, scale) = match content.mirrored {
            true => (Vec3::new(4.0, 0.0, 0.0), Vec3::new(-1.0, 1.0, 1.0)),
            false => (Vec3::ZERO, Vec3::ONE),
        };
        let floor = spawn(&mut r, &device, &floor, at, scale);
        let cube = MeshData::cube(0.5);
        let box_at = Vec3::new(2.0, 0.5, 2.0);
        let solid = spawn(&mut r, &device, &cube, box_at, Vec3::ONE);
        if content.dynamic_block {
            spawn(
                &mut r,
                &device,
                &cube,
                Vec3::new(1.3, 0.5, 3.2),
                Vec3::new(0.6, 1.0, 0.6),
            );
        }
        if content.lightmapped {
            let id = lighting
                .add_lightmap(b.lightmap.clone(), &[LightKey::User(2)])
                .unwrap();
            lighting.set_receiver(1, LightmapReceiver::new(floor, id, 0));
            lighting.set_receiver(2, LightmapReceiver::caster(solid, id));
        }
        let eye = WorldPos(DVec3::new(2.0, 6.5, -1.0));
        let view = View::perspective(ViewId(0), eye, 0.9, SIZE, SIZE)
            .looking_at(WorldPos(DVec3::new(2.0, 0.0, 2.2)));
        Some(Self { r, lighting, view })
    }

    fn render(&mut self) -> LightingStats {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(&self.view),
                time: 0.0,
            })
            .unwrap();
        self.lighting.stats()
    }

    fn floats(&self, name: &str) -> Vec<[f32; 4]> {
        self.lighting
            .read_capture(self.r.device(), self.view.id, name)
            .unwrap()
            .to_f32()
            .unwrap()
    }

    fn texels(&self) -> Vec<LightmapTexel> {
        let data = self
            .lighting
            .read_capture(self.r.device(), self.view.id, LIGHTMAP_TARGET)
            .unwrap();
        data.bytes
            .as_chunks::<16>()
            .0
            .iter()
            .map(|t| {
                LightmapTexel::from_words(std::array::from_fn(|k| {
                    u32::from_le_bytes([t[k * 4], t[k * 4 + 1], t[k * 4 + 2], t[k * 4 + 3]])
                }))
            })
            .collect()
    }

    /// The world point at pixel `(x, y)` from the captured linear depth, if something is there.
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

/// Floor points away from its edges and the box's foot by `margin`, where bilinear lookups and
/// a pixel's footprint stay on one side of every edge.
fn inner_floor(p: [f32; 3], margin: f32) -> bool {
    let inside = |v: f32, lo: f32, hi: f32| v > lo - margin && v < hi + margin;
    p[1].abs() < 0.02
        && (margin..4.0 - margin).contains(&p[0])
        && (margin..4.0 - margin).contains(&p[2])
        && !(inside(p[0], BOX_LO[0], BOX_HI[0]) && inside(p[2], BOX_LO[2], BOX_HI[2]))
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / l)
}

/// The lightmap pass's texels against the CPU bake on the inner floor: irradiance as a share of
/// the brightest (mean, worst) and the mask's sun and lamp channels (mean, worst).
fn compare(b: &Baked, rig: &Rig, n: [f32; 3]) -> ((f32, f32), (f32, f32), usize) {
    let decoded = decode(&b.lightmap);
    let depth = rig.floats(LINEAR_DEPTH);
    let texels = rig.texels();
    let (w, h) = (decoded.width, decoded.height);
    let mut pairs = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let Some(p) = rig.world(&depth, x, y).filter(|p| inner_floor(*p, 0.15)) else {
                continue;
            };
            let t = texels[(y * SIZE + x) as usize];
            assert_eq!(
                t.lightmap,
                Some(0),
                "pixel ({x}, {y}) at {p:?} has no lightmap"
            );
            let uv = atlas_uv(b, p).expect("on the floor");
            let e = Decoded::sample(&decoded.irradiance, w, h, uv);
            let d = Decoded::sample(&decoded.direction, w, h, uv);
            let m = Decoded::sample(&decoded.mask, w, h, uv);
            let expected = lightmap_irradiance([e[0], e[1], e[2]], d, n);
            pairs.push((t, expected, m));
        }
    }
    let brightest = pairs
        .iter()
        .flat_map(|(_, e, _)| *e)
        .fold(1e-3f32, f32::max);
    let (mut e_sum, mut e_worst, mut m_sum, mut m_worst, mut count) = (0.0, 0.0f32, 0.0, 0.0f32, 0);
    for (t, expected, m) in &pairs {
        for (got, want) in t.irradiance.iter().zip(expected) {
            let err = (got - want).abs() / brightest;
            e_sum += err;
            e_worst = e_worst.max(err);
        }
        // The sun's and the lamp's channels.
        for (got, want) in t.mask.iter().zip(m).take(2) {
            let err = (got - want).abs();
            m_sum += err;
            m_worst = m_worst.max(err);
        }
        count += 1;
    }
    let n = count.max(1) as f32;
    (
        (e_sum / (3.0 * n), e_worst),
        (m_sum / (2.0 * n), m_worst),
        count,
    )
}

#[test]
fn gpu_lightmap_irradiance_and_mask_match_the_cpu_bake() {
    let b = bake();
    let Some(mut rig) = Rig::new(&b, settings(GiMethod::Baked, ShadowMethod::Baked), PLAIN) else {
        eprintln!("no adapter; skipped");
        return;
    };
    let stats = rig.render();
    assert_eq!(stats.lightmap_receivers, 1);
    assert_eq!(stats.lightmap_skipped, 0);
    let ((e_mean, e_worst), (m_mean, m_worst), count) = compare(&b, &rig, [0.0, 1.0, 0.0]);
    eprintln!(
        "{count} floor pixels: irradiance mean {e_mean}, worst {e_worst}; mask mean {m_mean}, worst {m_worst}"
    );
    assert!(count > 2000, "only {count} floor pixels");
    // Real GPUs filter with 8-bit weights; lavapipe agrees to about 0.05%.
    assert!(
        e_mean < 0.01 && e_worst < 0.04,
        "irradiance: mean {e_mean}, worst {e_worst}"
    );
    assert!(
        m_mean < 0.01 && m_worst < 0.05,
        "mask: mean {m_mean}, worst {m_worst}"
    );
}

/// A piece of a wall with its two ends against the next pieces, whose texels are black there. The
/// ends are turned away from the camera, and at the piece's edges the depth bias lets them through:
/// the faces seen go over them, so no dark line shows where two pieces meet (LGT-71).
#[test]
fn the_ends_of_a_wall_piece_draw_no_line_at_its_edges() {
    let mut scene = BakeScene::default().with_sky([SKY; 3]);
    scene.points.push(BakePoint {
        position: LAMP,
        intensity: [LAMP_CD; 3],
    });
    let solid = scene.material(BakeMaterial::diffuse([0.5; 3]).solid());
    for (lo, hi) in [(0.0, 1.5), (2.5, 4.0)] {
        scene.cuboid([lo, 2.0, 1.0], [hi, 3.0, 3.0], solid);
    }
    let cube = MeshData::cube(0.5);
    let at = |p: &[f32; 3]| [2.0 + p[0], 2.5 + p[1], 2.0 + 2.0 * p[2]];
    // The ends last, so that nothing but the order of the two draws puts them under the rest.
    let x = |i: &u32| cube.positions[*i as usize][0];
    let (ends, rest): (Vec<[u32; 3]>, Vec<[u32; 3]>) =
        (cube.indices.as_chunks::<3>().0.iter()).partition(|t| t.iter().all(|i| x(i) == x(&t[0])));
    let piece = LightmapMesh::new(
        cube.positions.iter().map(at).collect(),
        [rest, ends].concat().concat(),
    );
    let b = bake_receiver(scene, &piece, solid);
    for mirrored in [false, true] {
        let content = Content { mirrored, ..PLAIN };
        let settings = settings(GiMethod::Baked, ShadowMethod::Cascaded);
        let Some(mut rig) = Rig::new(&b, settings, content) else {
            return;
        };
        rig.render();
        let lit: Vec<f32> = (rig.texels().iter().filter(|t| t.lightmap == Some(0)))
            .map(|t| t.irradiance[1])
            .collect();
        let most = lit.iter().fold(0.0f32, |a, b| a.max(*b));
        let least = lit.iter().fold(f32::MAX, |a, b| a.min(*b));
        eprintln!(
            "mirrored {mirrored}: {} pixels, from {least} to {most}",
            lit.len()
        );
        assert!(lit.len() > 1000, "{} pixels", lit.len());
        assert!(least > 0.3 * most, "{mirrored}: {least} against {most}");
    }
}

#[test]
fn normal_mapped_pixels_turn_with_the_directional_term() {
    let b = bake();
    let n = normalize([0.35, 1.0, -0.2]);
    let content = Content {
        floor_normal: n,
        ..PLAIN
    };
    let Some(mut rig) = Rig::new(
        &b,
        settings(GiMethod::Baked, ShadowMethod::Cascaded),
        content,
    ) else {
        return;
    };
    rig.render();
    let ((e_mean, e_worst), _, count) = compare(&b, &rig, n);
    eprintln!("{count} pixels: irradiance mean {e_mean}, worst {e_worst}");
    assert!(
        e_mean < 0.01 && e_worst < 0.04,
        "irradiance: mean {e_mean}, worst {e_worst}"
    );
    // And it differs from the face normal's: the term turns the light.
    let flat = compare(&b, &rig, [0.0, 1.0, 0.0]).0;
    assert!(
        flat.0 > e_mean,
        "the tilted normal sees the face normal's light"
    );
}

/// Whether the segment from `p` toward the sun crosses the box `lo..hi`.
fn shadowed_by(p: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> bool {
    let d = to_sun();
    let (mut near, mut far) = (0.0f32, 100.0f32);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if p[k] < lo[k] || p[k] > hi[k] {
                return false;
            }
            continue;
        }
        let (a, b) = ((lo[k] - p[k]) / d[k], (hi[k] - p[k]) / d[k]);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    near < far
}

#[test]
fn the_resolve_reads_the_lightmap_and_baked_casters_leave_the_cascades() {
    let b = bake();
    let content = Content {
        dynamic_block: true,
        ..PLAIN
    };
    let Some(mut rig) = Rig::new(&b, settings(GiMethod::Baked, ShadowMethod::Baked), content)
    else {
        return;
    };
    let baked = rig.render();
    // The box is baked for the sun and lamp's maps, so it leaves both; the dynamic block stays.
    assert!(baked.shadow_baked_out >= 2, "{baked:?}");
    let depth = rig.floats(LINEAR_DEPTH);
    let texels = rig.texels();

    // The resolve's indirect light on a lightmapped pixel is the lightmap's.
    rig.lighting.set_debug(LightingDebug::DiffuseIndirect);
    rig.render();
    let indirect = rig.floats(LIT_HDR);
    // The sun's visibility: the mask times the cascades, which hold only the dynamic block.
    rig.lighting.set_debug(LightingDebug::SunShadow);
    rig.render();
    let sun = rig.floats(LIT_HDR);
    let block = ([1.0, 0.0, 2.9], [1.6, 1.0, 3.5]);
    let (mut checked, mut in_block_shadow, mut dark_under_block) = (0, 0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            let Some(p) = rig.world(&depth, x, y).filter(|p| inner_floor(*p, 0.15)) else {
                continue;
            };
            let t = texels[i];
            let Some(0) = t.lightmap else {
                continue;
            };
            for (shown, want) in indirect[i].iter().zip(t.irradiance) {
                let got = shown * PI;
                assert!(
                    (got - want).abs() <= 1e-3 * want.max(1.0),
                    "indirect at {p:?}: {got} against the lightmap's {want}"
                );
            }
            // Grown and shrunk by a shadow texel and the filter, so edges count as neither.
            let grown = shadowed_by(p, block.0.map(|v| v - 0.15), block.1.map(|v| v + 0.15));
            let shrunk = shadowed_by(p, block.0.map(|v| v + 0.1), block.1.map(|v| v - 0.1));
            if !grown {
                assert!(
                    (sun[i][0] - t.mask[0]).abs() < 0.02,
                    "sun at {p:?}: {} against the mask's {}",
                    sun[i][0],
                    t.mask[0]
                );
                checked += 1;
            } else if shrunk && t.mask[0] > 0.95 {
                in_block_shadow += 1;
                dark_under_block += usize::from(sun[i][0] < 0.5);
            }
        }
    }
    eprintln!(
        "{checked} masked pixels; {dark_under_block} of {in_block_shadow} under the block dark"
    );
    assert!(checked > 1000);
    assert!(
        in_block_shadow > 20 && dark_under_block * 10 >= in_block_shadow * 8,
        "the dynamic block's shadow: {dark_under_block} of {in_block_shadow} dark"
    );

    // Cascaded: every caster is in the maps and nothing is left out.
    rig.lighting
        .set_settings(settings(GiMethod::Baked, ShadowMethod::Cascaded));
    rig.lighting.set_debug(LightingDebug::None);
    let cascaded = rig.render();
    assert_eq!(cascaded.shadow_baked_out, 0);
    assert!(
        cascaded.shadow_meshes > baked.shadow_meshes,
        "{cascaded:?} {baked:?}"
    );
}

#[test]
fn shadow_method_toggles_with_no_change_on_unlit_content() {
    let b = bake();
    let content = Content {
        lightmapped: false,
        dynamic_block: true,
        ..PLAIN
    };
    let mut images = Vec::new();
    for method in [ShadowMethod::Cascaded, ShadowMethod::Baked] {
        let Some(mut rig) = Rig::new(&b, settings(GiMethod::Baked, method), content) else {
            return;
        };
        let stats = rig.render();
        assert_eq!(stats.lightmap_receivers, 0);
        assert_eq!(stats.shadow_baked_out, 0);
        images.push(rig.floats(LIT_HDR));
    }
    assert!(
        images[0] == images[1],
        "r.shadow.method changed a frame without lightmaps"
    );
}
