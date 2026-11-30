//! Virtual textures in the render graph and the material system (REND-39), on lavapipe: a
//! ground plane whose material samples a virtual texture with `material.virtual_texture_sample`,
//! drawn by the `visbuffer` pipeline with a `VirtualTextureFeature` and the material feature.
//! Each test returns early when there is no adapter or it cannot run the visibility buffer.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use euc_io::IoPriority;
use euc_kernel::JobSystem;
use euc_materials::{
    Material, MaterialDomain, MaterialFeature, MaterialGraph, MaterialInstance, MaterialRuntime,
    MaterialSettings, NodeOp, ParameterDecl, ParameterValue, SharedRuntime,
};
use euc_math::{DVec3, WorldPos};
use euc_renderer::test_scene::grid_plane;
use euc_renderer::{
    DebugView, FrameInput, InstanceDesc, PipelineKind, Renderer, RendererDesc, RendererSettings,
    View, ViewId, GBUFFER_ALBEDO,
};
use euc_renderer_vt::twin::VtResidency;
use euc_renderer_vt::{
    analyse_feedback, cook_virtual_texture, unpack_feedback, Bc7Quality, FeedbackTarget,
    PageArrival, PageKey, PageSource, TestPlane, VirtualTextureFeature, VirtualTextureSystem,
    VirtualTextures, VtAddress, VtCookDesc, VtFeedbackHeader, VtGpu, VtIndex, VtPageFormat,
    VtPages, VtSettings, VtTestMaterial, VT_FEATURE,
};
use euc_rhi::{Device, Format, ShaderLibrary};

const WAIT: Duration = Duration::from_secs(120);
const WIDTH: u32 = 256;
const HEIGHT: u32 = 160;
/// Texels a side of the ground texture: 16 pages of 128 at mip 0, five mips.
const TEXELS: u32 = 2048;
/// The plane's side in metres: 128 texels a metre.
const PLANE_M: f32 = 16.0;

fn vt_settings(feedback_scale: u32) -> VtSettings {
    VtSettings {
        feedback_scale,
        atlas_size: 2048,
        page_size: 128,
        max_uploads_per_frame: 64,
        max_requests_in_flight: 256,
        ..VtSettings::default()
    }
}

/// Gradients, a checker and a hash, so every page and mip differs.
fn pattern(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let h = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) >> 7;
            let checker = if (x / 64 + y / 64) % 2 == 0 { 60 } else { 0 };
            out.push(((x * 255) / width) as u8 ^ (h as u8 & 0x0f));
            out.push(((y * 255) / height) as u8);
            out.push((checker + (h % 120)) as u8);
            out.push(255);
        }
    }
    out
}

fn cooked() -> Vec<u8> {
    cooked_as(VtPageFormat::Rgba8Srgb)
}

fn cooked_as(format: VtPageFormat) -> Vec<u8> {
    cook_virtual_texture(
        TEXELS,
        TEXELS,
        &pattern(TEXELS, TEXELS),
        &VtCookDesc {
            page_texels: 128,
            format,
            address: VtAddress::Clamp,
            bc7_quality: Bc7Quality::Fast,
        },
        &JobSystem::new(4),
    )
    .expect("the pattern cooks")
}

/// Pages from memory, each handed over the frame after it is asked for; pages finer than
/// `min_mip` never arrive (REND-45's known residency). `others` holds more textures' cooks by
/// id (REND-40's second format).
struct MemorySource {
    cooked: Vec<u8>,
    index: VtIndex,
    others: BTreeMap<u32, (Vec<u8>, VtIndex)>,
    pending: BTreeSet<PageKey>,
    min_mip: u8,
}

impl PageSource for MemorySource {
    fn request(&mut self, key: PageKey, _priority: IoPriority, _deadline_frames: u32) {
        self.pending.insert(key);
    }

    fn cancel(&mut self, key: PageKey) {
        self.pending.remove(&key);
    }

    fn poll(&mut self, out: &mut Vec<PageArrival>) {
        let (held, ready): (BTreeSet<PageKey>, BTreeSet<PageKey>) =
            std::mem::take(&mut self.pending)
                .into_iter()
                .partition(|k| k.mip < self.min_mip);
        self.pending = held;
        for key in ready {
            let (cooked, index) = self
                .others
                .get(&key.vt.0)
                .map_or((&self.cooked, &self.index), |(c, i)| (c, i));
            let (offset, len) = index
                .page_range(key.mip, key.x.into(), key.y.into())
                .expect("a page of the texture");
            out.push(PageArrival {
                key,
                bytes: Ok(cooked[offset as usize..(offset + u64::from(len)) as usize].to_vec()),
            });
        }
    }
}

/// A ground graph: the virtual texture `ground` is the base colour.
fn ground_material(texture: &str) -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Surface);
    graph.parameters = vec![ParameterDecl::virtual_texture("ground", texture)];
    let ground = graph.add(NodeOp::Parameter {
        name: "ground".into(),
    });
    let sample = graph.add(NodeOp::VirtualTextureSample);
    graph.connect(ground, "out", sample, "texture");
    graph.connect_output(sample, "rgb", "base_color");
    let rough = graph.add(NodeOp::Constant { value: vec![0.8] });
    graph.connect_output(rough, "out", "roughness");
    Material::new("vt_ground", graph)
}

struct Rig {
    r: Renderer,
    runtime: SharedRuntime,
    vt: VirtualTextures,
    capture: GBufferAlbedo,
    view: View,
    index: VtIndex,
}

impl Rig {
    /// The renderer on the `visbuffer` pipeline with the virtual texture and material
    /// features, the ground texture added as `ground.vt`, and the plane drawn with
    /// `instance_texture` (a name that may not be added).
    fn new(feedback_scale: u32, instance_texture: &str) -> Option<Self> {
        Self::with(feedback_scale, instance_texture, false)
    }

    /// [`Rig::new`], with the material pass timed by GPU timestamps when `timed`.
    fn with(feedback_scale: u32, instance_texture: &str, timed: bool) -> Option<Self> {
        Self::gated(feedback_scale, instance_texture, timed, 0)
    }

    /// [`Rig::with`], with pages finer than `min_mip` never arriving.
    fn gated(
        feedback_scale: u32,
        instance_texture: &str,
        timed: bool,
        min_mip: u8,
    ) -> Option<Self> {
        Self::built(feedback_scale, instance_texture, timed, min_mip, None)
    }

    /// [`Rig::gated`], with `second` (a cook in another page format) added as `ground.second`
    /// after `ground.vt` (REND-40).
    fn built(
        feedback_scale: u32,
        instance_texture: &str,
        timed: bool,
        min_mip: u8,
        second: Option<Vec<u8>>,
    ) -> Option<Self> {
        let device = Device::headless_for_test()?;
        if !device.caps().gpu_driven() {
            return None;
        }
        let mut r = Renderer::new(
            &device,
            RendererDesc {
                settings: RendererSettings {
                    pipeline: PipelineKind::VisBuffer,
                    ..RendererSettings::default()
                },
                ..RendererDesc::default()
            },
        )
        .expect("renderer");
        let cooked = cooked();
        let index = VtIndex::decode(&cooked).expect("the cook's index");
        let second = second.map(|c| {
            let i = VtIndex::decode(&c).expect("the second cook's index");
            (c, i)
        });
        let mut others = BTreeMap::new();
        if let Some(second) = &second {
            // `ground.vt` is id 0 and `ground.second` id 1: ids are the feature's, in order.
            others.insert(1, second.clone());
        }
        let source = MemorySource {
            cooked,
            index: index.clone(),
            others,
            pending: BTreeSet::new(),
            min_mip,
        };
        let feature = VirtualTextureFeature::new(
            vt_settings(feedback_scale),
            VtPageFormat::Rgba8Srgb,
            VtPages::Custom(Box::new(source)),
        );
        let vt = feature.handle();
        vt.add("ground.vt", &index.header).expect("added");
        if let Some((_, i)) = &second {
            vt.add("ground.second", &i.header).expect("added");
        }
        let runtime = MaterialRuntime::new(
            &device,
            MaterialSettings {
                param_buffer_mb: 4,
                uber_fallback: false,
                ..MaterialSettings::default()
            },
        )
        .expect("runtime")
        .shared();
        runtime.lock().unwrap().set_virtual_textures(vt.bindings());
        r.add_feature(Box::new(feature)).expect("vt feature");
        r.add_feature(Box::new(
            MaterialFeature::new(runtime.clone()).with_timestamps(timed),
        ))
        .expect("material feature");
        let capture = GBufferAlbedo::default();
        r.add_feature(Box::new(capture.clone())).expect("capture");
        let material = {
            let mut rt = runtime.lock().unwrap();
            rt.add_material(ground_material("ground.vt")).unwrap();
            let mut instance = MaterialInstance::new("ground", "vt_ground");
            instance.overrides.insert(
                "ground".into(),
                ParameterValue::VirtualTexture(instance_texture.into()),
            );
            rt.add_instance(r.scene_mut(), instance).unwrap()
        };
        let mesh = grid_plane(PLANE_M, 8, 1.0);
        let scene = r.scene_mut();
        let mesh = scene.meshes_mut().upload(&device, &mesh).unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
        desc.material = material;
        scene.spawn(desc).unwrap();
        let view = View::perspective(
            ViewId(0),
            WorldPos(DVec3::new(0.0, 1.5, 8.5)),
            1.0,
            WIDTH,
            HEIGHT,
        )
        .looking_at(WorldPos(DVec3::new(0.0, 0.0, 3.0)));
        Some(Self {
            r,
            runtime,
            vt,
            capture,
            view,
            index,
        })
    }

    /// One frame; its number.
    fn frame(&mut self) -> u64 {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(&self.view),
                time: 0.0,
            })
            .expect("frame")
            .frame
    }

    fn counter(&self, feature: &str, name: &str) -> u64 {
        self.r
            .feature_counters(feature)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| v)
    }

    /// Frames until the resolve draws the ground.
    fn until_resolved(&mut self) {
        for _ in 0..4 {
            self.frame();
            self.runtime.lock().unwrap().wait_idle(WAIT);
            if self.counter(MaterialFeature::NAME, "resolved") > 0 {
                return;
            }
        }
        panic!("the ground was never resolved");
    }
}

/// Copies `gbuffer.albedo` at `PostOpaque` into a texture kept across frames.
#[derive(Clone, Default)]
struct GBufferAlbedo {
    texture: std::sync::Arc<std::sync::Mutex<Option<euc_rhi::Texture>>>,
}

impl GBufferAlbedo {
    fn read(&self, device: &Device) -> Vec<[u8; 4]> {
        let texture = self.texture.lock().unwrap().expect("captured");
        device
            .read_texture(texture, 0, 0)
            .expect("readback")
            .bytes
            .as_chunks::<4>()
            .0
            .to_vec()
    }
}

impl euc_renderer::RenderFeature for GBufferAlbedo {
    fn name(&self) -> &'static str {
        "test.albedo"
    }

    fn uses(&self) -> Vec<euc_renderer::ResourceUse> {
        vec![euc_renderer::ResourceUse::new(
            euc_renderer::InsertionPoint::PostOpaque,
            GBUFFER_ALBEDO,
            euc_renderer::UseKind::Read,
        )]
    }

    fn build(
        &mut self,
        view: &View,
        graph: &mut euc_renderer::RenderGraph,
        ctx: &euc_renderer::BuildContext<'_>,
    ) {
        if view.kind != euc_renderer::ViewKind::Main {
            return;
        }
        let Some(desc) = graph
            .texture(GBUFFER_ALBEDO)
            .and_then(|t| graph.texture_desc(t))
        else {
            return;
        };
        let mut slot = self.texture.lock().unwrap();
        if slot.is_none() {
            *slot = Some(
                ctx.device
                    .create_texture(&euc_rhi::TextureDesc::d2(
                        "test.albedo",
                        desc.width,
                        desc.height,
                        desc.format,
                        euc_rhi::TextureUsage::COPY_DST | euc_rhi::TextureUsage::COPY_SRC,
                    ))
                    .unwrap(),
            );
        }
        let target = slot.expect("made above");
        let (w, h) = (desc.width, desc.height);
        graph.add_pass(
            "test.albedo",
            euc_renderer::InsertionPoint::PostOpaque,
            euc_renderer::PassKind::Copy,
            move |pass| {
                let albedo = pass
                    .texture(GBUFFER_ALBEDO)
                    .map(|t| pass.read_texture(t, euc_renderer::TextureRead::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    if let Some(albedo) = albedo.and_then(|t| ctx.texture(t)) {
                        let region = euc_rhi::TextureRegion::full(w, h);
                        ctx.encoder.copy_texture(albedo, &region, target, &region);
                    }
                })
            },
        );
    }
}

/// REND-04's feedback pass over the same plane, view and jitter: the words it writes in
/// `frame`, read back.
struct FeedbackPass {
    device: Device,
    gpu: VtGpu,
    material: VtTestMaterial,
    target: FeedbackTarget,
    id: euc_renderer_vt::VirtualTextureId,
    scale: u32,
}

impl FeedbackPass {
    fn new(device: &Device, index: &VtIndex, scale: u32) -> Self {
        // The words name the texture by its id, which depends only on the order textures are
        // added: the ground is the first, here and in the rig.
        let mut system = VirtualTextureSystem::new(vt_settings(scale), index.header.format);
        let id = system.add(&index.header).unwrap();
        let mut gpu = VtGpu::new(device, vt_settings(scale), index.header.format).unwrap();
        gpu.add(device, id, &index.header).unwrap();
        let material = VtTestMaterial::new(
            device,
            &ShaderLibrary::new(),
            gpu.bind_group_layout(),
            Format::Rgba8Unorm,
        )
        .unwrap();
        let target = FeedbackTarget::new(device, WIDTH, HEIGHT, scale).unwrap();
        Self {
            device: device.clone(),
            gpu,
            material,
            target,
            id,
            scale,
        }
    }

    fn words(&mut self, view: &View, frame: u64) -> Vec<u32> {
        let half = PLANE_M / 2.0;
        let plane = TestPlane {
            view_proj: view
                .view_proj(WorldPos::ORIGIN)
                .to_cols_array()
                .concat()
                .try_into()
                .expect("16 floats"),
            origin: [-half, 0.0, -half],
            axis_u: [PLANE_M, 0.0, 0.0],
            axis_v: [0.0, 0.0, PLANE_M],
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            feedback_jitter: self.target.clip_jitter(frame, self.scale),
        };
        self.material.set_plane(&self.device, &plane).unwrap();
        let group = self.gpu.bind_group(self.id).unwrap();
        self.device.submit_with("vt feedback pass", |encoder| {
            self.material.draw_feedback(encoder, &self.target, group);
            self.target.record_readback(encoder, frame).unwrap();
        });
        for _ in 0..1000 {
            if let Some((f, words)) = self.target.collect(&self.device).pop() {
                assert_eq!(f, frame);
                return words;
            }
            self.device.wait_idle().unwrap();
        }
        panic!("the feedback pass never landed");
    }
}

#[test]
fn the_resolve_asks_for_the_pages_the_feedback_pass_does() {
    let scale = 4;
    let Some(mut rig) = Rig::new(scale, "ground.vt") else {
        return;
    };
    rig.until_resolved();
    rig.vt.set_keep_feedback(true);
    let mut resolved = BTreeSet::new();
    for _ in 0..24 {
        let frame = rig.frame();
        if rig.counter(MaterialFeature::NAME, "resolved") > 0 {
            resolved.insert(frame);
        }
    }
    // Let the last reads land.
    for _ in 0..8 {
        rig.r.device().wait_idle().unwrap();
        rig.frame();
    }
    let kept: Vec<(u64, Vec<u32>)> = rig
        .vt
        .take_feedback()
        .into_iter()
        .filter(|(f, _)| resolved.contains(f))
        .collect();
    assert!(kept.len() >= 16, "{} resolved frames landed", kept.len());
    let device = rig.r.device().clone();
    let mut pass = FeedbackPass::new(&device, &rig.index, scale);
    let (mut cells, mut covered_both, mut same, mut near) = (0usize, 0usize, 0usize, 0usize);
    let mut coverage_differs = 0usize;
    let mut pages_resolve = BTreeSet::new();
    let mut pages_pass = BTreeSet::new();
    for (frame, words) in &kept {
        let reference = pass.words(&rig.view, *frame);
        assert_eq!(words.len(), reference.len(), "frame {frame}");
        for (a, b) in words
            .as_chunks::<2>()
            .0
            .iter()
            .zip(reference.as_chunks::<2>().0)
        {
            cells += 1;
            let (ka, kb) = (unpack_feedback(*a), unpack_feedback(*b));
            if let Some(k) = ka {
                pages_resolve.insert(k);
            }
            if let Some(k) = kb {
                pages_pass.insert(k);
            }
            match (ka, kb) {
                (Some(ka), Some(kb)) => {
                    covered_both += 1;
                    if ka == kb {
                        same += 1;
                    } else if ka.mip.abs_diff(kb.mip) <= 1
                        && ka
                            .x
                            .abs_diff(kb.x >> ka.mip.saturating_sub(kb.mip))
                            .min(kb.x.abs_diff(ka.x >> kb.mip.saturating_sub(ka.mip)))
                            <= 1
                    {
                        near += 1;
                    }
                }
                (None, None) => {}
                _ => coverage_differs += 1,
            }
        }
    }
    let same_pct = 100.0 * same as f64 / covered_both.max(1) as f64;
    let near_pct = 100.0 * (same + near) as f64 / covered_both.max(1) as f64;
    let edge_pct = 100.0 * coverage_differs as f64 / cells as f64;
    let only_resolve = pages_resolve.difference(&pages_pass).count();
    let only_pass = pages_pass.difference(&pages_resolve).count();
    println!(
        "only by the resolve {:?}; only by the pass {:?}",
        pages_resolve.difference(&pages_pass).collect::<Vec<_>>(),
        pages_pass.difference(&pages_resolve).collect::<Vec<_>>()
    );
    println!(
        "resolve vs feedback pass over {} frames, {cells} cells: {covered_both} on the plane in \
         both, {same_pct:.2}% the same page, {near_pct:.2}% within a mip and a page; \
         {edge_pct:.2}% of cells on the plane in one only; pages asked {} (resolve) and {} \
         (pass), {only_resolve} only by the resolve, {only_pass} only by the pass",
        kept.len(),
        pages_resolve.len(),
        pages_pass.len(),
    );
    // Measured on lavapipe: see the WP's Built paragraph. The bounds are the measured values
    // with a margin: the two differ only where a pixel centre half a pixel from the pass's
    // spot, or the resolve's exact one-pixel derivatives against the pass's 2 × 2 quad of
    // 4-pixel ones, crosses a page or mip boundary.
    assert!(covered_both > 1000, "{covered_both}");
    assert!(same_pct >= 90.0, "{same_pct:.2}% the same page");
    assert!(near_pct >= 99.0, "{near_pct:.2}% within a mip and a page");
    assert!(
        edge_pct <= 2.0,
        "{edge_pct:.2}% of cells covered by one only"
    );
    // A page only one asks for is beside, above or below one the other asks for: the
    // screen's edge, where the pass's moved geometry covers a cell the resolve's pixel misses.
    let beside = |k: &PageKey, set: &BTreeSet<PageKey>| {
        set.iter().any(|o| {
            let shift = |a: u16, from: u8, to: u8| {
                if from >= to {
                    a << (from - to)
                } else {
                    a >> (to - from)
                }
            };
            o.mip.abs_diff(k.mip) <= 1
                && shift(o.x, o.mip, k.mip).abs_diff(k.x) <= 1
                && shift(o.y, o.mip, k.mip).abs_diff(k.y) <= 1
        })
    };
    for k in pages_resolve.difference(&pages_pass) {
        assert!(beside(k, &pages_pass), "{k:?} only by the resolve");
    }
    for k in pages_pass.difference(&pages_resolve) {
        assert!(beside(k, &pages_resolve), "{k:?} only by the pass");
    }
    assert!(only_resolve + only_pass <= pages_pass.len() / 2);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_streamed_ground_converges_to_what_it_asks_for() {
    let Some(mut rig) = Rig::new(4, "ground.vt") else {
        return;
    };
    rig.until_resolved();
    for _ in 0..60 {
        rig.frame();
        rig.r.device().wait_idle().unwrap();
    }
    let stats = rig.vt.stats();
    let counter = |name| rig.counter(VT_FEATURE, name);
    println!(
        "after 60 frames: {} resident, {} requested, {} uploaded, {} feedback frames, feedback \
         {} frames old, fallback by mips {:?}",
        stats.resident,
        stats.requested_total,
        stats.uploaded_total,
        stats.feedback_frames,
        stats.feedback_age,
        &stats.fallback[..6],
    );
    assert!(counter("feedback_frames") >= 40);
    assert_eq!(counter("feedback_cells"), 64 * 40);
    // Every page asked for arrived.
    assert!(counter("requested") >= 5, "{}", counter("requested"));
    assert_eq!(counter("uploaded"), counter("requested"));
    assert_eq!(counter("failed") + counter("error") + counter("dropped"), 0);
    // Converged: every page the last feedback asked for is resident, so every pixel samples
    // the mip it asks for, which is the all-resident image.
    assert_eq!(stats.in_flight + stats.waiting, 0);
    assert_eq!(
        stats.fallback[1..].iter().sum::<u64>(),
        0,
        "{:?}",
        stats.fallback
    );
    assert!(stats.fallback[0] > 1000);
    rig.vt.set_keep_feedback(true);
    rig.frame();
    for _ in 0..6 {
        rig.r.device().wait_idle().unwrap();
        rig.frame();
    }
    let last = rig.vt.take_feedback().pop().expect("a feedback frame").1;
    let mut asked = Vec::new();
    analyse_feedback(&last, &mut Vec::new(), &mut asked);
    let missing: Vec<_> = rig.vt.with_system(|s| {
        asked
            .iter()
            .filter(|(k, _)| s.slot(*k).is_none())
            .map(|(k, _)| *k)
            .collect()
    });
    assert!(missing.is_empty(), "{missing:?}");
    let mips: BTreeSet<u8> = asked.iter().map(|(k, _)| k.mip).collect();
    println!("the last feedback asked for {asked:?}");
    // Near pixels ask for finer mips than far ones.
    assert!(mips.len() >= 2, "{mips:?}");
    // The converged ground shows the texture, and holds still from frame to frame.
    let last = rig.capture.read(rig.r.device());
    rig.frame();
    rig.r.device().wait_idle().unwrap();
    let again = rig.capture.read(rig.r.device());
    let distinct = last
        .iter()
        .map(|p| [p[0], p[1], p[2]])
        .collect::<BTreeSet<_>>()
        .len();
    println!("converged: {distinct} distinct albedo colours");
    assert!(distinct > 500, "{distinct}");
    assert!(last == again, "the converged image changed");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// REND-40: one feature streams textures of two page formats, each into its own atlas: the
/// ground drawn from its BC7 cook (`ground.second`) converges like the RGBA8 one beside it in
/// the same feature, and looks the same to within BC7's error.
#[test]
fn one_feature_streams_two_formats() {
    let bc7 = cooked_as(VtPageFormat::Bc7Srgb);
    let Some(mut rig) = Rig::built(4, "ground.second", false, 0, Some(bc7)) else {
        return;
    };
    assert_eq!(
        rig.vt.formats(),
        vec![VtPageFormat::Rgba8Srgb, VtPageFormat::Bc7Srgb]
    );
    rig.until_resolved();
    for _ in 0..60 {
        rig.frame();
        rig.r.device().wait_idle().unwrap();
    }
    let counter = |name| rig.counter(VT_FEATURE, name);
    assert_eq!(counter("formats"), 2);
    assert_eq!(counter("textures"), 2);
    assert_eq!(counter("failed") + counter("error") + counter("dropped"), 0);
    assert_eq!(counter("uploaded"), counter("requested"));
    // Each binding carries its own format's atlas.
    let table = rig.vt.bindings();
    let table = table.lock().unwrap();
    let (a, b) = (
        &table.textures["ground.vt"],
        &table.textures["ground.second"],
    );
    assert_ne!(a.atlas, b.atlas);
    drop(table);
    // The BC7 system holds the drawn texture's pages, beyond its top mip; the RGBA8 system
    // only `ground.vt`'s pinned top mip (nothing draws it).
    let (bc7_resident, bc7_bytes) = rig
        .vt
        .with_format(VtPageFormat::Bc7Srgb, |s| {
            (s.stats().resident, s.atlas_bytes())
        })
        .unwrap();
    let (rgba_resident, rgba_bytes) = rig
        .vt
        .with_system(|s| (s.stats().resident, s.atlas_bytes()));
    println!(
        "two formats: BC7 {bc7_resident} resident in {bc7_bytes} bytes, RGBA8 {rgba_resident} in \
         {rgba_bytes}"
    );
    assert!(bc7_resident > 1, "{bc7_resident}");
    assert_eq!(rgba_resident, 1);
    assert_eq!(bc7_bytes * 4, rgba_bytes);
    let stats = rig.vt.stats();
    assert_eq!(stats.in_flight + stats.waiting, 0);
    assert_eq!(
        stats.fallback[1..].iter().sum::<u64>(),
        0,
        "{:?}",
        stats.fallback
    );
    let block = rig.capture.read(rig.r.device());
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
    // The same ground drawn from the RGBA8 cook.
    let Some(mut plain) = Rig::new(4, "ground.vt") else {
        return;
    };
    plain.until_resolved();
    for _ in 0..60 {
        plain.frame();
        plain.r.device().wait_idle().unwrap();
    }
    let reference = plain.capture.read(plain.r.device());
    let (mut sum, mut n, mut worst) = (0u64, 0u64, 0u8);
    for (p, q) in block.iter().zip(&reference) {
        for c in 0..3 {
            let d = p[c].abs_diff(q[c]);
            sum += u64::from(d);
            n += 1;
            worst = worst.max(d);
        }
    }
    let mean = sum as f64 / n as f64;
    println!("BC7 against RGBA8 ground: mean {mean:.3}, worst {worst} of 255");
    assert!(mean < 1.0, "{mean}");
}

#[test]
fn a_material_naming_a_missing_texture_samples_the_placeholder_until_it_is_added() {
    let Some(mut rig) = Rig::new(16, "not.added") else {
        return;
    };
    rig.until_resolved();
    rig.frame();
    rig.r.device().wait_idle().unwrap();
    let grey = rig.capture.read(rig.r.device());
    let covered: Vec<&[u8; 4]> = grey.iter().filter(|p| p[3] != 0 || p[0] != 0).collect();
    assert!(!covered.is_empty());
    // Mid grey, linear 0.5: sRGB 188 in the albedo target.
    assert!(
        covered
            .iter()
            .all(|p| p[0].abs_diff(188) <= 1 && p[0] == p[1] && p[1] == p[2]),
        "{:?}",
        covered.iter().take(4).collect::<Vec<_>>()
    );
    // Adding it under that name rebinds the instance from the next frame.
    let header = rig.index.header;
    rig.vt.add("not.added", &header).unwrap();
    for _ in 0..8 {
        rig.frame();
        rig.r.device().wait_idle().unwrap();
    }
    let textured = rig.capture.read(rig.r.device());
    let changed = grey.iter().zip(&textured).filter(|(a, b)| a != b).count();
    assert!(
        changed > covered.len() / 2,
        "{changed} of {}",
        covered.len()
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// The legend class whose colour `rgb` is, within the output's rounding.
fn legend_class(rgb: [u8; 3]) -> Option<VtResidency> {
    euc_renderer::VT_RESIDENCY_LEGEND
        .iter()
        .position(|(_, c)| (0..3).all(|i| c[i].abs_diff(rgb[i]) <= 3))
        .and_then(|i| VtResidency::from_code(i as u32))
}

impl Rig {
    /// Renders and captures a frame with the residency view on, and returns its output and
    /// the feedback words that frame's resolve wrote, once they land.
    fn residency_frame(&mut self) -> (Vec<[u8; 4]>, u64, Vec<u32>) {
        self.vt.set_keep_feedback(true);
        drop(self.vt.take_feedback());
        let image = self
            .r
            .render_and_capture(std::slice::from_ref(&self.view), self.view.id)
            .expect("capture");
        let frame = self.r.frame() - 1;
        let rgba = image.to_rgba8().expect("an 8-bit output");
        let pixels = rgba.as_chunks::<4>().0.to_vec();
        for _ in 0..20 {
            self.r.device().wait_idle().unwrap();
            self.frame();
            if let Some((_, words)) = self
                .vt
                .take_feedback()
                .into_iter()
                .find(|(f, _)| *f == frame)
            {
                return (pixels, frame, words);
            }
        }
        panic!("frame {frame}'s feedback never landed");
    }
}

/// REND-45: the `vt_residency` view, drawn from the resolve, against its CPU twin. Pages finer
/// than mip 4 (the top) never arrive, so a pixel's class is fixed by the mip it asks for. For the pixel
/// of each feedback block that wrote feedback in the captured frame, the colour the view drew
/// is the class the twin gives for the page that pixel asked for (the same level of detail
/// from the same resolve), through the page table as it was drawn. Pixels without a virtual
/// texture show no legend colour. Normal frames compile no variant.
#[test]
fn the_residency_view_matches_its_cpu_twin() {
    let scale = 4;
    let Some(mut rig) = Rig::gated(scale, "ground.vt", false, 4) else {
        return;
    };
    rig.until_resolved();
    assert!(
        rig.runtime
            .lock()
            .unwrap()
            .residency_wgsl("vt_ground")
            .is_none(),
        "a normal frame compiles no residency variant"
    );
    rig.r.set_debug_view(DebugView::VtResidency);
    for _ in 0..30 {
        rig.frame();
        rig.r.device().wait_idle().unwrap();
    }
    assert!(rig
        .runtime
        .lock()
        .unwrap()
        .residency_wgsl("vt_ground")
        .is_some_and(|w| w.contains("vt_residency_class")));
    let (pixels, frame, words) = rig.residency_frame();
    let header = VtFeedbackHeader::new(WIDTH, HEIGHT, scale, frame);
    let [px, py] = header.phase;
    let mut counts = [0usize; 5];
    let (mut checked, mut empty) = (0, 0);
    let mut mismatches = Vec::new();
    for cy in 0..header.size[1] {
        for cx in 0..header.size[0] {
            let (x, y) = (cx * scale + px, cy * scale + py);
            if x >= WIDTH || y >= HEIGHT {
                continue;
            }
            let cell = header.slot([x, y]).expect("the phase pixel writes");
            let p = pixels[(y * WIDTH + x) as usize];
            let drawn = legend_class([p[0], p[1], p[2]]);
            let Some(key) = unpack_feedback([words[cell], words[cell + 1]]) else {
                empty += 1;
                assert_eq!(drawn, None, "({x}, {y}) samples no virtual texture");
                continue;
            };
            let want = rig.vt.with_system(|s| {
                let word = s.table(key.vt).expect("the ground's table").word(
                    key.mip,
                    key.x.into(),
                    key.y.into(),
                );
                VtResidency::of_entry(word, key.mip)
            });
            checked += 1;
            counts[want.code() as usize] += 1;
            if drawn != Some(want) {
                mismatches.push(((x, y), key, want, drawn, p));
            }
        }
    }
    println!(
        "vt_residency at frame {frame}: {checked} pixels checked, {empty} without a virtual \
         texture, classes {counts:?}"
    );
    assert!(
        mismatches.is_empty(),
        "{} of {checked}: {:?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(8)]
    );
    assert!(checked > 500, "{checked}");
    // Near pixels ask for fine mips, far ones for coarse: every class but the fallback shows.
    assert!(counts[..4].iter().all(|c| *c > 0), "{counts:?}");
    assert_eq!(counts[VtResidency::Fallback.code() as usize], 0);
    // Turning the view off draws the materials' own pipelines again: no legend colour.
    rig.r.set_debug_view(DebugView::None);
    rig.frame();
    rig.r.device().wait_idle().unwrap();
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// REND-45: with no page of the texture resident, every pixel that samples it shows the
/// fallback class.
#[test]
fn with_nothing_resident_the_residency_view_shows_the_fallback() {
    let Some(mut rig) = Rig::gated(4, "ground.vt", false, u8::MAX) else {
        return;
    };
    rig.r.set_debug_view(DebugView::VtResidency);
    rig.until_resolved();
    for _ in 0..4 {
        rig.frame();
        rig.r.device().wait_idle().unwrap();
    }
    let (pixels, _, _) = rig.residency_frame();
    let mut counts = [0usize; 5];
    for p in &pixels {
        if let Some(class) = legend_class([p[0], p[1], p[2]]) {
            counts[class.code() as usize] += 1;
        }
    }
    println!("vt_residency with nothing resident: classes {counts:?}");
    assert!(
        counts[VtResidency::Fallback.code() as usize] > 5000,
        "{counts:?}"
    );
    assert_eq!(counts[..4].iter().sum::<usize>(), 0, "{counts:?}");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// REND-45: the `vt.*` counters are rows of every frame report, named as the budget rows name
/// them, with REND-42's prefetch, pressure and atlas counters among them.
#[test]
fn the_vt_counters_are_frame_report_rows() {
    let Some(mut rig) = Rig::new(4, "ground.vt") else {
        return;
    };
    rig.until_resolved();
    rig.frame();
    let report = rig.r.last_report().clone();
    let rows: Vec<String> = report.counters.iter().map(|r| r.name()).collect();
    for name in [
        "vt.page_latency_frames",
        "vt.fallback_frames",
        "vt.resident",
        "vt.in_flight",
        "vt.memory_bytes",
        "vt.prefetch_hints",
        "vt.prefetch_in_flight",
        "vt.prefetch_requested",
        "vt.prefetch_uploaded",
        "vt.prefetch_late",
        "vt.pressure",
        "vt.slots",
        "vt.max_slots",
        "vt.atlas_bytes",
        "vt.resizes",
    ] {
        assert!(rows.iter().any(|r| r == name), "{name} is not in {rows:?}");
    }
    // Only features that report their counters have rows, and each is the counter's value.
    assert!(rows.iter().all(|r| r.starts_with("vt.")), "{rows:?}");
    for row in &report.counters {
        assert_eq!(
            rig.counter(VT_FEATURE, row.counter),
            row.value,
            "{}",
            row.name()
        );
    }
    assert!(report.counter("vt.atlas_bytes").unwrap() > 0);
    assert!(report.counter("vt.max_slots").unwrap() > 0);
}

/// What the resolve's feedback adds: the material pass's GPU time over the ground, which fills
/// most of the view, with the feedback writes on and off, and the frame's wall time, at the
/// default `r.vt.feedback_scale` (16) and at 4. Printed; run it by hand:
/// `cargo test -p euc_materials --test vt -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement: run it with -- --ignored --nocapture"]
fn measure_vt_resolve_feedback_cost() {
    let _alone = euc_verify_harness::bench::exclusive();
    for scale in [16, 4] {
        let Some(mut rig) = Rig::with(scale, "ground.vt", true) else {
            return;
        };
        rig.until_resolved();
        for _ in 0..30 {
            rig.frame();
            rig.r.device().wait_idle().unwrap();
        }
        // Pooled over alternating rounds, so drift on a shared machine falls on both.
        let mut pooled: [(Vec<f64>, Vec<f64>); 2] = Default::default();
        for round in 0..8 {
            let on = round % 2 == 0;
            rig.vt.set_feedback_enabled(on);
            rig.frame();
            rig.r.device().wait_idle().unwrap();
            let (gpu, wall) = &mut pooled[usize::from(on)];
            for _ in 0..50 {
                let start = std::time::Instant::now();
                rig.frame();
                rig.r.device().wait_idle().unwrap();
                wall.push(start.elapsed().as_secs_f64() * 1e3);
                gpu.push(rig.counter(MaterialFeature::NAME, "gpu_us") as f64);
            }
        }
        let median = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let [(off_gpu, off_wall), (on_gpu, on_wall)] = &mut pooled;
        let (off_gpu, off_wall, on_gpu, on_wall) = (
            median(off_gpu),
            median(off_wall),
            median(on_gpu),
            median(on_wall),
        );
        println!(
            "vt resolve feedback (lavapipe, {WIDTH}x{HEIGHT}, scale {scale}, medians of 200 \
             frames each): material pass GPU {on_gpu:.0} us with feedback, {off_gpu:.0} us \
             without ({:+.1}%); frame {on_wall:.2} ms with, {off_wall:.2} ms without ({:+.1}%)",
            100.0 * (on_gpu - off_gpu) / off_gpu,
            100.0 * (on_wall - off_wall) / off_wall,
        );
    }
}
