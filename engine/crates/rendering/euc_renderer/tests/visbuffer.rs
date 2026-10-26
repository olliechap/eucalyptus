//! GPU tests of the `visbuffer` pipeline (REND-06) on whatever adapter is present (lavapipe in
//! CI): the shared test scene against the deferred raster, and material binning against
//! [`classify_tiles`]. Each test returns early when there is no adapter or the adapter cannot
//! run the pipeline.

mod common;

use std::sync::{Arc, Mutex};

use common::{neighbourhood_edge, Capture, Frame};
use euc_math::{DVec3, WorldPos};
use euc_renderer::test_scene::{grid_plane, SharedScene};
use euc_renderer::vis::MATERIAL_BIN_STRIDE;
use euc_renderer::visbuffer::{
    classify_tiles, default_bin, raster_clusters, tile_capacity, VIS_CLASSIFY_PASS,
    VIS_RASTER_PASS, VIS_RESOLVE_PASS,
};
use euc_renderer::{
    BufferRead, BuildContext, FrameInput, InsertionPoint, InstanceDesc, MaterialParams, PassKind,
    PipelineKind, RenderFeature, RenderGraph, Renderer, RendererDesc, RendererSettings,
    ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind, VisBufferFeature, GBUFFER_ALBEDO,
    GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL, MATERIAL_BINS, MATERIAL_FLAG_FEATURE_DRAWN,
    MATERIAL_FLAG_RESOLVED, MATERIAL_FLAG_TRANSLUCENT, MATERIAL_FLAG_TWO_SIDED, MATERIAL_TILES,
    VIS_IDS,
};
use euc_rhi::{Buffer, BufferDesc, BufferUsage, Device, Texture, TextureDesc, TextureRegion};

fn renderer(device: &Device, pipeline: PipelineKind) -> Renderer {
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    Renderer::new(device, desc).expect("renderer")
}

fn render(r: &mut Renderer, view: &View) -> Vec<String> {
    r.render(&FrameInput {
        views: std::slice::from_ref(view),
        time: 0.0,
    })
    .expect("frame")
    .passes
}

fn counter(r: &Renderer, name: &str) -> u64 {
    r.feature_counters(VisBufferFeature::NAME)
        .into_iter()
        .find(|(k, _)| *k == name)
        .map_or(0, |(_, v)| v)
}

/// The shared scene's frame 1 (after frame 0, for motion) on `pipeline`, and the passes it ran.
fn shared_frame(device: &Device, pipeline: PipelineKind) -> (Frame, Renderer, Vec<String>) {
    let mut r = renderer(device, pipeline);
    let capture = Capture::new();
    r.add_feature(Box::new(capture.clone())).unwrap();
    let shared = SharedScene::build(device, r.scene_mut()).expect("shared scene");
    render(&mut r, &SharedScene::view(0));
    shared.pose(r.scene_mut(), 1).unwrap();
    let passes = render(&mut r, &SharedScene::view(1));
    (capture.read(device, ViewId(0)), r, passes)
}

/// Linear HDR to sRGB bytes, clamped, for FLIP.
fn srgb8(hdr: &[[f32; 4]]) -> Vec<u8> {
    let encode = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        let s = if c <= 0.003_130_8 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    };
    hdr.iter()
        .flat_map(|p| [encode(p[0]), encode(p[1]), encode(p[2]), 255])
        .collect()
}

fn f16s(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| half(u16::from_le_bytes(*b)))
        .collect()
}

fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let man = (bits & 0x3ff) as f32;
    sign * match exp {
        0 => man * 2f32.powi(-24),
        31 => f32::INFINITY,
        e => (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

#[test]
fn visbuffer_matches_the_deferred_raster_on_the_shared_scene() {
    let Ok(device) = Device::headless() else {
        return;
    };
    if !device.caps().gpu_driven() {
        return;
    }
    let (raster, _, _) = shared_frame(&device, PipelineKind::Deferred);
    let (vis, r, names) = shared_frame(&device, PipelineKind::VisBuffer);
    assert_eq!(device.take_validation_errors(), Vec::new());
    // Every instance goes through the id raster, the glow in the mirrored group.
    assert!(counter(&r, "clusters") > 0);
    assert!(counter(&r, "clusters.mirrored") > 0);
    for pass in [VIS_RASTER_PASS, VIS_CLASSIFY_PASS, VIS_RESOLVE_PASS] {
        let name = format!("view0/{pass}");
        assert!(names.contains(&name), "{pass} missing: {names:?}");
    }
    let (w, h) = (raster.width, raster.height);
    assert_eq!((vis.width, vis.height), (w, h));

    // The same instance covers the same pixels, but where a triangle edge crosses a pixel
    // centre within rounding.
    let (ids_r, ids_v) = (raster.ids(), vis.ids());
    let differ: Vec<usize> = (0..ids_r.len()).filter(|&i| ids_r[i] != ids_v[i]).collect();
    let inner = differ
        .iter()
        .filter(|&&i| !neighbourhood_edge(&ids_r, w, h, i))
        .count();
    assert_eq!(
        inner,
        0,
        "{} pixels differ, {inner} away from edges",
        differ.len()
    );
    assert!(
        differ.len() * 200 <= ids_r.len(),
        "{} of {} pixels differ",
        differ.len(),
        ids_r.len()
    );
    let same = |i: usize| ids_r[i] == ids_v[i] && !neighbourhood_edge(&ids_r, w, h, i);

    let (depth_r, depth_v) = (raster.depth(), vis.depth());
    let (albedo_r, albedo_v) = (
        &raster.textures[GBUFFER_ALBEDO],
        &vis.textures[GBUFFER_ALBEDO],
    );
    let (normal_r, normal_v) = (
        f16s(&raster.textures[GBUFFER_NORMAL]),
        f16s(&vis.textures[GBUFFER_NORMAL]),
    );
    let (motion_r, motion_v) = (
        f16s(&raster.textures[GBUFFER_MOTION]),
        f16s(&vis.textures[GBUFFER_MOTION]),
    );
    let (mut worst_albedo, mut worst_normal, mut worst_motion, mut worst_depth) =
        (0u8, 0f32, 0f32, 0f32);
    for i in (0..ids_r.len()).filter(|&i| same(i)) {
        worst_depth = worst_depth.max((depth_r[i] - depth_v[i]).abs());
        for c in 0..4 {
            worst_albedo = worst_albedo.max(albedo_r[4 * i + c].abs_diff(albedo_v[4 * i + c]));
            worst_normal = worst_normal.max((normal_r[4 * i + c] - normal_v[4 * i + c]).abs());
        }
        for c in 0..2 {
            worst_motion = worst_motion.max((motion_r[2 * i + c] - motion_v[2 * i + c]).abs());
        }
    }
    assert!(worst_depth <= 1e-6, "depth differs by {worst_depth}");
    assert!(worst_albedo <= 1, "albedo differs by {worst_albedo}");
    assert!(worst_normal <= 2e-3, "normal differs by {worst_normal}");
    assert!(worst_motion <= 2e-3, "motion differs by {worst_motion}");
    assert_eq!(
        raster.textures[GBUFFER_IDS].len(),
        vis.textures[GBUFFER_IDS].len()
    );

    // The lit frames match under FLIP.
    let image = |f: &Frame| euc_verify::image::Image::new(w, h, srgb8(&f.hdr())).unwrap();
    let flip = euc_verify::image::flip(
        &image(&raster),
        &image(&vis),
        euc_verify::image::DEFAULT_PPD,
        &[],
    )
    .expect("flip");
    assert!(flip.mean <= 0.01, "FLIP mean {}", flip.mean);
}

/// Copies `vis.ids`, the bins and the tile list of the main view at `PostOpaque`.
#[derive(Clone, Default)]
struct BinCapture {
    out: Arc<Mutex<Option<Captured>>>,
}

/// What [`BinCapture`] copied last, and the sizes to read back.
#[derive(Clone, Copy)]
struct Captured {
    ids: Texture,
    width: u32,
    height: u32,
    bins: Buffer,
    bins_size: u64,
    tiles: Buffer,
    tiles_size: u64,
}

impl RenderFeature for BinCapture {
    fn name(&self) -> &'static str {
        "test.bin_capture"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        [VIS_IDS, MATERIAL_BINS, MATERIAL_TILES]
            .iter()
            .map(|name| ResourceUse::new(InsertionPoint::PostOpaque, name, UseKind::Read))
            .collect()
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let Some(desc) = graph.texture(VIS_IDS).and_then(|t| graph.texture_desc(t)) else {
            return;
        };
        let count = ctx.scene.material_count();
        let bins_size = u64::from(default_bin(count) + 1) * MATERIAL_BIN_STRIDE;
        let tiles_size = u64::from(tile_capacity(desc.width, desc.height, count)) * 4;
        let device = ctx.device;
        let texture = device
            .create_texture(&TextureDesc::d2(
                "test.bin_capture.ids",
                desc.width,
                desc.height,
                desc.format,
                euc_rhi::TextureUsage::COPY_DST | euc_rhi::TextureUsage::COPY_SRC,
            ))
            .unwrap();
        let buffer = |label: &str, size: u64| {
            device
                .create_buffer(&BufferDesc::new(
                    label,
                    size,
                    BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
                ))
                .unwrap()
        };
        let (bins_out, tiles_out) = (
            buffer("test.bin_capture.bins", bins_size),
            buffer("test.bin_capture.tiles", tiles_size),
        );
        let captured = Captured {
            ids: texture,
            width: desc.width,
            height: desc.height,
            bins: bins_out,
            bins_size,
            tiles: tiles_out,
            tiles_size,
        };
        if let Some(old) = self.out.lock().unwrap().replace(captured) {
            device.destroy_texture(old.ids);
            device.destroy_buffer(old.bins);
            device.destroy_buffer(old.tiles);
        }
        let (w, h) = (desc.width, desc.height);
        graph.add_pass(
            "test.bin_capture",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                pass.side_effect();
                let ids = pass
                    .texture(VIS_IDS)
                    .map(|t| pass.read_texture(t, TextureRead::Copy));
                let bins = pass
                    .buffer(MATERIAL_BINS)
                    .map(|b| pass.read_buffer(b, BufferRead::Copy));
                let tiles = pass
                    .buffer(MATERIAL_TILES)
                    .map(|b| pass.read_buffer(b, BufferRead::Copy));
                Box::new(move |ctx| {
                    let (Some(ids), Some(bins), Some(tiles)) = (
                        ids.and_then(|t| ctx.texture(t)),
                        bins.and_then(|b| ctx.buffer(b)),
                        tiles.and_then(|b| ctx.buffer(b)),
                    ) else {
                        return;
                    };
                    let region = TextureRegion::full(w, h);
                    ctx.encoder.copy_texture(ids, &region, texture, &region);
                    ctx.encoder.copy_buffer(bins, 0, bins_out, 0, bins_size);
                    ctx.encoder.copy_buffer(tiles, 0, tiles_out, 0, tiles_size);
                })
            },
        );
    }
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

#[test]
fn sixty_four_materials_bin_like_the_cpu_twin() {
    let Ok(device) = Device::headless() else {
        return;
    };
    if !device.caps().gpu_driven() {
        return;
    }
    let mut r = renderer(&device, PipelineKind::VisBuffer);
    let capture = BinCapture::default();
    r.add_feature(Box::new(capture.clone())).unwrap();
    // An 8 × 8 grid of tiles of 64 materials under a camera looking down: about 15 × 11 pixels
    // each, so most 8 × 8 pixel tiles hold two to four materials. Some are drawn by a feature
    // that resolves them (in a bin of their own, not the default bin), some two-sided, and one
    // translucent (not in the visibility buffer at all).
    let scene = r.scene_mut();
    let plane = scene
        .meshes_mut()
        .upload(&device, &grid_plane(0.5, 1, 1.0))
        .unwrap();
    let geometry = scene.meshes_mut().single(plane).unwrap();
    let mut materials = Vec::new();
    for i in 0..64u32 {
        let material = scene.add_material(MaterialParams {
            base_color: [i as f32 / 64.0, 0.5, 1.0 - i as f32 / 64.0, 1.0],
            ..MaterialParams::default()
        });
        let flags = match i {
            9 => MATERIAL_FLAG_TRANSLUCENT,
            _ if i % 3 == 0 => MATERIAL_FLAG_FEATURE_DRAWN | MATERIAL_FLAG_RESOLVED,
            _ if i % 5 == 0 => MATERIAL_FLAG_TWO_SIDED,
            _ => 0,
        };
        scene.set_material_flags(material, flags).unwrap();
        let (x, z) = (f64::from(i % 8) - 3.5, f64::from(i / 8) - 3.5);
        let mut desc = InstanceDesc::new(geometry, WorldPos(DVec3::new(x * 0.5, 0.0, z * 0.5)));
        desc.material = material;
        scene.spawn(desc).unwrap();
        materials.push(material);
    }
    let view = View::perspective(
        ViewId(0),
        WorldPos(DVec3::new(0.0, 4.6, 0.01)),
        1.0,
        124,
        92,
    )
    .looking_at(WorldPos(DVec3::new(0.0, 0.0, 0.0)));
    // The flags reach the GPU at the first upload; the second frame draws with them.
    render(&mut r, &view);
    render(&mut r, &view);
    assert_eq!(device.take_validation_errors(), Vec::new());

    let captured = capture.out.lock().unwrap().expect("captured");
    let (w, h) = (captured.width, captured.height);
    let ids = words(&device.read_texture(captured.ids, 0, 0).unwrap().bytes);
    let bins = words(
        &device
            .read_buffer(captured.bins, 0, captured.bins_size)
            .unwrap(),
    );
    let tiles = words(
        &device
            .read_buffer(captured.tiles, 0, captured.tiles_size)
            .unwrap(),
    );

    let scene = r.scene();
    let count = scene.material_count();
    assert!(count >= 64);
    let (records, _) = raster_clusters(scene);
    let twin = classify_tiles(
        &ids,
        w,
        h,
        &records,
        |slot| scene.slot_material(slot).map(|m| m.0),
        |m| scene.uploaded_material_flags(euc_renderer::MaterialId(m)),
        count,
    );
    let default = default_bin(count) as usize;
    assert_eq!(bins.len(), (default + 1) * 4);
    let mut shared = 0;
    let mut first = 0;
    for (b, expected) in twin.iter().enumerate() {
        let [vertices, n, _, first_tile] = [
            bins[4 * b],
            bins[4 * b + 1],
            bins[4 * b + 2],
            bins[4 * b + 3],
        ];
        assert_eq!(vertices, 6, "bin {b}");
        assert_eq!(n as usize, expected.len(), "bin {b}");
        assert_eq!(first_tile, first, "bin {b}");
        let mut got = tiles[first as usize..(first + n) as usize].to_vec();
        got.sort_unstable();
        assert_eq!(&got, expected, "bin {b}");
        first += n;
        if b != default && n > 0 {
            shared += 1;
        }
    }
    // The translucent material is in no bin; every other one shows.
    let translucent = materials[9].0 as usize;
    assert!(twin[translucent].is_empty());
    assert_eq!(shared, 63);
    // Feature-resolved materials stay out of the default bin unless a default one shares the tile.
    assert!(!twin[default].is_empty());
    let tile_entries: usize = twin[..default].iter().map(Vec::len).sum();
    let (tx, ty) = euc_renderer::vis::tile_count(w, h);
    assert!(
        tile_entries > (tx * ty) as usize,
        "tiles hold more than one material: {tile_entries} entries over {} tiles",
        tx * ty
    );
}
