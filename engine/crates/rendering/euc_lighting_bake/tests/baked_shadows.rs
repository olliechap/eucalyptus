//! LGT-23: static shadows under `r.shadow.method = baked` for every receiver. A 6 m floor baked
//! with its lightmap and a roof baked as a caster only, so under `baked` the roof leaves the
//! sun's cascades; the probes, baked from the same scene, carry the sun's visibility past it.
//! A dynamic character-sized box under the roof, a translucent pane under it, and a lightmapped
//! floor drawn at a coarser LOD must keep the roof's shadow. The probe channels' bake is held
//! against the reference in `goldens.rs`; here the run time is held against the cascades.
//! Skipped without an adapter.

use euc_geometry::CullingFeature;
use euc_lighting::lightmap::LightmapTexel;
use euc_lighting::{
    AoMethod, ClusterConfig, ClusterView, GiMethod, LightDesc, LightingDebug, LightingFeature,
    LightingHandle, LightingSettings, LightingStats, Lightmap, LightmapReceiver, ProbeVolume,
    ReflectionMethod, ShadowMethod, SkyLight, LIGHTMAP_TARGET, LINEAR_DEPTH, LIT_HDR,
};
use euc_lighting_bake::{
    bake_lightmap, bake_probe_volume, generate_lightmap_uvs, BakeMaterial, BakeScene, BakeSun,
    LightmapInstance, LightmapMesh, LightmapReceivers, LightmapSettings, ProbeBakeSettings,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, InstanceId, MaterialParams, MeshData, QualityTier, Renderer,
    RendererDesc, View, ViewId, FORWARD_LIGHTING_VOLUME, MATERIAL_FLAG_TRANSLUCENT,
};
use euc_rhi::Device;

const SIZE: u32 = 128;
const SKY: f32 = 400.0;
const SUN_LUX: f32 = 10_000.0;
const FLOOR_M: f32 = 6.0;
/// The roof: a 3 m slab 2.5 m up, baked as a caster only.
const ROOF_LO: [f32; 3] = [1.5, 2.5, 1.5];
const ROOF_HI: [f32; 3] = [4.5, 2.7, 4.5];
/// A character-sized dynamic box under the roof, and one out in the sun.
const UNDER: ([f32; 3], [f32; 3]) = ([2.35, 0.0, 2.45], [2.85, 1.8, 2.95]);
const OPEN: ([f32; 3], [f32; 3]) = ([4.95, 0.0, 4.95], [5.45, 1.8, 5.45]);
/// The probe grid: 0.5 m apart from 0.25 m, over the floor and up to 2.25 m.
const SPACING: f32 = 0.5;

fn to_sun() -> [f32; 3] {
    let v: [f32; 3] = [0.3, 1.0, 0.2];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / l)
}

fn at(p: [f32; 3]) -> WorldPos {
    WorldPos(DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64))
}

/// The floor's lightmap, its layout and the probes, from one bake scene.
struct Baked {
    receivers: LightmapReceivers,
    lightmap: Lightmap,
    probes: ProbeVolume,
}

fn bake() -> Baked {
    let mut scene = BakeScene::default().with_sky([SKY; 3]);
    scene.sun = Some(BakeSun {
        direction: to_sun(),
        illuminance: [SUN_LUX; 3],
    });
    let floor = scene.material(BakeMaterial::diffuse([0.5; 3]));
    let solid = scene.material(BakeMaterial::diffuse([0.5; 3]).solid());
    scene.cuboid(ROOF_LO, ROOF_HI, solid);
    let settings = LightmapSettings::new().with_density(4.0).with_samples(16);
    let grid = LightmapMesh::grid([FLOOR_M, FLOOR_M], 6);
    let uvs = generate_lightmap_uvs(&grid, &settings.uv_settings()).unwrap();
    let receivers = LightmapReceivers {
        meshes: vec![uvs.apply(&grid)],
        instances: vec![LightmapInstance::at(0, [0.0; 3])],
    };
    receivers.add_to_scene(&mut scene, &[floor]).unwrap();
    let lightmap = bake_lightmap(&scene, &receivers, &settings)
        .unwrap()
        .to_lightmap();
    let probe_settings = ProbeBakeSettings::new(at([0.25; 3]), SPACING, [12, 5, 12]).with_rays(32);
    let probes = bake_probe_volume(&scene, &probe_settings).unwrap();
    assert!(probes.shadow_sun && lightmap.shadow_sun);
    Baked {
        receivers,
        lightmap,
        probes,
    }
}

fn settings(shadows: ShadowMethod) -> LightingSettings {
    LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        shadow_method: shadows,
        reflections: ReflectionMethod::Probes,
        contact_shadows: false,
        volume: false,
        pcf_samples: 1,
        ..LightingSettings::for_tier(QualityTier::High)
    }
}

/// What to put in the rig.
#[derive(Clone, Copy)]
struct Content {
    /// The floor's lightmap and the roof's caster entry.
    lightmapped: bool,
    /// The baked probes, with their shadow channels.
    probes: bool,
    /// The two dynamic boxes.
    boxes: bool,
    /// A translucent pane under the roof.
    pane: bool,
    /// The floor as a two-LOD geometry drawn at its coarser LOD by geometry's cull, and how
    /// many LODs the receiver says hold the layout.
    lods: Option<u32>,
}

const BOXES: Content = Content {
    lightmapped: true,
    probes: true,
    boxes: true,
    pane: false,
    lods: None,
};

/// The pane: 1.2 m square, 2 cm thick, 1 m up, under the roof's middle.
const PANE: ([f32; 3], [f32; 3]) = ([2.4, 0.99, 2.4], [3.6, 1.01, 3.6]);

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    view: View,
}

fn material(r: &mut Renderer, translucent: bool) -> euc_renderer::MaterialId {
    let scene = r.scene_mut();
    let material = scene.add_material(MaterialParams {
        // A translucent surface at full opacity shows only its own light (as LGT-14 tests it).
        base_color: [0.5, 0.5, 0.5, 1.0],
        roughness: 1.0,
        ..MaterialParams::default()
    });
    if translucent {
        scene
            .set_material_flags(material, MATERIAL_FLAG_TRANSLUCENT)
            .unwrap();
    }
    material
}

/// A cube spanning `lo..hi`.
fn cuboid(
    r: &mut Renderer,
    device: &Device,
    lo: [f32; 3],
    hi: [f32; 3],
    translucent: bool,
) -> InstanceId {
    let handle = r
        .scene_mut()
        .meshes_mut()
        .upload(device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = r.scene_mut().meshes_mut().single(handle).unwrap();
    let material = material(r, translucent);
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
    let mut desc = InstanceDesc::new(geometry, at(centre));
    desc.scale = Vec3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
    desc.material = material;
    r.scene_mut().spawn(desc).unwrap()
}

impl Rig {
    fn new(b: &Baked, shadows: ShadowMethod, content: Content) -> Option<Self> {
        let device = Device::headless_for_test()?;
        if content.lods.is_some() && !device.caps().gpu_driven() {
            return None;
        }
        let mut r = Renderer::new(&device, RendererDesc::default()).unwrap();
        if content.lods.is_some() {
            // Geometry's cull picks LODs; an error threshold this large picks the coarsest.
            let mut cull = CullingFeature::new();
            cull.occlusion = false;
            cull.threshold_px = 1.0e6;
            r.add_feature(Box::new(cull)).unwrap();
        }
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).unwrap();
        lighting.request_capture(&[
            LIT_HDR,
            LINEAR_DEPTH,
            LIGHTMAP_TARGET,
            FORWARD_LIGHTING_VOLUME,
        ]);
        lighting.set_settings(settings(shadows));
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

        // The floor, with its lightmap UVs in the second UV set; with `lods`, a second LOD of
        // its four corners, which keep their lightmap UVs as a simplified mesh's vertices do.
        let lm = &b.receivers.meshes[0];
        let uv1 = lm.uvs.clone().unwrap();
        let mut fine = MeshData::new(lm.positions.clone(), lm.indices.clone());
        fine.normals = vec![[0.0, 1.0, 0.0]; lm.positions.len()];
        fine.uvs = vec![[0.0; 2]; lm.positions.len()];
        fine.uv1 = uv1.clone();
        let fine = r.scene_mut().meshes_mut().upload(&device, &fine).unwrap();
        let geometry = match content.lods {
            None => r.scene_mut().meshes_mut().single(fine).unwrap(),
            Some(_) => {
                let corner = |x: f32, z: f32| {
                    lm.positions
                        .iter()
                        .position(|p| p[0] == x && p[1] == 0.0 && p[2] == z)
                        .expect("a corner vertex")
                };
                let corners = [
                    corner(0.0, 0.0),
                    corner(FLOOR_M, 0.0),
                    corner(FLOOR_M, FLOOR_M),
                    corner(0.0, FLOOR_M),
                ];
                let mut coarse = MeshData::new(
                    corners.iter().map(|c| lm.positions[*c]).collect(),
                    vec![0, 2, 1, 0, 3, 2],
                );
                coarse.normals = vec![[0.0, 1.0, 0.0]; 4];
                coarse.uvs = vec![[0.0; 2]; 4];
                coarse.uv1 = corners.iter().map(|c| uv1[*c]).collect();
                let coarse = r.scene_mut().meshes_mut().upload(&device, &coarse).unwrap();
                r.scene_mut()
                    .meshes_mut()
                    .add_geometry(&[(fine, 0.0), (coarse, 0.05)])
                    .unwrap()
            }
        };
        let floor_material = material(&mut r, false);
        let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
        desc.material = floor_material;
        let floor = r.scene_mut().spawn(desc).unwrap();
        let roof = cuboid(&mut r, &device, ROOF_LO, ROOF_HI, false);
        if content.boxes {
            cuboid(&mut r, &device, UNDER.0, UNDER.1, false);
            cuboid(&mut r, &device, OPEN.0, OPEN.1, false);
        }
        if content.pane {
            cuboid(&mut r, &device, PANE.0, PANE.1, true);
        }
        if content.lightmapped {
            let id = lighting.add_lightmap(b.lightmap.clone(), &[]).unwrap();
            let mut receiver = LightmapReceiver::new(floor, id, 0);
            if let Some(lods) = content.lods {
                receiver = receiver.with_lods(lods);
            }
            lighting.set_receiver(1, receiver);
            lighting.set_receiver(2, LightmapReceiver::caster(roof, id));
        }
        if content.probes {
            lighting.set_baked_probes(b.probes.clone(), &[]).unwrap();
        }
        let view = if content.pane {
            View::perspective(ViewId(0), at([3.0, 2.2, 6.5]), 0.9, SIZE, SIZE)
                .looking_at(at([3.0, 1.0, 3.0]))
        } else if content.lods.is_some() {
            View::perspective(ViewId(0), at([3.0, 2.0, -2.5]), 1.1, SIZE, SIZE)
                .looking_at(at([3.0, 0.0, 3.0]))
        } else {
            View::perspective(ViewId(0), at([7.0, 1.4, -0.5]), 1.1, SIZE, SIZE)
                .looking_at(at([3.9, 0.9, 3.95]))
        };
        Some(Self { r, lighting, view })
    }

    fn render(&mut self) -> LightingStats {
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&self.view),
                    time: 0.0,
                })
                .unwrap();
        }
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

    /// The ray through the centre of pixel `(x, y)`: the eye and a unit direction.
    fn ray(&self, x: u32, y: u32) -> ([f32; 3], [f32; 3]) {
        let p = self.view.projection_matrix();
        let ndc_x = (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
        let ndc_y = 1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0;
        let d = self
            .view
            .rotation
            .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0))
            .normalize_or_zero();
        let e = self.view.position.relative_to(WorldPos::ORIGIN);
        ([e.x, e.y, e.z], [d.x, d.y, d.z])
    }

    /// The sun's visibility per pixel (the resolve's debug view).
    fn sun_visibility(&mut self) -> Vec<f32> {
        self.lighting.set_debug(LightingDebug::SunShadow);
        self.render();
        let v = self.floats(LIT_HDR).iter().map(|c| c[0]).collect();
        self.lighting.set_debug(LightingDebug::None);
        v
    }
}

fn inside(p: [f32; 3], b: ([f32; 3], [f32; 3]), margin: f32) -> bool {
    (0..3).all(|k| p[k] > b.0[k] - margin && p[k] < b.1[k] + margin)
}

/// Whether the ray from `p` toward the sun crosses the box `lo..hi`.
fn shadowed_by(p: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> bool {
    let d = to_sun();
    let (mut near, mut far) = (0.0f32, 100.0f32);
    for k in 0..3 {
        let (a, b) = ((lo[k] - p[k]) / d[k], (hi[k] - p[k]) / d[k]);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    near < far
}

/// Whether the roof shadows `p` with its edges moved out (`grow` > 0) or in by `grow` metres.
fn under_roof(p: [f32; 3], grow: f32) -> bool {
    let lo = [ROOF_LO[0] - grow, ROOF_LO[1], ROOF_LO[2] - grow];
    let hi = [ROOF_HI[0] + grow, ROOF_HI[1], ROOF_HI[2] + grow];
    shadowed_by(p, lo, hi)
}

/// The gate: a dynamic, character-sized box under the baked roof is shadowed under `baked` as
/// under `cascaded`, away from the shadow's edge by more than the probes' spacing; without the
/// probes' channels it stands in the sun, which is the gap LGT-21 left.
#[test]
fn a_box_under_a_baked_roof_is_shadowed_as_under_cascades() {
    let b = bake();
    let Some(mut cascaded) = Rig::new(&b, ShadowMethod::Cascaded, BOXES) else {
        eprintln!("no adapter; skipped");
        return;
    };
    let cascaded_stats = cascaded.render();
    assert_eq!(cascaded_stats.probe_shadow_lights, 0);
    let depth = cascaded.floats(LINEAR_DEPTH);
    let want = cascaded.sun_visibility();
    let mut baked = Rig::new(&b, ShadowMethod::Baked, BOXES).unwrap();
    let stats = baked.render();
    assert!(stats.shadow_baked_out >= 1, "{stats:?}");
    assert_eq!(stats.probe_shadow_lights, 1, "{stats:?}");
    let got = baked.sun_visibility();
    let mut gap = Rig::new(
        &b,
        ShadowMethod::Baked,
        Content {
            probes: false,
            ..BOXES
        },
    )
    .unwrap();
    gap.render();
    let without = gap.sun_visibility();

    let (mut under, mut open) = (Vec::new(), Vec::new());
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            let Some(p) = cascaded.world(&depth, x, y) else {
                continue;
            };
            // Away from the roof's shadow edge by more than the probes' spacing.
            let deep = under_roof(p, -SPACING) && under_roof(p, SPACING);
            let clear = !under_roof(p, SPACING);
            if inside(p, UNDER, 0.02) && deep {
                under.push(i);
            } else if inside(p, OPEN, 0.02) && clear {
                open.push(i);
            }
        }
    }
    eprintln!(
        "{} box pixels under the roof, {} in the open",
        under.len(),
        open.len()
    );
    assert!(under.len() > 100 && open.len() > 50);
    let mean = |pixels: &[usize], img: &[f32]| {
        pixels.iter().map(|i| img[*i]).sum::<f32>() / pixels.len() as f32
    };
    let mean_diff = |pixels: &[usize]| {
        pixels
            .iter()
            .map(|i| (got[*i] - want[*i]).abs())
            .sum::<f32>()
            / pixels.len() as f32
    };
    let (u_want, u_got, u_without) = (
        mean(&under, &want),
        mean(&under, &got),
        mean(&under, &without),
    );
    eprintln!(
        "under the roof: cascaded {u_want}, baked {u_got}, baked without probes {u_without}; \
         open: cascaded {}, baked {}",
        mean(&open, &want),
        mean(&open, &got)
    );
    // The box under the roof is dark under cascades, and was sunlit on its lit faces without
    // the probes (the gap).
    assert!(u_want < 0.05, "cascaded under the roof: {u_want}");
    assert!(
        u_without > u_want + 0.2,
        "the gap: {u_without} against {u_want}"
    );
    // Under `baked` with the probes, as under the cascades, on both boxes.
    assert!(
        mean_diff(&under) < 0.03,
        "under the roof: {}",
        mean_diff(&under)
    );
    assert!(mean_diff(&open) < 0.03, "in the open: {}", mean_diff(&open));
}

/// A translucent pane under the roof takes the roof's shadow under `baked` from the probes,
/// through the forward-lighting contract, as it does from the cascades.
#[test]
fn translucent_surfaces_take_the_probes_sun_shadow() {
    let b = bake();
    let content = Content {
        boxes: false,
        pane: true,
        ..BOXES
    };
    let Some(mut cascaded) = Rig::new(&b, ShadowMethod::Cascaded, content) else {
        return;
    };
    cascaded.render();
    let want = cascaded.floats(LIT_HDR);
    let mut baked = Rig::new(&b, ShadowMethod::Baked, content).unwrap();
    baked.render();
    let published = baked
        .lighting
        .forward_view_light(ViewId(0))
        .expect("published");
    assert!(published.probe_sun_shadow);
    let got = baked.floats(LIT_HDR);
    let mut gap = Rig::new(
        &b,
        ShadowMethod::Baked,
        Content {
            probes: false,
            ..content
        },
    )
    .unwrap();
    gap.render();
    assert!(
        !gap.lighting
            .forward_view_light(ViewId(0))
            .unwrap()
            .probe_sun_shadow
    );
    let without = gap.floats(LIT_HDR);

    // Pixels whose ray meets the pane's top inside its inner part.
    let mut pane = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (e, d) = cascaded.ray(x, y);
            if d[1] >= 0.0 {
                continue;
            }
            let t = (PANE.1[1] - e[1]) / d[1];
            let p = [e[0] + d[0] * t, PANE.1[1], e[2] + d[2] * t];
            if (p[0] - 3.0).abs() < 0.5 && (p[2] - 3.0).abs() < 0.5 {
                pane.push((y * SIZE + x) as usize);
            }
        }
    }
    let lum = |img: &[[f32; 4]]| {
        pane.iter()
            .map(|i| 0.2126 * img[*i][0] + 0.7152 * img[*i][1] + 0.0722 * img[*i][2])
            .sum::<f32>()
            / pane.len() as f32
    };
    let (l_want, l_got, l_without) = (lum(&want), lum(&got), lum(&without));
    eprintln!(
        "{} pane pixels: cascaded {l_want}, baked {l_got}, without probes {l_without}",
        pane.len()
    );
    assert!(pane.len() > 300, "{} pane pixels", pane.len());
    assert!(
        l_without > 1.5 * l_want,
        "the gap: {l_without} against {l_want}"
    );
    assert!(
        (l_got - l_want).abs() <= 0.01 * l_want,
        "baked {l_got} against cascaded {l_want}"
    );
}

/// A receiver drawn at a coarser LOD keeps its lightmap: the pass draws each LOD the receiver
/// says holds the layout and keeps the pixels the G-buffer holds at that slot and LOD. With
/// `with_lods(1)` the coarse LOD's pixels take the probes instead.
#[test]
fn coarser_lods_keep_their_lightmap() {
    let b = bake();
    let content = Content {
        boxes: false,
        lods: Some(u32::MAX),
        ..BOXES
    };
    let Some(mut every) = Rig::new(&b, ShadowMethod::Baked, content) else {
        return;
    };
    every.render();
    let depth = every.floats(LINEAR_DEPTH);
    let texels = every.texels();
    let mut first = Rig::new(
        &b,
        ShadowMethod::Baked,
        Content {
            lods: Some(1),
            ..content
        },
    )
    .unwrap();
    first.render();
    let first_texels = first.texels();
    let (mut floor, mut lit, mut lit_first) = (0, 0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let i = (y * SIZE + x) as usize;
            let Some(p) = every.world(&depth, x, y) else {
                continue;
            };
            if p[1].abs() > 0.02
                || !(0.2..FLOOR_M - 0.2).contains(&p[0])
                || !(0.2..FLOOR_M - 0.2).contains(&p[2])
            {
                continue;
            }
            floor += 1;
            lit += usize::from(texels[i].lightmap == Some(0));
            lit_first += usize::from(first_texels[i].lightmap.is_some());
        }
    }
    eprintln!("{floor} floor pixels: {lit} lightmapped at every LOD, {lit_first} at LOD 0 only");
    assert!(floor > 2000, "{floor} floor pixels");
    assert_eq!(lit, floor, "every coarse-LOD floor pixel has its lightmap");
    assert_eq!(
        lit_first, 0,
        "the cull drew LOD 1, which with_lods(1) leaves to the probes"
    );
}

/// With baked probes and no receiver, no light's maps leave a caster out, so the probes'
/// channels shadow nothing and the shadow method changes nothing.
#[test]
fn baked_probes_change_nothing_without_receivers() {
    let b = bake();
    let content = Content {
        lightmapped: false,
        ..BOXES
    };
    let mut images = Vec::new();
    for method in [ShadowMethod::Cascaded, ShadowMethod::Baked] {
        let Some(mut rig) = Rig::new(&b, method, content) else {
            return;
        };
        let stats = rig.render();
        assert_eq!((stats.shadow_baked_out, stats.probe_shadow_lights), (0, 0));
        images.push(rig.floats(LIT_HDR));
    }
    assert!(
        images[0] == images[1],
        "r.shadow.method changed a frame without receivers"
    );
}

/// The lighting volume (LGT-16) gives its cells the probes' sun shadow under `baked` as the
/// cascades give it under `cascaded`, so forward passes that read the volume keep the roof's
/// shadow: cells farther than the probe spacing and the cell's own size from the shadow's edge.
#[test]
fn the_lighting_volume_takes_the_probes_sun_shadow() {
    let b = bake();
    let content = Content {
        boxes: false,
        pane: true,
        ..BOXES
    };
    let mut volumes = Vec::new();
    for method in [ShadowMethod::Cascaded, ShadowMethod::Baked] {
        let Some(mut rig) = Rig::new(&b, method, content) else {
            return;
        };
        rig.lighting.set_settings(LightingSettings {
            volume: true,
            ..settings(method)
        });
        // Small tiles, so the volume's cells resolve the roof's shadow at this image size.
        rig.lighting.set_cluster_config(ClusterConfig {
            tile_px: 16,
            slices: 64,
            far_m: 20.0,
            ..ClusterConfig::default()
        });
        rig.render();
        let data = rig
            .lighting
            .read_volume(rig.r.device(), rig.view.id)
            .expect("volume");
        let cv = ClusterView::new(&rig.view, rig.r.scene().origin());
        let config = rig.lighting.cluster_config();
        let inv = cv.view.inverse().expect("view inverse");
        let [dx, dy, dz] = data.grid.dims;
        let mut cells = Vec::new();
        for z in 0..dz {
            for y in 0..dy {
                for x in 0..dx {
                    let (c, r) = data.grid.cell_centre(&cv, &config, x, y, z);
                    let p = inv.transform_point(c);
                    cells.push(([p.x, p.y, p.z], r, data.cell(x, y, z)[0][3]));
                }
            }
        }
        volumes.push(cells);
    }
    let (mut under, mut open, mut worst, mut dark) = (0, 0, 0.0f32, 0.0f32);
    for (a, b) in volumes[0].iter().zip(&volumes[1]) {
        let (p, r, want) = *a;
        let inside = (0..3).all(|k| (0.5..5.5).contains(&p[k])) && p[1] < 2.2;
        if !inside {
            continue;
        }
        let margin = SPACING + r;
        if under_roof(p, -margin) && under_roof(p, margin) {
            under += 1;
            dark += want;
        } else if !under_roof(p, margin) {
            open += 1;
        } else {
            continue;
        }
        worst = worst.max((b.2 - want).abs());
    }
    eprintln!("{under} cells under the roof, {open} in the open; worst difference {worst}");
    assert!(under > 20 && open > 20, "{under} under, {open} open");
    assert!(worst < 0.05, "the volume's sun share differs by {worst}");
    // The cells under the roof are in its shadow (so `baked` matched a shadow, not open sun).
    let mean_dark = dark / under.max(1) as f32;
    assert!(mean_dark < 0.05, "cascaded under the roof: {mean_dark}");
}
