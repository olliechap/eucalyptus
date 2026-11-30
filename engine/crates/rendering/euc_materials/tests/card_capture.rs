//! Card capture through the material graph on the GPU (LGT-43), on whatever adapter is present
//! (lavapipe in CI): lighting's surface cache asks the material runtime for the card-capture
//! variant of the materials its meshes name and captures their cards with it. Each test returns
//! early without an adapter.

use std::collections::BTreeMap;
use std::time::Duration;

use euc_lighting::surface_cache::{
    capture_cards_flat, downsample_capture, CardMaterial, GiInstance, GiMeshDesc, GiMeshGpu,
    GiMeshId,
};
use euc_lighting::{
    AoMethod, CardAttributes, CardAxis, GiMethod, LightDesc, LightingFeature, LightingHandle,
    LightingSettings, MeshCard, MeshCards, MeshSdf, ResidentCard, SkyLight,
};
use euc_materials::material::{
    BASE_COLOR_FACTOR, BASE_COLOR_MAP, EMISSIVE_FACTOR, METALLIC_FACTOR, ROUGHNESS_FACTOR,
    STANDARD_MASKED, STANDARD_OPAQUE,
};
use euc_materials::{
    standard_material, InstanceStatus, MaterialDomain, MaterialFeature, MaterialInstance,
    MaterialRuntime, MaterialSettings, ParameterValue, SharedRuntime, TextureRef,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, MaterialId, MeshData, MeshHandle, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const WAIT: Duration = Duration::from_secs(120);

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A box of half extents `h` as the renderer draws it: 24 vertices, face normals, UVs 0..1 a
/// face.
fn box_mesh(h: [f32; 3]) -> MeshData {
    let mut mesh = MeshData::cube(1.0);
    for p in &mut mesh.positions {
        *p = [p[0] * h[0], p[1] * h[1], p[2] * h[2]];
    }
    mesh
}

fn box_distance(h: [f32; 3], p: [f32; 3]) -> f32 {
    let q = [0, 1, 2].map(|k| p[k].abs() - h[k]);
    let outside = q.map(|v| v.max(0.0));
    (outside[0] * outside[0] + outside[1] * outside[1] + outside[2] * outside[2]).sqrt()
        + q[0].max(q[1]).max(q[2]).min(0.0)
}

/// A box's distance field as LGT-08's step stores one (as lighting's own tests make it).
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
                            samples.push(
                                ((d / (band * voxel)).clamp(-1.0, 1.0) * 127.0).round() as i8,
                            );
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

/// A box's six cards, as LGT-29's step places them, at 16 texels a metre.
fn box_cards(h: [f32; 3]) -> MeshCards {
    let res = |side: f32| {
        let n = (side * 16.0).ceil().clamp(4.0, 128.0) as u32;
        n.next_power_of_two().trailing_zeros() as u8
    };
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
                resolution_log2: [res(2.0 * h[ua]), res(2.0 * h[va])],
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

fn voxel(h: [f32; 3]) -> f32 {
    (1.0f32 / 8.0).max(2.0 * h[0].max(h[1]).max(h[2]) / 64.0)
}

/// A flat standard material's outputs.
fn flat(base: [f32; 3], roughness: f32, metallic: f32, emissive: [f32; 3]) -> CardMaterial {
    CardMaterial {
        base_color: base,
        roughness,
        metallic,
        emissive,
    }
}

const BLACK: CardMaterial = CardMaterial {
    base_color: [0.0; 3],
    roughness: 1.0,
    metallic: 0.0,
    emissive: [0.0; 3],
};

struct Scene {
    device: Device,
    r: Renderer,
    runtime: SharedRuntime,
    lighting: LightingHandle,
    view: View,
}

impl Scene {
    /// SDF GI on at the High preset, under a sun travelling down and towards −Z and a dim sky.
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(
            &device,
            MaterialSettings {
                param_buffer_mb: 16,
                uber_fallback: false,
                ..MaterialSettings::default()
            },
        )
        .expect("runtime")
        .shared();
        {
            let mut rt = runtime.lock().unwrap();
            rt.add_material(standard_material(MaterialDomain::Surface))
                .unwrap();
            rt.add_material(standard_material(MaterialDomain::Masked))
                .unwrap();
        }
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("materials");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        lighting.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Sdf,
            surface_cache_lod_bias: 0,
            ..LightingSettings::default()
        });
        let e = 50f32.to_radians();
        lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(0.0, -e.sin(), -e.cos()), 20_000.0),
        );
        lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [50.0; 3],
            lower_hemisphere_color: [5.0; 3],
        });
        let view = View::perspective(ViewId(0), at(0.0, 3.0, 6.0), 1.0, 32, 32)
            .looking_at(at(0.0, 0.0, 0.0));
        Some(Self {
            device,
            r,
            runtime,
            lighting,
            view,
        })
    }

    /// A standard instance under `name` with these overrides.
    fn material(
        &mut self,
        name: &str,
        parent: &str,
        values: &[(&str, ParameterValue)],
    ) -> MaterialId {
        let mut instance = MaterialInstance::new(name, parent);
        for (k, v) in values {
            instance = instance.with(*k, v.clone());
        }
        self.runtime
            .lock()
            .unwrap()
            .add_instance(self.r.scene_mut(), instance)
            .unwrap()
    }

    fn upload(&mut self, mesh: &MeshData) -> MeshHandle {
        self.r
            .scene_mut()
            .meshes_mut()
            .upload(&self.device, mesh)
            .expect("mesh")
    }

    /// Registers a box of half extents `h` as a GI mesh whose parts (index ranges) are shaded
    /// by `parts`, with `cpu` as its CPU captures' materials, and places it at each of
    /// `positions` under keys from `key`.
    fn gi_box(
        &mut self,
        h: [f32; 3],
        gpu: Option<&[(std::ops::Range<u32>, MaterialId)]>,
        cpu: &[(std::ops::Range<u32>, CardMaterial)],
        key: u64,
        positions: &[WorldPos],
    ) -> GiMeshId {
        let mesh = box_mesh(h);
        let cards = box_cards(h);
        let captures =
            capture_cards_flat(&mesh.positions, &mesh.indices, cpu, &cards).expect("capture");
        let gpu = gpu.map(|parts| GiMeshGpu {
            mesh: self.upload(&mesh),
            parts: parts.to_vec(),
        });
        let id = self
            .lighting
            .add_gi_mesh(GiMeshDesc {
                cards,
                sdf: box_sdf(h, voxel(h)),
                captures,
                gpu,
            })
            .expect("gi mesh");
        for (i, p) in positions.iter().enumerate() {
            self.lighting
                .set_gi_instance(
                    key + i as u64,
                    GiInstance {
                        mesh: id,
                        position: *p,
                        rotation: Quat::IDENTITY,
                        scale: 1.0,
                    },
                )
                .expect("instance");
        }
        id
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&self.view),
                    time: 0.0,
                })
                .expect("frame");
            self.runtime.lock().unwrap().wait_idle(WAIT);
        }
        self.device.wait_idle().expect("idle");
    }

    fn attributes(&self) -> CardAttributes {
        self.lighting
            .read_surface_cache_attributes(&self.device)
            .expect("attributes")
    }

    fn cards(&self) -> Vec<ResidentCard> {
        self.lighting.surface_cache_cards()
    }
}

/// Compares every resident card of instances `keys` against the flat twin's capture at the
/// card's level, as the atlas stores it; returns the texels compared.
fn compare_with_twin(
    scene: &Scene,
    h: [f32; 3],
    parts: &[(std::ops::Range<u32>, CardMaterial)],
    keys: std::ops::Range<u64>,
) -> usize {
    let mesh = box_mesh(h);
    let cards = box_cards(h);
    let twin = capture_cards_flat(&mesh.positions, &mesh.indices, parts, &cards).unwrap();
    let a = scene.attributes();
    let mut compared = 0;
    for card in scene.cards().iter().filter(|c| keys.contains(&c.instance)) {
        let i = cards
            .cards
            .iter()
            .position(|c| c.axis == card.axis)
            .unwrap();
        let want = downsample_capture(&twin[i], card.level);
        assert_eq!(want.size, card.size, "{card:?}");
        for y in 0..card.size[1] {
            for x in 0..card.size[0] {
                let t = want.texels[(y * card.size[0] + x) as usize];
                let at = ((card.at[1] + y) * a.size[0] + card.at[0] + x) as usize;
                let (albedo, nd, em) = (a.albedo[at], a.normal_depth[at], a.emissive[at]);
                let place = format!("{:?} level {} texel ({x}, {y})", card.axis, card.level);
                assert_eq!(albedo[3] == 255, t.valid, "validity at {place}: {albedo:?}");
                compared += 1;
                if !t.valid {
                    continue;
                }
                for k in 0..3 {
                    let want = (t.albedo[k].clamp(0.0, 1.0) * 255.0).round();
                    assert!(
                        (f32::from(albedo[k]) - want).abs() <= 2.0,
                        "albedo at {place}: {albedo:?} against {:?}",
                        t.albedo
                    );
                    // The standard material reads its flat normal map, whose 8-bit texel 128
                    // is 0.0039 off 0.5: its normals tilt by that much, as in the G-buffer.
                    assert!(
                        (nd[k] - t.normal[k]).abs() <= 0.01,
                        "normal at {place}: {nd:?} against {:?}",
                        t.normal
                    );
                    assert!(
                        (em[k] - t.emissive[k]).abs() <= 1e-3 * (1.0 + t.emissive[k]),
                        "emissive at {place}: {em:?} against {:?}",
                        t.emissive
                    );
                }
                assert!(
                    (nd[3] - t.depth).abs() <= 1e-3,
                    "depth at {place}: {} against {}",
                    nd[3],
                    t.depth
                );
            }
        }
    }
    compared
}

#[test]
fn the_gpu_capture_matches_the_cook_on_untextured_meshes() {
    let Some(mut s) = Scene::new() else {
        return;
    };
    let red = s.material(
        "red",
        STANDARD_OPAQUE,
        &[
            (
                BASE_COLOR_FACTOR,
                ParameterValue::Vec4([0.8, 0.3, 0.2, 1.0]),
            ),
            (ROUGHNESS_FACTOR, ParameterValue::Float(0.6)),
            (EMISSIVE_FACTOR, ParameterValue::Vec3([0.0, 2.0, 4.0])),
        ],
    );
    let metal = s.material(
        "metal",
        STANDARD_OPAQUE,
        &[
            (
                BASE_COLOR_FACTOR,
                ParameterValue::Vec4([0.9, 0.7, 0.3, 1.0]),
            ),
            (ROUGHNESS_FACTOR, ParameterValue::Float(0.3)),
            (METALLIC_FACTOR, ParameterValue::Float(1.0)),
        ],
    );
    // Two parts: the +X and −X faces metal, the rest red. Instances at 0, 20 and 40 m take
    // levels 0, 1 and 2 (16 m a level).
    let h = [1.0, 0.5, 0.75];
    let gpu = [(0..12, metal), (12..36, red)];
    let twin = [
        (0..12, flat([0.9, 0.7, 0.3], 0.3, 1.0, [0.0; 3])),
        (12..36, flat([0.8, 0.3, 0.2], 0.6, 0.0, [0.0, 2.0, 4.0])),
    ];
    // The CPU captures are black: a texel that matches the twin was captured on the GPU.
    s.gi_box(
        h,
        Some(&gpu),
        &[(0..36, BLACK)],
        10,
        &[at(0.0, 0.0, 0.0), at(20.0, 0.0, 0.0), at(0.0, 0.0, -40.0)],
    );
    s.frames(6);
    let stats = s.lighting.surface_cache_capture_stats();
    assert_eq!(stats.pending, 0, "{stats:?}");
    assert_eq!(stats.gpu_captures, 18, "{stats:?}");
    let levels: Vec<u32> = s.cards().iter().map(|c| c.level).collect();
    for l in [0, 1, 2] {
        assert!(levels.contains(&l), "levels {levels:?}");
    }
    let compared = compare_with_twin(&s, h, &twin, 10..13);
    assert!(compared > 1000, "{compared}");
    for name in ["red", "metal"] {
        assert_eq!(
            s.runtime.lock().unwrap().card_capture_status(name),
            Some(InstanceStatus::Ready)
        );
    }
    assert_eq!(s.device.take_validation_errors(), Vec::new());
}

#[test]
fn changing_a_parameter_recaptures_the_card() {
    let Some(mut s) = Scene::new() else {
        return;
    };
    let m = s.material(
        "paint",
        STANDARD_OPAQUE,
        &[(
            BASE_COLOR_FACTOR,
            ParameterValue::Vec4([0.2, 0.4, 0.8, 1.0]),
        )],
    );
    let h = [0.5, 0.5, 0.5];
    s.gi_box(
        h,
        Some(&[(0..36, m)]),
        &[(0..36, BLACK)],
        1,
        &[at(0.0, 0.0, 0.0)],
    );
    s.frames(5);
    let paint = |c: [f32; 3]| [(0..36, flat(c, 0.5, 0.0, [0.0; 3]))];
    compare_with_twin(&s, h, &paint([0.2, 0.4, 0.8]), 1..2);
    let before = s.lighting.surface_cache_capture_stats().gpu_captures;
    s.runtime
        .lock()
        .unwrap()
        .set_parameter(
            "paint",
            BASE_COLOR_FACTOR,
            ParameterValue::Vec4([0.9, 0.9, 0.1, 1.0]),
        )
        .unwrap();
    s.frames(4);
    let after = s.lighting.surface_cache_capture_stats().gpu_captures;
    assert_eq!(after - before, 6, "every card captured again, once");
    compare_with_twin(&s, h, &paint([0.9, 0.9, 0.1]), 1..2);
    // A steady frame captures nothing.
    s.frames(2);
    assert_eq!(s.lighting.surface_cache_capture_stats().gpu_captures, after);
    assert_eq!(s.device.take_validation_errors(), Vec::new());
}

#[test]
fn a_masked_material_captures_its_holes() {
    let Some(mut s) = Scene::new() else {
        return;
    };
    // Alpha 0.3 under the cutoff 0.5 everywhere: every texel is cut out.
    let cut = s.material(
        "cut",
        STANDARD_MASKED,
        &[(
            BASE_COLOR_FACTOR,
            ParameterValue::Vec4([0.8, 0.8, 0.8, 0.3]),
        )],
    );
    let solid = s.material(
        "solid",
        STANDARD_MASKED,
        &[(
            BASE_COLOR_FACTOR,
            ParameterValue::Vec4([0.8, 0.8, 0.8, 0.9]),
        )],
    );
    let h = [0.5, 0.5, 0.5];
    let grey = flat([0.8, 0.8, 0.8], 0.5, 0.0, [0.0; 3]);
    s.gi_box(
        h,
        Some(&[(0..36, cut)]),
        &[(0..36, grey)],
        1,
        &[at(-1.5, 0.0, 0.0)],
    );
    s.gi_box(
        h,
        Some(&[(0..36, solid)]),
        &[(0..36, BLACK)],
        2,
        &[at(1.5, 0.0, 0.0)],
    );
    s.frames(5);
    let a = s.attributes();
    let valid = |key: u64| {
        s.cards()
            .iter()
            .filter(|c| c.instance == key)
            .flat_map(|c| {
                (0..c.size[1]).flat_map(move |y| {
                    (0..c.size[0]).map(move |x| ((c.at[1] + y) * a.size[0] + c.at[0] + x) as usize)
                })
            })
            .filter(|&i| a.albedo[i][3] == 255)
            .count()
    };
    assert_eq!(valid(1), 0, "the cut-out box leaves no valid texel");
    compare_with_twin(&s, h, &[(0..36, grey)], 2..3);
    assert_eq!(s.device.take_validation_errors(), Vec::new());
}

#[test]
fn only_requested_materials_compile_a_capture() {
    let Some(mut s) = Scene::new() else {
        return;
    };
    let used = s.material("used", STANDARD_OPAQUE, &[]);
    s.material("unused", STANDARD_OPAQUE, &[]);
    let h = [0.5, 0.5, 0.5];
    let grey = flat([0.8, 0.8, 0.8], 0.5, 0.0, [0.0; 3]);
    // A mesh without a GPU source asks for nothing.
    s.gi_box(h, None, &[(0..36, grey)], 1, &[at(-2.0, 0.0, 0.0)]);
    s.frames(3);
    {
        let rt = s.runtime.lock().unwrap();
        assert_eq!(
            rt.card_capture_status("used"),
            Some(InstanceStatus::Pending)
        );
        assert!(rt
            .card_capture_wgsl(STANDARD_OPAQUE, &BTreeMap::new())
            .is_none());
        assert!(rt.frame_card_captures().is_empty());
    }
    s.gi_box(
        h,
        Some(&[(0..36, used)]),
        &[(0..36, BLACK)],
        2,
        &[at(2.0, 0.0, 0.0)],
    );
    s.frames(3);
    let rt = s.runtime.lock().unwrap();
    assert_eq!(rt.card_capture_status("used"), Some(InstanceStatus::Ready));
    let draws = rt.frame_card_captures();
    assert_eq!(draws.len(), 1);
    assert_eq!(draws[0].material, used);
    let wgsl = rt
        .card_capture_wgsl(STANDARD_OPAQUE, &BTreeMap::new())
        .expect("compiled");
    assert!(wgsl.contains("fn fs_material_card"));
    // The raster module is the one it was.
    assert!(!rt
        .wgsl(STANDARD_OPAQUE, &BTreeMap::new())
        .unwrap()
        .contains("fs_material_card"));
}

/// The floor's +Y card radiance, averaged over the floor's texels in front of the wall's left
/// half (x < −0.25) and its right half (x > 0.25), within `reach` metres of the wall.
fn floor_bounce(
    s: &Scene,
    floor_key: u64,
    floor_h: [f32; 3],
    wall_z: f32,
    reach: f32,
) -> ([f32; 3], [f32; 3]) {
    let radiance = s.lighting.read_surface_cache(&s.device).expect("radiance");
    let size = s.attributes().size;
    let card = s
        .cards()
        .into_iter()
        .find(|c| c.instance == floor_key && c.axis == CardAxis::PosY)
        .expect("floor card");
    // +Y's uv axes are z then x.
    let (mut left, mut right, mut nl, mut nr) = ([0.0f32; 3], [0.0f32; 3], 0.0f32, 0.0f32);
    for j in 0..card.size[1] {
        for i in 0..card.size[0] {
            let z = -floor_h[2] + (i as f32 + 0.5) / card.size[0] as f32 * 2.0 * floor_h[2];
            let x = -floor_h[0] + (j as f32 + 0.5) / card.size[1] as f32 * 2.0 * floor_h[0];
            if z < wall_z || z > wall_z + reach {
                continue;
            }
            let r = radiance[((card.at[1] + j) * size[0] + card.at[0] + i) as usize];
            if x < -0.25 {
                (0..3).for_each(|k| left[k] += r[k]);
                nl += 1.0;
            } else if x > 0.25 {
                (0..3).for_each(|k| right[k] += r[k]);
                nr += 1.0;
            }
        }
    }
    assert!(nl > 0.0 && nr > 0.0);
    (left.map(|v| v / nl), right.map(|v| v / nr))
}

/// How much redder the floor is in front of the wall's left half than in front of its right:
/// `(R/G left) / (R/G right)`.
fn contrast(s: &Scene, floor_h: [f32; 3], wall_z: f32) -> f32 {
    let (l, r) = floor_bounce(s, 1, floor_h, wall_z, 1.0);
    (l[0] / l[1]) / (r[0] / r[1])
}

/// The textured gate scene (LGT-43): a sunlit grey floor beside a wall whose base colour map is
/// red on its left half and green on its right. Captured through its material, the floor in front
/// of each half bounces that half's colour, as it does beside the same wall built as a red box
/// and a green box with flat colours (the twin); the per-triangle capture of the wall's one
/// colour (the map's mean, which is all a per-triangle capture can hold) bounces the same
/// yellow in front of both.
#[test]
fn a_textured_wall_bounces_its_own_colours() {
    let floor_h = [3.0, 0.1, 3.0];
    let wall_h = [2.0, 1.0, 0.1];
    let wall_z = -1.0f32;
    let grey = flat([0.5, 0.5, 0.5], 1.0, 0.0, [0.0; 3]);
    let (red, green) = ([0.8, 0.05, 0.05], [0.05, 0.8, 0.05]);
    let yellow = [0.425, 0.425, 0.05];
    let wall_at = at(0.0, 1.0, (wall_z - wall_h[2]) as f64);
    let floor_at = at(0.0, -0.1, 0.0);
    let run = |wall: &dyn Fn(&mut Scene)| -> Option<f32> {
        let mut s = Scene::new()?;
        s.gi_box(floor_h, None, &[(0..36, grey)], 1, &[floor_at]);
        wall(&mut s);
        s.frames(40);
        Some(contrast(&s, floor_h, wall_z))
    };
    // Captured through the material: a 64 × 1 map, red then green (sRGB bytes of the linear
    // colours above), on the wall's faces; its +Z face's U runs along +X.
    let Some(gpu) = run(&|s: &mut Scene| {
        let srgb = |c: f32| {
            let e = if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            (e * 255.0).round() as u8
        };
        let mut texels = Vec::new();
        for x in 0..64 {
            let c = if x < 32 { red } else { green };
            texels.extend([srgb(c[0]), srgb(c[1]), srgb(c[2]), 255]);
        }
        let m = {
            let mut rt = s.runtime.lock().unwrap();
            rt.upload_texture("halves", 64, 1, &texels, true).unwrap();
            drop(rt);
            s.material(
                "halves",
                STANDARD_OPAQUE,
                &[
                    (BASE_COLOR_FACTOR, ParameterValue::Vec4([1.0; 4])),
                    (ROUGHNESS_FACTOR, ParameterValue::Float(1.0)),
                    (
                        BASE_COLOR_MAP,
                        ParameterValue::Texture(TextureRef::Named("halves".into())),
                    ),
                ],
            )
        };
        let mean = flat(yellow, 1.0, 0.0, [0.0; 3]);
        s.gi_box(wall_h, Some(&[(0..36, m)]), &[(0..36, mean)], 2, &[wall_at]);
    }) else {
        return;
    };
    // The twin: the wall as a red box and a green box.
    let twin = run(&|s: &mut Scene| {
        let half = [wall_h[0] * 0.5, wall_h[1], wall_h[2]];
        for (k, (c, x)) in [(red, -1.0), (green, 1.0)].into_iter().enumerate() {
            let p = at(x, 1.0, (wall_z - wall_h[2]) as f64);
            s.gi_box(
                half,
                None,
                &[(0..36, flat(c, 1.0, 0.0, [0.0; 3]))],
                2 + k as u64,
                &[p],
            );
        }
    })
    .unwrap();
    // Per-triangle: the wall's one colour.
    let per_triangle = run(&|s: &mut Scene| {
        s.gi_box(
            wall_h,
            None,
            &[(0..36, flat(yellow, 1.0, 0.0, [0.0; 3]))],
            2,
            &[wall_at],
        );
    })
    .unwrap();
    println!("floor contrast (R/G left over right): material {gpu:.3}, twin {twin:.3}, per-triangle {per_triangle:.3}");
    assert!(twin > 1.2, "the twin's halves bounce their colours: {twin}");
    assert!((per_triangle - 1.0).abs() < 0.02, "{per_triangle}");
    assert!(
        (gpu - twin).abs() / twin <= 0.05,
        "material {gpu} against twin {twin}"
    );
    assert!(
        3.0 * (gpu - twin).abs() <= (per_triangle - twin).abs(),
        "material {gpu}, twin {twin}, per-triangle {per_triangle}"
    );
}
