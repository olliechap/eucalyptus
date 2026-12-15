//! Runtime virtual textures on the GPU (REND-44), on lavapipe: a `VirtualTextureFeature` in a
//! renderer holds a runtime texture whose producer draws each page's texture coordinates into
//! the atlas slots the system assigned, through the frame's graph. The atlas read back holds
//! every page where the page table says, texel for texel what a cook of the same picture
//! would hold; an invalidated region and the pages under a stamp are drawn again in their own
//! slots, and nothing else changes. Each test returns early when there is no adapter.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_math::{DVec3, Vec2, Vec3, WorldPos};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::{FrameInput, InsertionPoint, PassKind, RenderGraph, Renderer, RendererDesc};
use euc_renderer::{View, ViewId};
use euc_renderer_vt::{
    PageKey, VirtualTextureDesc, VirtualTextureFeature, VirtualTextures, VtAddress, VtCompose,
    VtComposeContext, VtPageFormat, VtPageProducer, VtPageRequest, VtPages, VtRegion, VtSettings,
    VtStamp, VtWorldArea, VT_FEATURE,
};
use euc_rhi::{
    BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    Buffer, BufferDesc, BufferUsage, ColorTarget, Device, GraphicsPipelineDesc, LoadOp,
    PipelineDesc, PipelineHandle, ShaderStages, StoreOp,
};

const NAME: &str = "ground.rt";
/// 1024 texels at 128 a page: 64 + 16 + 4 + 1 pages.
const TEXELS: u32 = 1024;
/// The ground the texture covers: 64 m a side from the origin.
const AREA_M: f64 = 64.0;
const MAX_PAGES: u64 = 256;

/// Each page's slot texels: the texel's texture coordinates (clamped) in red and green, the
/// producer's generation in blue, the mip in alpha.
const PAINT_WGSL: &str = r#"
struct Page {
    origin: vec2<u32>,
    texel: vec2<i32>,
    mip_size: vec2<u32>,
    generation: u32,
    mip: u32,
}
@group(0) @binding(0) var<storage, read> pages: array<Page>;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) page: u32,
}

@vertex
fn vs_paint(@builtin(vertex_index) i: u32, @builtin(instance_index) page: u32) -> Out {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Out;
    out.pos = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    out.page = page;
    return out;
}

@fragment
fn fs_paint(in: Out) -> @location(0) vec4<f32> {
    let p = pages[in.page];
    let local = vec2<i32>(floor(in.pos.xy)) - vec2<i32>(p.origin);
    let t = clamp(p.texel + local, vec2<i32>(0), vec2<i32>(p.mip_size) - vec2<i32>(1));
    let uv = (vec2<f32>(t) + 0.5) / vec2<f32>(p.mip_size);
    return vec4<f32>(uv, f32(p.generation) / 255.0, f32(p.mip) / 255.0);
}
"#;

/// What the painter was handed.
#[derive(Default)]
struct Log {
    pages: Vec<VtPageRequest>,
    stamps: Vec<VtStamp>,
}

/// The test's producer: one pass a frame, one scissored triangle a page.
struct Painter {
    generation: Arc<AtomicU32>,
    log: Arc<Mutex<Log>>,
    made: Option<(PipelineHandle, BindGroupLayout, Buffer)>,
}

impl Painter {
    fn made(&mut self, ctx: &VtComposeContext<'_>) -> (PipelineHandle, BindGroupLayout, Buffer) {
        if let Some(m) = self.made {
            return m;
        }
        let device = ctx.device;
        let layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.paint",
                vec![BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::FRAGMENT,
                    BindingType::STORAGE_READ,
                )],
            ))
            .unwrap();
        let mut desc =
            GraphicsPipelineDesc::new("test.paint", ctx.shaders.stage(PAINT_WGSL, "vs_paint"));
        desc.fragment = Some(ctx.shaders.stage(PAINT_WGSL, "fs_paint"));
        desc.color_targets = vec![ColorTarget::new(ctx.atlas_format)];
        desc.layouts = vec![layout];
        let pipeline = create_pipeline(device, ctx.shaders, PipelineDesc::Graphics(desc)).unwrap();
        let buffer = device
            .create_buffer(&BufferDesc::new(
                "test.paint.pages",
                MAX_PAGES * 32,
                BufferUsage::STORAGE | BufferUsage::COPY_DST,
            ))
            .unwrap();
        self.made = Some((pipeline, layout, buffer));
        (pipeline, layout, buffer)
    }
}

impl VtPageProducer for Painter {
    fn compose_pages(
        &mut self,
        pages: &[VtPageRequest],
        graph: &mut RenderGraph,
        ctx: &VtComposeContext<'_>,
    ) {
        let (pipeline, layout, buffer) = self.made(ctx);
        let generation = self.generation.load(Ordering::Relaxed);
        let mut bytes = Vec::with_capacity(pages.len() * 32);
        for p in pages {
            for v in [
                p.atlas_origin[0],
                p.atlas_origin[1],
                p.texel_origin[0] as i32 as u32,
                p.texel_origin[1] as i32 as u32,
                p.mip_size[0],
                p.mip_size[1],
                generation,
                u32::from(p.key.mip),
            ] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        ctx.device.write_buffer(buffer, 0, &bytes).unwrap();
        self.log.lock().unwrap().pages.extend_from_slice(pages);
        let slots: Vec<([u32; 2], u32)> = pages
            .iter()
            .map(|p| (p.atlas_origin, p.slot_texels))
            .collect();
        let (name, side) = (ctx.atlas, ctx.atlas_side);
        graph.add_pass(
            "test.paint",
            InsertionPoint::PreDepth,
            PassKind::Raster,
            move |pass| {
                if let Some(atlas) = pass.texture(name) {
                    pass.color_target(0, atlas, LoadOp::Load, StoreOp::Store);
                }
                pass.side_effect();
                Box::new(move |ctx| {
                    if !ctx.begin_render_pass() {
                        return;
                    }
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.bind_sequential(0, "test.paint", layout, [BindingResource::buffer(buffer)]);
                    ctx.encoder.set_viewport(0.0, 0.0, side as f32, side as f32);
                    for (i, (origin, s)) in slots.iter().enumerate() {
                        ctx.encoder.set_scissor(origin[0], origin[1], *s, *s);
                        ctx.encoder.draw(3, 1, 0, i as u32);
                    }
                    ctx.end_render_pass();
                })
            },
        );
    }

    fn accept_stamps(&mut self, stamps: &[VtStamp]) -> bool {
        self.log.lock().unwrap().stamps.extend_from_slice(stamps);
        true
    }
}

struct Rig {
    device: Device,
    r: Renderer,
    vt: VirtualTextures,
    view: View,
    generation: Arc<AtomicU32>,
    log: Arc<Mutex<Log>>,
}

impl Rig {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = VirtualTextureFeature::new(
            VtSettings {
                atlas_size: 2048,
                ..VtSettings::default()
            },
            VtPageFormat::Rgba8Unorm,
            VtPages::Custom(Box::new(NoPages)),
        );
        let vt = feature.handle();
        r.add_feature(Box::new(feature)).expect("vt feature");
        let generation = Arc::new(AtomicU32::new(1));
        let log = Arc::new(Mutex::new(Log::default()));
        let desc = VirtualTextureDesc::new(TEXELS, TEXELS, VtPageFormat::Rgba8Unorm)
            .with_area(VtWorldArea::new(WorldPos::ORIGIN, [AREA_M, AREA_M]));
        vt.add_runtime(
            NAME,
            &desc,
            Box::new(Painter {
                generation: generation.clone(),
                log: log.clone(),
                made: None,
            }),
        )
        .expect("runtime texture");
        let view = View::perspective(ViewId(0), WorldPos(DVec3::new(0.0, 2.0, 8.0)), 1.0, 64, 64);
        Some(Self {
            device,
            r,
            vt,
            view,
            generation,
            log,
        })
    }

    fn frame(&mut self) {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(&self.view),
                time: 0.0,
            })
            .expect("frame");
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters(VT_FEATURE)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| v)
    }

    /// The atlas as it is now, and the slots a side.
    fn atlas(&self) -> (Vec<u8>, u32) {
        let atlas = self.vt.bindings().lock().unwrap().textures[NAME].atlas;
        let texels = self.device.read_texture_rgba8(atlas).expect("atlas read");
        let side = self.vt.with_system(|s| s.atlas_side());
        (texels, side)
    }

    fn every_page(&self) -> Vec<PageKey> {
        let id = self.vt.id(NAME).unwrap();
        (0..4u8)
            .flat_map(|mip| {
                let n = (TEXELS / 128) >> mip;
                (0..n * n).map(move |i| PageKey::new(id, mip, i % n, i / n))
            })
            .collect()
    }

    /// Checks every texel of `key`'s slot against what the painter draws at `generation`.
    fn check_page(&self, atlas: &(Vec<u8>, u32), key: PageKey, generation: u8) {
        let (texels, side) = atlas;
        let slot = self.vt.with_system(|s| s.slot(key)).expect("resident");
        let request = self.vt.with_system(|s| {
            let layout = s.layout(key.vt).unwrap();
            VtPageRequest::new(key, VtCompose::Stale, slot, &layout, s.slots_per_side())
        });
        let table = self.vt.with_system(|s| {
            s.table(key.vt)
                .unwrap()
                .resolved_mip(key.mip, key.x.into(), key.y.into())
        });
        assert_eq!(table, key.mip, "{key:?} is in the table");
        let s = request.slot_texels;
        for j in 0..s {
            for i in 0..s {
                let [u, v] = request.texel_uv(i, j, VtAddress::Clamp);
                let x = request.atlas_origin[0] + i;
                let y = request.atlas_origin[1] + j;
                let at = ((y * side + x) * 4) as usize;
                let got = &texels[at..at + 4];
                let want = [
                    (u * 255.0).round() as i32,
                    (v * 255.0).round() as i32,
                    i32::from(generation),
                    i32::from(key.mip),
                ];
                for c in 0..4 {
                    assert!(
                        (i32::from(got[c]) - want[c]).abs() <= 1,
                        "{key:?} texel ({i}, {j}) channel {c}: {got:?}, want {want:?}"
                    );
                }
            }
        }
    }
}

struct NoPages;

impl euc_renderer_vt::PageSource for NoPages {
    fn request(&mut self, _: PageKey, _: euc_io::IoPriority, _: u32) {}
    fn cancel(&mut self, _: PageKey) {}
    fn poll(&mut self, _: &mut Vec<euc_renderer_vt::PageArrival>) {}
}

#[test]
fn a_producer_composes_every_page_where_the_table_says() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // A hint wants every page; 64 a frame are composed.
    rig.vt.prefetch(NAME, VtRegion::WHOLE, 0, 4).unwrap();
    for _ in 0..4 {
        rig.frame();
    }
    assert_eq!(rig.counter("composed"), 85);
    assert_eq!(rig.counter("runtime_textures"), 1);
    assert_eq!(rig.log.lock().unwrap().pages.len(), 85);
    let atlas = rig.atlas();
    for key in rig.every_page() {
        rig.check_page(&atlas, key, 1);
    }

    // The left half goes stale: drawn again in the same slots at generation 2; the right
    // half keeps generation 1.
    rig.generation.store(2, Ordering::Relaxed);
    let slots_before: Vec<Option<u16>> = rig
        .every_page()
        .iter()
        .map(|k| rig.vt.with_system(|s| s.slot(*k)))
        .collect();
    rig.vt
        .invalidate(NAME, VtRegion::new([0.0, 0.0], [0.49, 1.0]));
    for _ in 0..2 {
        rig.frame();
    }
    assert_eq!(rig.counter("stale"), 0);
    let atlas = rig.atlas();
    for (key, slot) in rig.every_page().into_iter().zip(slots_before) {
        assert_eq!(
            rig.vt.with_system(|s| s.slot(key)),
            slot,
            "{key:?} kept its slot"
        );
        let n = (TEXELS / 128) >> key.mip;
        let left = u32::from(key.x) * 2 < n.max(1) || n == 1;
        rig.check_page(&atlas, key, if left { 2 } else { 1 });
    }

    // A stamp at 48 m, 16 m: its pages go stale and are drawn at generation 3.
    rig.generation.store(3, Ordering::Relaxed);
    rig.vt.stamp(VtStamp {
        decal: AssetId::NONE,
        pos: WorldPos(DVec3::new(48.0, 0.0, 16.0)),
        normal: Vec3::Y,
        rotation: 0.5,
        size_m: Vec2::new(2.0, 2.0),
        seed: 9,
    });
    for _ in 0..2 {
        rig.frame();
    }
    assert_eq!(rig.log.lock().unwrap().stamps.len(), 1);
    assert_eq!(rig.counter("stamps_taken"), 1);
    let atlas = rig.atlas();
    let id = rig.vt.id(NAME).unwrap();
    // 48 m of 64 is u 0.75: mip 0 page 6; 16 m is v 0.25: page 2.
    rig.check_page(&atlas, PageKey::new(id, 0, 6, 2), 3);
    rig.check_page(&atlas, PageKey::new(id, 3, 0, 0), 3);
    rig.check_page(&atlas, PageKey::new(id, 0, 6, 5), 1);
    rig.check_page(&atlas, PageKey::new(id, 0, 1, 2), 2);
}

/// A producer that draws nothing, so the test owns no GPU resources of its own.
struct Blank;

impl VtPageProducer for Blank {
    fn compose_pages(
        &mut self,
        _pages: &[VtPageRequest],
        _graph: &mut RenderGraph,
        _ctx: &VtComposeContext<'_>,
    ) {
    }
}

/// REND-55: a renderer with the feature, drawn and dropped, gives back every texture, buffer
/// and bind group the feature made (its atlas, indirection tables, parameters and feedback).
#[test]
fn the_feature_frees_its_atlas_and_tables_when_the_renderer_drops() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let held = |device: &Device| {
        device.wait_idle().expect("idle");
        device.collect_garbage();
        let m = device.memory_report();
        (m.textures, m.buffers, m.views, m.samplers, m.bind_groups)
    };
    let mut start = None;
    for round in 0..3 {
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = VirtualTextureFeature::new(
            VtSettings {
                atlas_size: 2048,
                ..VtSettings::default()
            },
            VtPageFormat::Rgba8Unorm,
            VtPages::Custom(Box::new(NoPages)),
        );
        let vt = feature.handle();
        r.add_feature(Box::new(feature)).expect("vt feature");
        let desc = VirtualTextureDesc::new(TEXELS, TEXELS, VtPageFormat::Rgba8Unorm)
            .with_area(VtWorldArea::new(WorldPos::ORIGIN, [AREA_M, AREA_M]));
        vt.add_runtime(NAME, &desc, Box::new(Blank))
            .expect("runtime texture");
        let view = View::perspective(ViewId(0), WorldPos(DVec3::new(0.0, 2.0, 8.0)), 1.0, 64, 64);
        for _ in 0..3 {
            r.render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .expect("frame");
        }
        assert!(
            vt.bindings().lock().unwrap().textures.contains_key(NAME),
            "the texture has its atlas"
        );
        drop(r);
        drop(vt);
        let now = held(&device);
        // The first round's renderer makes the device's interned and shared objects.
        match start {
            None => start = Some(now),
            Some(s) => assert_eq!(now, s, "round {round} left GPU objects behind"),
        }
    }
}
