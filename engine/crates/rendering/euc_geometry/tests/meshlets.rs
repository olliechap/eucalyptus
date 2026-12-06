//! Meshlet culling on whatever adapter is present (lavapipe in CI): the GPU keeps the meshlets
//! its CPU twin keeps over random views, the shared test scene's visibility ids name the
//! instances the G-buffer drew, and last frame's HZB culls hidden meshlets. Each test returns
//! early when there is no adapter or it cannot draw indirect with a first instance.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use euc_geometry::{
    build_meshlets, meshlet_test, CullingFeature, MeshletBounds, MeshletReader, MeshletVerdict,
    MeshletView, Meshlets,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::test_scene::{uv_sphere, SceneRole, SharedScene};
use euc_renderer::vis::decode_vis_id;
use euc_renderer::{
    BuildContext, FrameInput, GeometryId, GraphTextureDesc, InsertionPoint, InstanceDesc,
    InstanceId, Mat4Ext, MaterialParams, MeshData, PassKind, RenderFeature, RenderGraph, Renderer,
    RendererDesc, ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind, ViewUniforms,
    FLAG_MIRRORED, GBUFFER_IDS, MATERIAL_FLAG_TWO_SIDED, VIS_IDS,
};
use euc_rhi::{Device, Texture, TextureDesc, TextureRegion, TextureUsage};

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Copies `gbuffer.ids` and `vis.ids` of the main view at `PostOpaque` and reads them back.
#[derive(Clone, Default)]
struct IdCapture(Arc<Mutex<BTreeMap<&'static str, (Texture, GraphTextureDesc)>>>);

impl IdCapture {
    const NAMES: [&'static str; 2] = [GBUFFER_IDS, VIS_IDS];

    fn read(&self, device: &Device, name: &str) -> Vec<u32> {
        let captures = self.0.lock().unwrap();
        let (texture, _) = captures[name];
        let data = device.read_texture(texture, 0, 0).expect("readback");
        data.bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect()
    }
}

impl RenderFeature for IdCapture {
    fn name(&self) -> &'static str {
        "test.id_capture"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        Self::NAMES
            .map(|name| ResourceUse::new(InsertionPoint::PostOpaque, name, UseKind::Read))
            .to_vec()
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let mut targets = Vec::new();
        let mut captures = self.0.lock().unwrap();
        for name in Self::NAMES {
            let Some(desc) = graph.texture(name).and_then(|t| graph.texture_desc(t)) else {
                continue;
            };
            let texture = match captures.get(name).copied() {
                Some((t, d)) if d == desc => t,
                _ => {
                    let t = ctx
                        .device
                        .create_texture(&TextureDesc::d2(
                            format!("test.capture.{name}"),
                            desc.width,
                            desc.height,
                            desc.format,
                            TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
                        ))
                        .unwrap();
                    captures.insert(name, (t, desc));
                    t
                }
            };
            targets.push((name, texture, desc.width, desc.height));
        }
        graph.add_pass(
            "test.id_capture",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                pass.side_effect();
                let copies: Vec<_> = targets
                    .into_iter()
                    .map(|(name, dst, w, h)| {
                        let src = pass
                            .texture(name)
                            .map(|t| pass.read_texture(t, TextureRead::Copy));
                        (src, dst, w, h)
                    })
                    .collect();
                Box::new(move |ctx| {
                    for (src, dst, w, h) in copies {
                        if let Some(src) = src.and_then(|t| ctx.texture(t)) {
                            let region = TextureRegion::full(w, h);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    }
                })
            },
        );
    }
}

struct Rig {
    r: Renderer,
    meshlets: Meshlets,
    reader: MeshletReader,
    capture: IdCapture,
}

fn rig(occlusion: bool) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    if !device.caps().indirect_first_instance {
        return None;
    }
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let meshlets = Meshlets::new();
    let mut culling = CullingFeature::new().with_meshlets(meshlets.clone());
    culling.occlusion = occlusion;
    let reader = culling.meshlet_reader().unwrap();
    r.add_feature(Box::new(culling)).unwrap();
    let capture = IdCapture::default();
    r.add_feature(Box::new(capture.clone())).unwrap();
    Some(Rig {
        r,
        meshlets,
        reader,
        capture,
    })
}

impl Rig {
    /// Uploads `mesh` in meshlet order and registers its meshlets.
    fn meshlet_geometry(&mut self, mesh: MeshData) -> (GeometryId, Vec<MeshletBounds>) {
        let (mesh, bounds) = build_meshlets(mesh);
        let geometry = self.plain_geometry(&mesh);
        self.meshlets.register(geometry, &bounds).unwrap();
        (geometry, bounds)
    }

    fn plain_geometry(&mut self, mesh: &MeshData) -> GeometryId {
        let device = self.r.device().clone();
        let meshes = self.r.scene_mut().meshes_mut();
        let id = meshes.upload(&device, mesh).unwrap();
        meshes.single(id).unwrap()
    }

    fn frame(&mut self, view: &View) {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
    }
}

/// A small deterministic generator for the views and poses.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }
}

/// The group a visible meshlet's record goes to.
fn group_of(two_sided: bool, flags: u32) -> usize {
    if two_sided {
        2
    } else {
        usize::from(flags & FLAG_MIRRORED != 0)
    }
}

#[test]
fn meshlet_cull_matches_cpu_twin() {
    let Some(mut rig) = rig(false) else {
        return;
    };
    let (sphere, bounds) = rig.meshlet_geometry(uv_sphere(0.7, 12, 24));
    let plain = rig.plain_geometry(&MeshData::cube(0.4));
    let two_sided = rig.r.scene_mut().add_material(MaterialParams::default());
    rig.r
        .scene_mut()
        .set_material_flags(two_sided, MATERIAL_FLAG_TWO_SIDED)
        .unwrap();
    let mut rng = Lcg(0x006e_0502);
    let mut instances: Vec<(InstanceId, bool)> = Vec::new();
    for i in 0..24 {
        let position = at(
            rng.range(-6.0, 6.0) as f64,
            rng.range(-2.0, 2.0) as f64,
            rng.range(-6.0, 6.0) as f64,
        );
        let mut desc = InstanceDesc::new(if i % 6 == 5 { plain } else { sphere }, position);
        desc.rotation = Quat::from_axis_angle(
            Vec3::new(rng.range(-1.0, 1.0), 1.0, rng.range(-1.0, 1.0)).normalize_or_zero(),
            rng.range(0.0, 6.0),
        );
        // Uniform, mirrored and stretched scales.
        desc.scale = match i % 4 {
            0 => Vec3::ONE,
            1 => Vec3::new(-1.2, 1.2, 1.2),
            2 => Vec3::new(1.0, 1.8, 0.6),
            _ => Vec3::new(0.7, 0.7, 0.7),
        };
        let sided = i % 5 == 3;
        if sided {
            desc.material = two_sided;
        }
        instances.push((rig.r.scene_mut().spawn(desc).unwrap(), sided));
    }

    let mut checked = [0usize; 3];
    for v in 0..12 {
        let eye = at(
            rng.range(-7.0, 7.0) as f64,
            rng.range(-3.0, 3.0) as f64,
            rng.range(-7.0, 7.0) as f64,
        );
        let target = at(
            rng.range(-3.0, 3.0) as f64,
            rng.range(-1.0, 1.0) as f64,
            rng.range(-3.0, 3.0) as f64,
        );
        let view =
            View::perspective(ViewId(0), eye, rng.range(0.6, 1.4), 96, 64).looking_at(target);
        rig.frame(&view);
        let frame = rig
            .reader
            .read(rig.r.device(), view.id)
            .expect("meshlet results");

        let scene = rig.r.scene();
        let uniforms = ViewUniforms::new(&view, scene.origin(), None, 0, 0.0, 0);
        let cpu_view = MeshletView {
            planes: uniforms.planes,
            camera: Some(view.position.relative_to(scene.origin())),
        };
        let range = scene.meshes().lod_range(sphere, 0).unwrap();
        let mut gpu: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for (g, records) in frame.groups.iter().enumerate() {
            for c in records {
                assert_eq!((c.lod, c.base_vertex), (0, range.base_vertex));
                let previous = gpu.insert((c.slot, c.first_index - range.first_index), g);
                assert!(previous.is_none(), "view {v}: meshlet written twice: {c:?}");
            }
        }
        let mut tested = 0;
        let mut cpu_counts = [0u32; 3];
        for (slot, geometry, flags) in scene.draw_items() {
            if geometry != sphere {
                continue;
            }
            let id = scene.slot_instance(slot).unwrap();
            let sided = instances.iter().any(|(i, s)| *i == id && *s);
            let rows = scene.transform(id).unwrap().to_affine_rows();
            for m in &bounds {
                tested += 1;
                let (verdict, margin) = meshlet_test(&cpu_view, &rows, sided, m);
                match verdict {
                    MeshletVerdict::Visible => cpu_counts[0] += 1,
                    MeshletVerdict::Frustum => cpu_counts[1] += 1,
                    MeshletVerdict::Cone => cpu_counts[2] += 1,
                }
                // Within a millimetre the GPU's rounding may decide the other way.
                if margin < 1e-3 {
                    continue;
                }
                let on_gpu = gpu.get(&(slot, m.first_index)).copied();
                if verdict == MeshletVerdict::Visible {
                    assert_eq!(
                        on_gpu,
                        Some(group_of(sided, flags)),
                        "view {v}: slot {slot} meshlet at {} is visible on the CPU",
                        m.first_index
                    );
                    checked[0] += 1;
                } else {
                    assert_eq!(
                        on_gpu, None,
                        "view {v}: slot {slot} meshlet at {} is {verdict:?} on the CPU",
                        m.first_index
                    );
                    checked[if verdict == MeshletVerdict::Frustum {
                        1
                    } else {
                        2
                    }] += 1;
                }
            }
        }
        assert_eq!(frame.stats.tested, tested, "view {v}: {:?}", frame.stats);
        assert_eq!(frame.stats.occlusion_culled, 0);
        assert_eq!(
            frame.stats.visible as usize,
            gpu.len(),
            "view {v}: the counters match the records"
        );
        let near = |a: u32, b: u32| a.abs_diff(b) <= 4;
        assert!(
            near(frame.stats.visible, cpu_counts[0])
                && near(frame.stats.frustum_culled, cpu_counts[1])
                && near(frame.stats.cone_culled, cpu_counts[2]),
            "view {v}: GPU {:?}, CPU {cpu_counts:?}",
            frame.stats
        );
    }
    // The simple builder's sphere meshlets are rings around it, so few are back-facing.
    assert!(
        checked[0] > 50 && checked[1] > 50 && checked[2] > 20,
        "every verdict was exercised: {checked:?}"
    );
}

#[test]
fn shared_scene_vis_ids_name_the_drawn_instances() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    let device = rig.r.device().clone();
    let shared = SharedScene::build(&device, rig.r.scene_mut()).unwrap();
    // Every role's mesh was uploaded in its own index order, which is its meshlet order.
    let mut meshlet_slots = BTreeSet::new();
    for role in SceneRole::ALL {
        let (mesh, bounds) = build_meshlets(SharedScene::mesh(role));
        assert_eq!(mesh.indices, SharedScene::mesh(role).indices);
        let id = shared.instance(role);
        let scene = rig.r.scene();
        let (slot, geometry, _) = scene
            .draw_items()
            .find(|(slot, _, _)| scene.slot_instance(*slot) == Some(id))
            .unwrap();
        rig.meshlets.register(geometry, &bounds).unwrap();
        // The bending bar is skinned: it stays on the instance path.
        if role != SceneRole::Bender {
            meshlet_slots.insert(slot);
        }
    }
    let view = SharedScene::view(0);
    rig.frame(&view);
    let frame = rig.reader.read(&device, view.id).unwrap();
    let s = frame.stats;
    assert!(s.cone_culled > 0 && s.visible > 0, "{s:?}");
    assert_eq!(s.occlusion_culled, 0, "the first frame has no HZB");

    let ids = rig.capture.read(&device, GBUFFER_IDS);
    let vis = rig.capture.read(&device, VIS_IDS);
    let (w, h) = (view.width as usize, view.height as usize);
    assert_eq!(vis.len(), w * h);
    let slot_at = |i: usize| {
        let id = ids[i] & 0x0fff_ffff;
        (id != 0).then(|| id - 1)
    };
    let (mut matched, mut seen) = (0, BTreeSet::new());
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let slot = slot_at(i);
            // Edges between instances may round either way.
            let interior = [i - 1, i + 1, i - w, i + w]
                .iter()
                .all(|&j| slot_at(j) == slot);
            if !interior {
                continue;
            }
            let drawn = decode_vis_id(vis[i]).map(|(cluster, triangle)| {
                let record = frame
                    .cluster(cluster)
                    .expect("an id names a written record");
                assert!(triangle < record.triangles, "pixel ({x}, {y})");
                record.slot
            });
            match slot {
                Some(slot) if meshlet_slots.contains(&slot) => {
                    assert_eq!(drawn, Some(slot), "pixel ({x}, {y})");
                    matched += 1;
                    seen.insert(slot);
                }
                _ => assert_eq!(drawn, None, "pixel ({x}, {y}): {slot:?}"),
            }
        }
    }
    assert!(matched > 2000, "{matched} pixels matched");
    // Floor, crate, sphere, glow cube and fence; the sign shows its culled back.
    assert_eq!(seen.len(), 5, "{seen:?}");
}

#[test]
fn last_frames_hzb_culls_hidden_meshlets() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    let (sphere, bounds) = rig.meshlet_geometry(uv_sphere(0.5, 8, 16));
    let wall = rig.plain_geometry(&MeshData::cube(1.0));
    let hidden = rig
        .r
        .scene_mut()
        .spawn(InstanceDesc::new(sphere, at(0.0, 0.0, -8.0)))
        .unwrap();
    rig.r
        .scene_mut()
        .spawn(InstanceDesc::new(sphere, at(2.2, 0.0, -5.0)))
        .unwrap();
    rig.r
        .scene_mut()
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -4.0)))
        .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 64, 64);
    rig.frame(&view);
    let first = rig.reader.read(rig.r.device(), view.id).unwrap();
    assert_eq!(first.stats.occlusion_culled, 0);
    rig.frame(&view);
    let second = rig.reader.read(rig.r.device(), view.id).unwrap();
    let hidden_slot = {
        let scene = rig.r.scene();
        scene
            .draw_items()
            .find(|(slot, _, _)| scene.slot_instance(*slot) == Some(hidden))
            .unwrap()
            .0
    };
    let front = |f: &euc_geometry::MeshletFrame| {
        f.stats.tested - f.stats.frustum_culled - f.stats.cone_culled
    };
    assert_eq!(second.stats.tested, 2 * bounds.len() as u32);
    assert!(second.stats.occlusion_culled > 0, "{:?}", second.stats);
    assert_eq!(
        second.stats.occlusion_culled + second.stats.visible,
        front(&second)
    );
    assert!(
        second
            .groups
            .iter()
            .flatten()
            .all(|c| c.slot != hidden_slot),
        "no meshlet of the hidden sphere survives"
    );
    assert!(second.stats.visible > 0, "the side sphere still draws");
}

/// REND-46: a view no longer drawn frees the culling feature's state for it (its cull and
/// batcher parameters, stats and meshlet buffers) once the renderer says it is gone, so two
/// views then one returns the device to its one-view counts.
#[test]
fn an_undrawn_view_frees_the_culls_state() {
    let Some(mut rig) = rig(true) else {
        return;
    };
    let (sphere, _) = rig.meshlet_geometry(uv_sphere(0.5, 8, 16));
    let plain = rig.plain_geometry(&MeshData::cube(0.4));
    for (i, geometry) in [sphere, plain].into_iter().enumerate() {
        let x = i as f64 * 1.5 - 0.75;
        rig.r
            .scene_mut()
            .spawn(InstanceDesc::new(geometry, at(x, 0.0, -4.0)))
            .unwrap();
    }
    let first =
        View::perspective(ViewId(0), at(0.0, 0.0, 0.0), 1.0, 64, 64).looking_at(at(0.0, 0.0, -4.0));
    let mut second = first.clone();
    second.id = ViewId(7);
    let live = |rig: &Rig| {
        let device = rig.r.device();
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers)
    };
    let frame = |rig: &mut Rig, views: &[View]| {
        rig.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("frame");
    };
    for _ in 0..=euc_renderer::VIEW_KEEP_FRAMES + 1 {
        rig.frame(&first);
    }
    let alone = live(&rig);
    for _ in 0..3 {
        frame(&mut rig, &[first.clone(), second.clone()]);
        let both = live(&rig);
        assert!(both.1 > alone.1, "{both:?} against {alone:?}");
        assert!(rig.reader.read(rig.r.device(), ViewId(7)).is_some());
        for _ in 0..euc_renderer::VIEW_KEEP_FRAMES + 2 {
            rig.frame(&first);
        }
        assert_eq!(live(&rig), alone, "back to the one-view counts");
        assert!(rig.reader.read(rig.r.device(), ViewId(7)).is_none());
    }
    assert!(rig.reader.read(rig.r.device(), ViewId(0)).is_some());
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}
