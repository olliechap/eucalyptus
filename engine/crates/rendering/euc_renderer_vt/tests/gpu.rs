//! The GPU side (REND-04), on whatever adapter is present (lavapipe in CI): the WGSL sampler
//! against its CPU twin, feedback read back without waiting, and the test material streaming
//! through the IO service until it matches the all-resident image. Each test returns early
//! when there is no adapter.

mod common;

use std::sync::Arc;

use common::{ask_mip, cook, hdr, smooth, unorm, ScriptedSource};
use euc_asset_db::AssetId;
use euc_io::{
    Io, IoConfig, PackageAsset, PackageMount, PackageReader, PackageWriter, ResidencyManager,
    VerifyMode, Vfs,
};
use euc_kernel::JobSystem;
use euc_memory::PressureLevel;
use euc_renderer_vt::twin::{footprint, sample_grad, sample_lod, CpuAtlas};
use euc_renderer_vt::{
    analyse_feedback, cook_virtual_texture, cook_virtual_texture_hdr, pack_feedback, Bc7Quality,
    FeedbackTarget, IoPageSource, TestPlane, VirtualTextureId, VirtualTextureSystem, VtCookDesc,
    VtGpu, VtHeader, VtOpen, VtPageFormat, VtSettings, VtTestMaterial, VT_WGSL,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, DeviceDesc, Format,
    PipelineDesc, ShaderLibrary, ShaderStages, TextureDesc, TextureUsage,
};

fn settings() -> VtSettings {
    VtSettings {
        atlas_size: 2048,
        ..VtSettings::default()
    }
}

const PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> inputs: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> outputs: array<vec4<f32>>;
@group(1) @binding(0) var<uniform> vt: VtParams;
@group(1) @binding(1) var vt_table: texture_2d<u32>;
@group(1) @binding(2) var vt_atlas: texture_2d<f32>;
@group(1) @binding(3) var vt_samp: sampler;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let q = inputs[id.x];
    outputs[id.x] = vt_sample_lod(vt, vt_table, vt_atlas, vt_samp, q.xy, q.z);
}
"#;

/// `vt_sample_lod` on the GPU at each `(u, v, lod)`.
fn probe(
    device: &Device,
    gpu: &VtGpu,
    id: VirtualTextureId,
    queries: &[[f32; 3]],
) -> Vec<[f32; 4]> {
    let input: Vec<[f32; 4]> = queries.iter().map(|q| [q[0], q[1], q[2], 0.0]).collect();
    run_probe(device, gpu, id, PROBE, &input, queries.len())
}

/// A compute probe over `VT_WGSL`: `body` reads `inputs` and writes `count` outputs, one an
/// invocation.
fn run_probe(
    device: &Device,
    gpu: &VtGpu,
    id: VirtualTextureId,
    body: &str,
    inputs_vec4: &[[f32; 4]],
    count: usize,
) -> Vec<[f32; 4]> {
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "vt probe",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::COMPUTE, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(1, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
            ],
        ))
        .unwrap();
    let library = ShaderLibrary::new();
    let source = format!("{VT_WGSL}\n{body}");
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "vt probe".into(),
            shader: library.stage(&source, "main"),
            layouts: vec![layout, gpu.bind_group_layout()],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let input: Vec<u8> = inputs_vec4
        .iter()
        .flatten()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    let size = count as u64 * 16;
    let inputs = device
        .create_buffer_init(
            &BufferDesc::new("vt probe in", input.len() as u64, BufferUsage::STORAGE),
            &input,
        )
        .unwrap();
    let outputs = device
        .create_buffer(&BufferDesc::new(
            "vt probe out",
            size,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        ))
        .unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc::sequential(
            "vt probe",
            layout,
            vec![
                BindingResource::buffer(inputs),
                BindingResource::buffer(outputs),
            ],
        ))
        .unwrap();
    let vt = gpu.bind_group(id).unwrap();
    device.submit_with("vt probe", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("vt probe"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.set_bind_group(1, vt);
        encoder.dispatch(count as u32, 1, 1);
        encoder.end_compute_pass();
    });
    device
        .read_buffer(outputs, 0, size)
        .unwrap()
        .as_chunks::<16>()
        .0
        .iter()
        .map(|c| {
            std::array::from_fn(|i| f32::from_le_bytes(c[i * 4..i * 4 + 4].try_into().unwrap()))
        })
        .collect()
}

#[test]
fn gpu_sampling_matches_the_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    for desc in [unorm(), VtCookDesc::default()] {
        let cooked = cook(1024, 1024, &desc);
        let header = VtHeader::decode(&cooked).unwrap();
        let mut system = VirtualTextureSystem::new(settings(), header.format);
        let id = system.add(&header).unwrap();
        let mut gpu = VtGpu::new(&device, settings(), header.format).unwrap();
        gpu.add(&device, id, &header).unwrap();
        let mut atlas = CpuAtlas::new(&settings(), header.format);
        let mut source = ScriptedSource::new(0).with(0, cooked);
        // Only the top-left quarter of mip 0 is asked for: elsewhere pages are missing and
        // fall back to mip 1 (asked along the chain), or past it.
        let mut words = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                words.extend(pack_feedback(id, 0, x, y));
            }
        }
        for frame in 0..4 {
            source.frame = frame;
            system.submit_feedback(frame, &words);
            let update = system.update(frame, &mut source);
            gpu.apply(&device, update).unwrap();
            atlas.apply(update);
        }
        let mut queries = Vec::new();
        for j in 0..9 {
            for i in 0..9 {
                for lod in [0.0, 0.4, 1.0, 2.7, 9.0] {
                    queries.push([i as f32 / 8.0 * 1.1 - 0.05, j as f32 / 8.0 + 0.003, lod]);
                }
            }
        }
        let got = probe(&device, &gpu, id, &queries);
        let mut worst = 0.0f32;
        for (q, g) in queries.iter().zip(&got) {
            let want = sample_lod(&system, &atlas, id, [q[0], q[1]], q[2]);
            for c in 0..4 {
                worst = worst.max((g[c] - want[c]).abs());
            }
        }
        println!(
            "{:?}: largest GPU and twin difference {worst}",
            header.format
        );
        assert!(
            worst <= 2.0 / 255.0,
            "{:?}: the GPU differs from the twin by {worst}",
            header.format
        );
    }
    assert!(device.take_validation_errors().is_empty());
}

/// Column-major perspective (depth 0..1) times a look-at, as the material's `view_proj`.
fn view_proj(eye: [f32; 3], target: [f32; 3], fov_y: f32, aspect: f32) -> [f32; 16] {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let norm = |a: [f32; 3]| {
        let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let f = norm(sub(target, eye));
    let s = norm(cross(f, [0.0, 0.0, 1.0]));
    let u = cross(s, f);
    // Rows of the view matrix.
    let view = [
        [s[0], s[1], s[2], -dot(s, eye)],
        [u[0], u[1], u[2], -dot(u, eye)],
        [-f[0], -f[1], -f[2], dot(f, eye)],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (near, far) = (0.1, 1000.0);
    let t = 1.0 / (fov_y / 2.0).tan();
    let proj = [
        [t / aspect, 0.0, 0.0, 0.0],
        [0.0, t, 0.0, 0.0],
        [0.0, 0.0, far / (near - far), near * far / (near - far)],
        [0.0, 0.0, -1.0, 0.0],
    ];
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = (0..4).map(|k| proj[row][k] * view[k][col]).sum();
        }
    }
    out
}

/// A `side` metre ground plane seen from `height` up at its near edge, its texture once
/// across it.
fn ground(aspect: f32, side: f32, height: f32) -> TestPlane {
    let h = side / 2.0;
    TestPlane {
        view_proj: view_proj([0.0, -h + 0.5, height], [0.0, 0.0, 0.0], 1.0, aspect),
        origin: [-h, -h, 0.0],
        axis_u: [side, 0.0, 0.0],
        axis_v: [0.0, side, 0.0],
        uv_scale: [1.0, 1.0],
        uv_offset: [0.0, 0.0],
        feedback_jitter: [0.0, 0.0],
    }
}

#[test]
fn feedback_reads_back_without_waiting() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    let mut gpu = VtGpu::new(&device, settings(), header.format).unwrap();
    gpu.add(&device, id, &header).unwrap();
    let shaders = ShaderLibrary::new();
    let material = VtTestMaterial::new(
        &device,
        &shaders,
        gpu.bind_group_layout(),
        Format::Rgba8Unorm,
    )
    .unwrap();
    material
        .set_plane(&device, &ground(1.0, 64.0, 3.0))
        .unwrap();
    let mut target = FeedbackTarget::new(&device, 256, 256, 16).unwrap();
    assert_eq!(target.size(), (16, 16));
    let mut landed = Vec::new();
    let mut frame = 0u64;
    while landed.is_empty() && frame < 200 {
        device.submit_with("vt feedback", |encoder| {
            material.draw_feedback(encoder, &target, gpu.bind_group(id).unwrap());
            target.record_readback(encoder, frame).unwrap();
        });
        // Taken without waiting: whatever has landed, from earlier frames.
        for (fb_frame, words) in target.collect(&device) {
            assert!(fb_frame <= frame);
            landed.push(words);
        }
        assert!(target.pending() <= euc_renderer_vt::FEEDBACK_IN_FLIGHT);
        frame += 1;
    }
    let words = landed.first().expect("feedback landed within 200 frames");
    assert_eq!(words.len(), 16 * 16 * 2);
    let mut asked = Vec::new();
    analyse_feedback(words, &mut Vec::new(), &mut asked);
    assert!(!asked.is_empty());
    assert!(asked
        .iter()
        .all(|(k, _)| k.vt == id && euc_renderer_vt::layout_contains(&header.layout, *k)));
    // Rows nearer the camera (the bottom of the image) ask for finer mips than far rows.
    let mip_of_row = |row: usize| -> Option<f32> {
        let mips: Vec<f32> = (0..16)
            .filter_map(|x| {
                euc_renderer_vt::unpack_feedback([
                    words[(row * 16 + x) * 2],
                    words[(row * 16 + x) * 2 + 1],
                ])
            })
            .map(|k| f32::from(k.mip))
            .collect();
        (!mips.is_empty()).then(|| mips.iter().sum::<f32>() / mips.len() as f32)
    };
    let near = mip_of_row(15).expect("the plane fills the bottom row");
    let far = (0..15)
        .find_map(mip_of_row)
        .expect("the plane reaches up the image");
    println!("feedback: bottom row mean mip {near}, highest plane row {far}; landed after {frame} frames");
    assert!(near < far, "near rows ask for mip {near}, far rows {far}");
    assert!(device.take_validation_errors().is_empty());
}

const TEXTURE: AssetId = AssetId(0x7e57);

fn package_io(cooked: &[u8]) -> Arc<Io> {
    let mut writer = PackageWriter::new(3, 0);
    writer
        .add(PackageAsset {
            id: TEXTURE,
            type_name: "euc.virtual_texture".into(),
            path: Some("ground.mvtx".into()),
            locality: 0,
            levels: vec![cooked.to_vec()],
        })
        .unwrap();
    let bytes: Arc<[u8]> = writer.finish().unwrap().into();
    let reader = PackageReader::from_shared("vt.mpak", bytes, VerifyMode::FirstRead).unwrap();
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(PackageMount::new(reader)), euc_io::priority::BASE);
    Arc::new(Io::inline(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig::default(),
    ))
}

/// The plane drawn into a 256 x 256 target after `frames` frames of streaming: feedback drawn,
/// read back when it lands, pages read through `Io::inline` and uploaded. With `resident`,
/// every page is made resident first instead.
fn render(
    device: &Device,
    cooked: &[u8],
    frames: u64,
    resident: bool,
) -> (Vec<u8>, VirtualTextureSystem) {
    let io = package_io(cooked);
    let mut open = VtOpen::start(&io, TEXTURE);
    let index = loop {
        if let Some(result) = open.poll(&io) {
            break result.unwrap();
        }
    };
    let header = index.header;
    let settings = VtSettings {
        atlas_size: 4096,
        ..VtSettings::default()
    };
    let mut system = VirtualTextureSystem::new(settings, header.format);
    let id = system.add(&header).unwrap();
    let mut gpu = VtGpu::new(device, settings, header.format).unwrap();
    gpu.add(device, id, &header).unwrap();
    let mut source = IoPageSource::new(Arc::clone(&io));
    source.insert(id, TEXTURE, index);
    let shaders = ShaderLibrary::new();
    let material = VtTestMaterial::new(
        device,
        &shaders,
        gpu.bind_group_layout(),
        Format::Rgba8Unorm,
    )
    .unwrap();
    material.set_plane(device, &ground(1.0, 12.0, 1.5)).unwrap();
    let color = device
        .create_texture(&TextureDesc::d2(
            "vt color",
            256,
            256,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let mut target = FeedbackTarget::new(device, 256, 256, 16).unwrap();
    let layout = header.layout;
    let mut frame = 0;
    if resident {
        for _ in 0..24 {
            for m in 0..layout.mips() {
                system.submit_feedback(frame, &ask_mip(&layout, id.0, m));
            }
            let update = system.update(frame, &mut source);
            gpu.apply(device, update).unwrap();
            frame += 1;
        }
        assert_eq!(system.stats().resident as u32, layout.page_count());
    } else {
        for _ in 0..frames {
            let mut plane = ground(1.0, 12.0, 1.5);
            plane.feedback_jitter = target.clip_jitter(frame, 16);
            material.set_plane(device, &plane).unwrap();
            for (fb_frame, words) in target.collect(device) {
                system.submit_feedback(fb_frame, &words);
            }
            let update = system.update(frame, &mut source);
            gpu.apply(device, update).unwrap();
            device.submit_with("vt frame", |encoder| {
                material.draw_feedback(encoder, &target, gpu.bind_group(id).unwrap());
                target.record_readback(encoder, frame).unwrap();
                material.draw_color(
                    encoder,
                    color,
                    [0.0, 0.0, 0.0, 1.0],
                    gpu.bind_group(id).unwrap(),
                );
            });
            frame += 1;
        }
    }
    device.submit_with("vt final", |encoder| {
        material.draw_color(
            encoder,
            color,
            [0.0, 0.0, 0.0, 1.0],
            gpu.bind_group(id).unwrap(),
        );
    });
    (device.read_texture_rgba8(color).unwrap(), system)
}

#[test]
fn the_test_material_converges_to_the_resident_image() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let cooked = cook(2048, 2048, &unorm());
    let (first, _) = render(&device, &cooked, 1, false);
    let (streamed, system) = render(&device, &cooked, 40, false);
    let (resident, _) = render(&device, &cooked, 0, true);
    let diff = |a: &[u8], b: &[u8]| -> (f64, u8, f64) {
        let mut total = 0u64;
        let mut worst = 0u8;
        let mut over = 0usize;
        for (x, y) in a.iter().zip(b) {
            let d = x.abs_diff(*y);
            total += u64::from(d);
            worst = worst.max(d);
            if d > 2 {
                over += 1;
            }
        }
        (
            total as f64 / a.len() as f64,
            worst,
            over as f64 / a.len() as f64,
        )
    };
    let (mean, worst, over) = diff(&streamed, &resident);
    let (first_mean, _, _) = diff(&first, &resident);
    println!(
        "streamed vs resident: mean {mean:.3}, worst {worst}, {:.2}% of channels past 2; \
         first frame mean {first_mean:.3}; resident {} pages, uploaded {}",
        over * 100.0,
        system.stats().resident,
        system.stats().uploaded_total
    );
    // The first frame shows the fallback colour on the plane, never black.
    let plane_pixel = &first[(250 * 256 + 128) * 4..][..4];
    assert!(plane_pixel[..3].iter().any(|&c| c > 10), "{plane_pixel:?}");
    assert!(
        mean < 1.0 && over < 0.02,
        "streaming did not converge: mean {mean}, {over}"
    );
    assert!(first_mean > mean);
    // The view needs mip 0 near the camera: fine pages were streamed, not just the top.
    assert!(system.stats().uploaded_total > 10, "{:?}", system.stats());
    assert!(device.take_validation_errors().is_empty());
}

/// REND-42: the atlas shrinks under pressure and grows back on the GPU by copies, without a
/// wait, and samples the same as its twin after each resize.
#[test]
fn gpu_atlas_resizes_match_the_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let cooked = cook(1024, 1024, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let settings = VtSettings {
        pressure_recover_frames: 0,
        ..settings()
    };
    let mut system = VirtualTextureSystem::new(settings, header.format);
    let id = system.add(&header).unwrap();
    let mut gpu = VtGpu::new(&device, settings, header.format).unwrap();
    gpu.add(&device, id, &header).unwrap();
    let mut atlas = CpuAtlas::new(&settings, header.format);
    let mut source = ScriptedSource::new(0).with(0, cooked);
    let layout = system.layout(id).unwrap();
    let words = ask_mip(&layout, 0, 0);
    let mut queries = Vec::new();
    for j in 0..9 {
        for i in 0..9 {
            for lod in [0.0, 0.6, 1.5, 9.0] {
                queries.push([i as f32 / 8.0, j as f32 / 8.0 + 0.003, lod]);
            }
        }
    }
    let mut frame = 0;
    let mut sides = Vec::new();
    for level in [
        PressureLevel::Ok,
        PressureLevel::Critical,
        PressureLevel::Hard,
        PressureLevel::Ok,
    ] {
        system.on_memory_pressure(level);
        for _ in 0..4 {
            source.frame = frame;
            system.submit_feedback(frame, &words);
            let update = system.update(frame, &mut source);
            gpu.apply(&device, update).unwrap();
            atlas.apply(update);
            frame += 1;
        }
        assert_eq!(gpu.slots_per_side(), system.slots_per_side());
        assert_eq!(gpu.atlas_side(), system.atlas_side());
        sides.push(gpu.atlas_side());
        let got = probe(&device, &gpu, id, &queries);
        let mut worst = 0.0f32;
        for (q, g) in queries.iter().zip(&got) {
            let want = sample_lod(&system, &atlas, id, [q[0], q[1]], q[2]);
            for c in 0..4 {
                worst = worst.max((g[c] - want[c]).abs());
            }
        }
        println!(
            "{level:?}: atlas {} texels, {} resident, largest GPU and twin difference {worst}",
            gpu.atlas_side(),
            system.stats().resident
        );
        assert!(worst <= 2.0 / 255.0, "{level:?}: {worst}");
    }
    // 85 pages: critical keeps 7 a side (49 slots), hard 10 (100), and back to the full 2048.
    assert_eq!(sides, [2048, 7 * 136, 10 * 136, 2048]);
    assert_eq!(
        gpu.memory_bytes(),
        2048 * 2048 * 4 + 85 * 4 + euc_renderer_vt::VtParams::BYTES
    );
    assert!(device.take_validation_errors().is_empty());
}

/// REND-41: `vt_sample_footprint` through `vt_footprint`, two vec4s a query:
/// `(u, v, ddx)` and `(ddy, 0, 0)`.
const ANISO_PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> inputs: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> outputs: array<vec4<f32>>;
@group(1) @binding(0) var<uniform> vt: VtParams;
@group(1) @binding(1) var vt_table: texture_2d<u32>;
@group(1) @binding(2) var vt_atlas: texture_2d<f32>;
@group(1) @binding(3) var vt_samp: sampler;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let a = inputs[id.x * 2u];
    let b = inputs[id.x * 2u + 1u];
    let f = vt_footprint(vt, a.zw, b.xy);
    outputs[id.x] = vt_sample_footprint(vt, vt_table, vt_atlas, vt_samp, a.xy, f);
}
"#;

#[test]
fn gpu_anisotropic_sampling_matches_the_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    for desc in [unorm(), VtCookDesc::default()] {
        let cooked = cook(1024, 1024, &desc);
        let header = VtHeader::decode(&cooked).unwrap();
        let mut system = VirtualTextureSystem::new(settings(), header.format);
        let id = system.add(&header).unwrap();
        let mut gpu = VtGpu::new(&device, settings(), header.format).unwrap();
        gpu.add(&device, id, &header).unwrap();
        let mut atlas = CpuAtlas::new(&settings(), header.format);
        let mut source = ScriptedSource::new(0).with(0, cooked);
        // The top-left quarter of mip 0: footprints across its edge span resident and missing
        // pages.
        let mut words = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                words.extend(pack_feedback(id, 0, x, y));
            }
        }
        for frame in 0..4 {
            source.frame = frame;
            system.submit_feedback(frame, &words);
            let update = system.update(frame, &mut source);
            gpu.apply(&device, update).unwrap();
            atlas.apply(update);
        }
        let layout = system.layout(id).unwrap();
        let t = 1.0 / 1024.0;
        let derivatives = [
            ([1.0 * t, 0.0], [0.0, 1.0 * t]),
            ([1.3 * t, 0.0], [0.0, 7.6 * t]),
            ([9.0 * t, 0.4 * t], [0.0, 1.1 * t]),
            ([3.0 * t, 3.0 * t], [-0.5 * t, 0.5 * t]),
            ([0.7 * t, 0.2 * t], [2.0 * t, 30.0 * t]),
            ([20.0 * t, 0.0], [0.0, 2.5 * t]),
        ];
        let mut queries = Vec::new();
        for j in 0..9 {
            for i in 0..9 {
                for (ddx, ddy) in derivatives {
                    queries.push((
                        [i as f32 / 8.0 * 1.1 - 0.05, j as f32 / 8.0 + 0.003],
                        ddx,
                        ddy,
                    ));
                }
            }
        }
        let input: Vec<[f32; 4]> = queries
            .iter()
            .flat_map(|(uv, ddx, ddy)| [[uv[0], uv[1], ddx[0], ddx[1]], [ddy[0], ddy[1], 0.0, 0.0]])
            .collect();
        for anisotropy in [1, 4, 16] {
            gpu.set_anisotropy(&device, anisotropy).unwrap();
            assert_eq!(gpu.anisotropy(), anisotropy);
            let got = run_probe(&device, &gpu, id, ANISO_PROBE, &input, queries.len());
            let mut worst = 0.0f32;
            let mut taps = 0u32;
            for ((uv, ddx, ddy), g) in queries.iter().zip(&got) {
                let want = sample_grad(&system, &atlas, id, *uv, *ddx, *ddy, anisotropy);
                taps = taps.max(footprint(&layout, *ddx, *ddy, 0.0, anisotropy).taps);
                for c in 0..4 {
                    worst = worst.max((g[c] - want[c]).abs());
                }
            }
            println!(
                "{:?} anisotropy {anisotropy} (up to {taps} taps): largest GPU and twin difference {worst}",
                header.format
            );
            assert_eq!(taps, anisotropy);
            assert!(
                worst <= 2.0 / 255.0,
                "{:?} anisotropy {anisotropy}: the GPU differs from the twin by {worst}",
                header.format
            );
        }
    }
    assert!(device.take_validation_errors().is_empty());
}

/// The first feedback that lands for the test material's plane: draws feedback frame by frame
/// and collects without waiting.
fn landed_feedback(
    device: &Device,
    gpu: &VtGpu,
    id: VirtualTextureId,
    material: &VtTestMaterial,
    target: &mut FeedbackTarget,
) -> Vec<u32> {
    for frame in 0..200 {
        device.submit_with("vt feedback", |encoder| {
            material.draw_feedback(encoder, target, gpu.bind_group(id).unwrap());
            target.record_readback(encoder, frame).unwrap();
        });
        if let Some((_, words)) = target.collect(device).into_iter().next() {
            return words;
        }
    }
    panic!("feedback did not land within 200 frames");
}

#[test]
fn gpu_feedback_asks_for_the_minor_axis_level() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    let mut gpu = VtGpu::new(&device, settings(), header.format).unwrap();
    gpu.add(&device, id, &header).unwrap();
    let shaders = ShaderLibrary::new();
    let material = VtTestMaterial::new(
        &device,
        &shaders,
        gpu.bind_group_layout(),
        Format::Rgba8Unorm,
    )
    .unwrap();
    // A grazing view: 1 m up over a 64 m plane.
    material
        .set_plane(&device, &ground(1.0, 64.0, 1.0))
        .unwrap();
    let mut mean_mip = Vec::new();
    let mut pages = Vec::new();
    for anisotropy in [1, 8] {
        gpu.set_anisotropy(&device, anisotropy).unwrap();
        let mut target = FeedbackTarget::new(&device, 256, 256, 16).unwrap();
        let words = landed_feedback(&device, &gpu, id, &material, &mut target);
        let mips: Vec<f32> = words
            .as_chunks::<2>()
            .0
            .iter()
            .filter_map(|w| euc_renderer_vt::unpack_feedback(*w))
            .map(|k| f32::from(k.mip))
            .collect();
        assert!(!mips.is_empty());
        let mut asked = Vec::new();
        analyse_feedback(&words, &mut Vec::new(), &mut asked);
        mean_mip.push(mips.iter().sum::<f32>() / mips.len() as f32);
        pages.push(asked.len());
    }
    println!(
        "grazing plane feedback: mean mip {:.2} at anisotropy 1, {:.2} at 8; pages asked {} and {}",
        mean_mip[0], mean_mip[1], pages[0], pages[1]
    );
    assert!(
        mean_mip[1] + 1.0 < mean_mip[0],
        "anisotropy 8 asks for finer mips: {mean_mip:?}"
    );
    assert!(device.take_validation_errors().is_empty());
}

/// Mean taps a pixel of the test material's `ground(1, side, height)` plane in a `size`
/// square target under `anisotropy`, from the rays through pixel centres and their
/// neighbours (the derivatives the colour pass takes).
fn mean_taps(
    layout: &euc_renderer_vt::VtLayout,
    side: f32,
    height: f32,
    size: u32,
    anisotropy: u32,
) -> (f64, f64) {
    let h = side / 2.0;
    let eye = [0.0f32, -h + 0.5, height];
    let f = {
        let d = [-eye[0], -eye[1], -eye[2]];
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        [d[0] / l, d[1] / l, d[2] / l]
    };
    let s = {
        let c = [f[1], -f[0], 0.0f32];
        let l = (c[0] * c[0] + c[1] * c[1]).sqrt();
        [c[0] / l, c[1] / l, 0.0]
    };
    let u = [
        s[1] * f[2] - s[2] * f[1],
        s[2] * f[0] - s[0] * f[2],
        s[0] * f[1] - s[1] * f[0],
    ];
    let tan = (0.5f32).tan();
    let uv_at = |px: f32, py: f32| -> Option<[f32; 2]> {
        let x = px / size as f32 * 2.0 - 1.0;
        let y = 1.0 - py / size as f32 * 2.0;
        let d: [f32; 3] = std::array::from_fn(|i| f[i] + s[i] * x * tan + u[i] * y * tan);
        if d[2] >= 0.0 {
            return None;
        }
        let t = -eye[2] / d[2];
        let p = [eye[0] + d[0] * t, eye[1] + d[1] * t];
        let uv = [(p[0] + h) / side, (p[1] + h) / side];
        (uv[0] >= 0.0 && uv[0] <= 1.0 && uv[1] >= 0.0 && uv[1] <= 1.0).then_some(uv)
    };
    let (mut taps, mut pixels, mut grazing) = (0u64, 0u64, 0u64);
    for py in 0..size {
        for px in 0..size {
            let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
            let (Some(c), Some(r), Some(d)) =
                (uv_at(cx, cy), uv_at(cx + 1.0, cy), uv_at(cx, cy + 1.0))
            else {
                continue;
            };
            let ddx = [r[0] - c[0], r[1] - c[1]];
            let ddy = [d[0] - c[0], d[1] - c[1]];
            let fp = footprint(layout, ddx, ddy, 0.0, anisotropy);
            taps += u64::from(fp.taps);
            pixels += 1;
            grazing += u64::from(fp.taps > 1);
        }
    }
    (
        taps as f64 / pixels.max(1) as f64,
        grazing as f64 / pixels.max(1) as f64,
    )
}

/// REND-41's cost on the test scene: the test material's grazing plane, all pages resident,
/// drawn at anisotropy 1 and 8. Prints mean taps a pixel and the colour pass's time on this
/// adapter (lavapipe in CI, so a CPU's cost, not a GPU's).
#[test]
fn measure_vt_anisotropy_cost() {
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let cooked = cook(4096, 4096, &unorm());
    let header = VtHeader::decode(&cooked).unwrap();
    let settings = VtSettings {
        atlas_size: 8192,
        ..VtSettings::default()
    };
    let mut system = VirtualTextureSystem::new(settings, header.format);
    let id = system.add(&header).unwrap();
    let mut gpu = VtGpu::new(&device, settings, header.format).unwrap();
    gpu.add(&device, id, &header).unwrap();
    let mut source = ScriptedSource::new(0).with(0, cooked);
    let layout = header.layout;
    for frame in 0..48 {
        source.frame = frame;
        for m in 0..layout.mips() {
            system.submit_feedback(frame, &ask_mip(&layout, id.0, m));
        }
        let update = system.update(frame, &mut source);
        gpu.apply(&device, update).unwrap();
    }
    assert_eq!(system.stats().resident as u32, layout.page_count());
    let shaders = ShaderLibrary::new();
    let material = VtTestMaterial::new(
        &device,
        &shaders,
        gpu.bind_group_layout(),
        Format::Rgba8Unorm,
    )
    .unwrap();
    let (side, height, size) = (64.0, 1.0, 512);
    material
        .set_plane(&device, &ground(1.0, side, height))
        .unwrap();
    let color = device
        .create_texture(&TextureDesc::d2(
            "vt color",
            size,
            size,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let frames = 8;
    let mut times = Vec::new();
    for anisotropy in [1u32, 8] {
        gpu.set_anisotropy(&device, anisotropy).unwrap();
        // One frame to warm the pipeline, then the timed ones and a read that waits for them.
        let draw = |n: u32| {
            for _ in 0..n {
                device.submit_with("vt cost", |encoder| {
                    material.draw_color(encoder, color, [0.0; 4], gpu.bind_group(id).unwrap());
                });
            }
            device.read_texture_rgba8(color).unwrap()
        };
        draw(1);
        let start = std::time::Instant::now();
        draw(frames);
        let ms = start.elapsed().as_secs_f64() * 1e3 / f64::from(frames);
        let (taps, grazing) = mean_taps(&layout, side, height, size, anisotropy);
        println!(
            "anisotropy {anisotropy}: {taps:.2} taps a plane pixel ({:.0}% take more than one), \
             colour pass {ms:.2} ms a frame at {size}x{size}",
            grazing * 100.0
        );
        times.push((taps, ms));
    }
    assert!((times[0].0 - 1.0).abs() < 1e-9);
    assert!(
        times[1].0 > 1.5,
        "a grazing plane takes several taps: {times:?}"
    );
    assert!(device.take_validation_errors().is_empty());
}

/// Streams the top-left quarter of mip 0 of `cooked` (and the chain above it) into a system,
/// a GPU atlas on `device` and the twin's atlas, as `gpu_sampling_matches_the_twin` does.
fn stream_quarter(
    device: &Device,
    settings: VtSettings,
    cooked: Vec<u8>,
) -> (VirtualTextureSystem, VtGpu, CpuAtlas, VirtualTextureId) {
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings, header.format);
    let id = system.add(&header).unwrap();
    let mut gpu = VtGpu::new(device, settings, header.format).unwrap();
    system.set_atlas_format(gpu.atlas_page_format());
    gpu.add(device, id, &header).unwrap();
    let mut atlas = CpuAtlas::new(&settings, header.format);
    let mut source = ScriptedSource::new(0).with(0, cooked);
    let (px, py) = header.layout.pages(0);
    let mut words = Vec::new();
    for y in 0..py.div_ceil(2) {
        for x in 0..px.div_ceil(2) {
            words.extend(pack_feedback(id, 0, x, y));
        }
    }
    for frame in 0..4 {
        source.frame = frame;
        system.submit_feedback(frame, &words);
        let update = system.update(frame, &mut source);
        gpu.apply(device, update).unwrap();
        atlas.apply(update);
    }
    (system, gpu, atlas, id)
}

/// Sample points across the texture and past its edges, at levels from 0 past the top.
fn block_queries() -> Vec<[f32; 3]> {
    let mut queries = Vec::new();
    for j in 0..9 {
        for i in 0..9 {
            for lod in [0.0, 0.4, 1.0, 2.7, 9.0] {
                queries.push([i as f32 / 8.0 * 1.1 - 0.05, j as f32 / 8.0 + 0.003, lod]);
            }
        }
    }
    queries
}

/// The worst difference of `got` from `want`: absolute for 8-bit formats, relative to the
/// value (plus 1/1024) for HDR.
fn worst_difference(format: VtPageFormat, got: &[[f32; 4]], want: &[[f32; 4]]) -> f32 {
    let mut worst = 0.0f32;
    for (g, w) in got.iter().zip(want) {
        for c in 0..4 {
            let d = (g[c] - w[c]).abs();
            worst = worst.max(if format.is_hdr() {
                d / (w[c].abs() + 1.0 / 1024.0)
            } else {
                d
            });
        }
    }
    worst
}

fn block_cook(format: VtPageFormat) -> Vec<u8> {
    let desc = VtCookDesc {
        format,
        bc7_quality: Bc7Quality::Fast,
        ..VtCookDesc::default()
    };
    let jobs = JobSystem::new(4);
    if format.is_hdr() {
        cook_virtual_texture_hdr(256, 256, &hdr(256, 256), &desc, &jobs).unwrap()
    } else {
        cook_virtual_texture(512, 512, &smooth(512, 512), &desc, &jobs).unwrap()
    }
}

/// REND-40: block atlases on the GPU sample as the twin samples the decoded pages, with pages
/// missing (falling back along the chain), for every block format and RGBA16F. On an adapter
/// with BC the atlas holds the block format itself.
#[test]
fn gpu_block_pages_match_the_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let bc = device.caps().texture_compression_bc;
    for format in [
        VtPageFormat::Bc7Srgb,
        VtPageFormat::Bc7Unorm,
        VtPageFormat::Bc5Unorm,
        VtPageFormat::Bc6hUfloat,
        VtPageFormat::Rgba16Float,
        // APIPE-50c: transcoded where the device has no ETC2 (lavapipe), held as they are
        // where it has; RGB9E5 is core, so never transcoded.
        VtPageFormat::Etc2Rgba8Srgb,
        VtPageFormat::Etc2Rgba8Unorm,
        VtPageFormat::EacRg11Unorm,
        VtPageFormat::Rgb9e5Ufloat,
    ] {
        let (system, gpu, atlas, id) = stream_quarter(&device, settings(), block_cook(format));
        let family = device
            .caps()
            .supports(euc_renderer_vt::atlas_format(format));
        assert_eq!(gpu.transcodes(), format.is_block() && !family);
        assert!(system.stats().resident > 1);
        let queries = block_queries();
        let got = probe(&device, &gpu, id, &queries);
        let want: Vec<[f32; 4]> = queries
            .iter()
            .map(|q| sample_lod(&system, &atlas, id, [q[0], q[1]], q[2]))
            .collect();
        let worst = worst_difference(format, &got, &want);
        println!("{format:?} (BC on the adapter: {bc}): largest GPU and twin difference {worst}");
        let bound = if format.is_hdr() {
            1.0 / 256.0
        } else {
            2.0 / 255.0
        };
        assert!(
            worst <= bound,
            "{format:?}: the GPU differs from the twin by {worst}"
        );
    }
    assert!(device.take_validation_errors().is_empty());
}

/// REND-40: a device without BC holds block pages uncompressed, transcoding each as it lands,
/// and samples the same as a device with BC and as the twin.
#[test]
fn gpu_without_bc_transcodes_to_the_same_image() {
    let Some(with) = Device::headless_for_test() else {
        return;
    };
    let Some(without) = Device::for_test(Device::headless_with(&DeviceDesc {
        compressed_textures: false,
        ..DeviceDesc::for_test()
    })) else {
        return;
    };
    assert!(!without.caps().texture_compression_bc);
    for format in [
        VtPageFormat::Bc7Srgb,
        VtPageFormat::Bc5Unorm,
        VtPageFormat::Bc6hUfloat,
    ] {
        let cooked = block_cook(format);
        let (system, gpu, atlas, id) = stream_quarter(&without, settings(), cooked.clone());
        assert!(gpu.transcodes());
        assert_eq!(gpu.atlas_page_format(), format.uncompressed());
        assert_eq!(system.atlas_format(), format.uncompressed());
        assert_eq!(gpu.transcoded(), system.stats().uploaded_total);
        // Charged as the uncompressed atlas it holds.
        let side = system.atlas_side();
        assert_eq!(
            system.atlas_bytes(),
            format.uncompressed().image_bytes(side, side)
        );
        assert!(gpu.memory_bytes() > system.atlas_bytes());
        let queries = block_queries();
        let got = probe(&without, &gpu, id, &queries);
        let want: Vec<[f32; 4]> = queries
            .iter()
            .map(|q| sample_lod(&system, &atlas, id, [q[0], q[1]], q[2]))
            .collect();
        let twin = worst_difference(format, &got, &want);
        let (_, bc_gpu, _, bc_id) = stream_quarter(&with, settings(), cooked);
        let native = probe(&with, &bc_gpu, bc_id, &queries);
        let devices = worst_difference(format, &got, &native);
        println!("{format:?} transcoded: {twin} from the twin, {devices} from the BC device");
        let bound = if format.is_hdr() {
            1.0 / 256.0
        } else {
            2.0 / 255.0
        };
        assert!(
            twin <= bound && devices <= bound,
            "{format:?}: {twin} {devices}"
        );
    }
    assert!(with.take_validation_errors().is_empty());
    assert!(without.take_validation_errors().is_empty());
}

/// APIPE-50c: a device with ETC2 withheld holds ETC2 and EAC pages as RGBA8, transcoding each as
/// it lands, and samples as the twin and as the default device (which holds them as they are
/// where it has ETC2; lavapipe has none, so there both transcode).
#[test]
fn gpu_without_etc2_transcodes_to_the_same_image() {
    let Some(with) = Device::headless_for_test() else {
        return;
    };
    let Some(without) = Device::for_test(Device::headless_with(&DeviceDesc {
        etc2_textures: false,
        ..DeviceDesc::for_test()
    })) else {
        return;
    };
    assert!(!without.caps().texture_compression_etc2);
    for format in [
        VtPageFormat::Etc2Rgba8Srgb,
        VtPageFormat::Etc2Rgba8Unorm,
        VtPageFormat::EacRg11Unorm,
    ] {
        let cooked = block_cook(format);
        let (system, gpu, atlas, id) = stream_quarter(&without, settings(), cooked.clone());
        assert!(gpu.transcodes());
        assert_eq!(gpu.atlas_page_format(), format.uncompressed());
        assert_eq!(system.atlas_format(), format.uncompressed());
        assert_eq!(gpu.transcoded(), system.stats().uploaded_total);
        let queries = block_queries();
        let got = probe(&without, &gpu, id, &queries);
        let want: Vec<[f32; 4]> = queries
            .iter()
            .map(|q| sample_lod(&system, &atlas, id, [q[0], q[1]], q[2]))
            .collect();
        let twin = worst_difference(format, &got, &want);
        let (_, other_gpu, _, other_id) = stream_quarter(&with, settings(), cooked);
        let native = other_gpu.transcodes();
        let other = probe(&with, &other_gpu, other_id, &queries);
        let devices = worst_difference(format, &got, &other);
        println!(
            "{format:?} transcoded: {twin} from the twin, {devices} from the default device \
             (which transcodes: {native})"
        );
        assert!(
            twin <= 2.0 / 255.0 && devices <= 2.0 / 255.0,
            "{format:?}: {twin} {devices}"
        );
    }
    assert!(with.take_validation_errors().is_empty());
    assert!(without.take_validation_errors().is_empty());
}
