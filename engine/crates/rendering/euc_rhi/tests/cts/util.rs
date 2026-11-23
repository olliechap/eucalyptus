//! Shared helpers for the conformance suite: the adapter-or-skip device, buffers, readback,
//! WGSL pipelines built through the public cache, and temporary directories.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use euc_rhi::*;

/// How long a test waits for the GPU or a background compile before it calls it a failure.
pub const WAIT: Duration = Duration::from_secs(60);

/// Rounds of poll and wait for idle a readback gets to land, as `tests/gpu.rs` bounds its own
/// (RHI-29): a read lands once the GPU is idle, so a few rounds are plenty and a read that
/// never lands fails instead of hanging.
pub const READBACK_ROUNDS: usize = 8;

/// Polls `try_take` until it gives a value, waiting for idle between tries, at most
/// [`READBACK_ROUNDS`] times; panics naming `what` and the bound if it never does.
pub fn until_landed<T>(device: &Device, what: &str, mut try_take: impl FnMut() -> Option<T>) -> T {
    for _ in 0..READBACK_ROUNDS {
        device.poll();
        if let Some(value) = try_take() {
            return value;
        }
        device.wait_idle().unwrap();
    }
    device.poll();
    if let Some(value) = try_take() {
        return value;
    }
    panic!("{what} did not land after {READBACK_ROUNDS} waits for idle")
}

/// A headless device, or `None` when the machine has no adapter (the test then passes).
pub fn device() -> Option<Device> {
    device_with(&DeviceDesc::default())
}

/// A headless device from `desc`, or `None` without an adapter.
pub fn device_with(desc: &DeviceDesc) -> Option<Device> {
    match Device::headless_with(desc) {
        Ok(device) => Some(device),
        Err(RhiError::NoAdapter) => None,
        Err(err) => panic!("device: {err}"),
    }
}

/// A device on the given staging backing.
pub fn device_on(backing: StagingBacking) -> Option<Device> {
    device_with(&DeviceDesc {
        staging: StagingDesc {
            backing,
            ..StagingDesc::default()
        },
        ..DeviceDesc::default()
    })
}

/// The usage every readable test buffer gets.
pub const RW: BufferUsage = BufferUsage::STORAGE
    .union(BufferUsage::COPY_SRC)
    .union(BufferUsage::COPY_DST);

/// A storage buffer the CPU can write and read back.
pub fn storage(device: &Device, size: u64) -> Buffer {
    device
        .create_buffer(&BufferDesc::new("cts.storage", size, RW))
        .unwrap()
}

pub fn buffer(device: &Device, size: u64, usage: BufferUsage) -> Buffer {
    device
        .create_buffer(&BufferDesc::new("cts.buffer", size, usage))
        .unwrap()
}

/// A buffer created holding `bytes`.
pub fn init(device: &Device, usage: BufferUsage, bytes: &[u8]) -> Buffer {
    device
        .create_buffer_init(
            &BufferDesc::new("cts.init", bytes.len() as u64, usage),
            bytes,
        )
        .unwrap()
}

pub fn u32_bytes(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn i32_bytes(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn u16_bytes(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

pub fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

/// `count` words of `buffer` from its start.
pub fn read_words(device: &Device, buffer: Buffer, count: u64) -> Vec<u32> {
    words(&device.read_buffer(buffer, 0, count * 4).unwrap())
}

pub fn no_errors(device: &Device) {
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

/// The kinds of the validation errors logged since the last take.
pub fn error_kinds(device: &Device) -> Vec<ValidationKind> {
    device
        .take_validation_errors()
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

/// Runs `f` and returns how many validation errors it logged.
pub fn errors_during(device: &Device, f: impl FnOnce()) -> u64 {
    let before = device.validation_error_count();
    f();
    device.validation_error_count() - before
}

/// Records `f` into one list and submits it on the graphics queue.
pub fn submit(device: &Device, f: impl FnOnce(&mut CommandEncoder)) -> u64 {
    let mut encoder = device.encoder(QueueKind::Graphics);
    f(&mut encoder);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap()
}

/// Compiles `desc` on the caller and checks it is ready.
pub fn ready(device: &Device, library: &ShaderLibrary, desc: PipelineDesc) -> PipelineHandle {
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(&desc, library);
    assert_eq!(
        cache.status(handle),
        PipelineStatus::Ready,
        "{:?}",
        cache.error(handle)
    );
    handle
}

/// A ready compute pipeline running `main` of `source`.
pub fn compute(
    device: &Device,
    library: &ShaderLibrary,
    source: &str,
    layouts: Vec<BindGroupLayout>,
) -> PipelineHandle {
    ready(
        device,
        library,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: "cts.compute".into(),
            shader: library.stage(source, "main"),
            layouts,
            push_constant_bytes: 0,
        }),
    )
}

/// A layout of compute-visible bindings numbered 0, 1, 2...
pub fn layout(device: &Device, types: &[BindingType]) -> BindGroupLayout {
    layout_for(device, ShaderStages::COMPUTE, types)
}

pub fn layout_for(device: &Device, stages: ShaderStages, types: &[BindingType]) -> BindGroupLayout {
    let entries = types
        .iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
        .collect();
    device
        .create_bind_group_layout(&BindGroupLayoutDesc::new("cts.layout", entries))
        .unwrap()
}

pub fn group(
    device: &Device,
    layout: BindGroupLayout,
    resources: Vec<BindingResource>,
) -> BindGroup {
    device
        .create_bind_group(&BindGroupDesc::sequential("cts.group", layout, resources))
        .unwrap()
}

/// Dispatches `pipeline` once with `groups` bound in order.
pub fn dispatch(device: &Device, pipeline: PipelineHandle, groups: &[BindGroup], size: [u32; 3]) {
    submit(device, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.dispatch"));
        encoder.set_pipeline(pipeline);
        for (i, group) in groups.iter().enumerate() {
            encoder.set_bind_group(i as u32, *group);
        }
        encoder.dispatch(size[0], size[1], size[2]);
        encoder.end_compute_pass();
    });
}

/// A render target the CPU can read back.
pub fn target(device: &Device, width: u32, height: u32, format: Format) -> Texture {
    device
        .create_texture(&TextureDesc::d2(
            "cts.target",
            width,
            height,
            format,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC | TextureUsage::COPY_DST,
        ))
        .unwrap()
}

/// Clears `texture` (as a colour target) to `color`.
pub fn clear(device: &Device, texture: impl Into<ViewRef>, color: [f64; 4]) {
    let target = texture.into();
    submit(device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.clear".into(),
            color: vec![ColorAttachment::clear(target, color)],
            ..RenderPassDesc::default()
        });
        encoder.end_render_pass();
    });
}

/// The RGBA bytes of pixel `(x, y)` in a tightly packed RGBA8 image `width` wide.
pub fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

/// A WGSL float literal.
pub fn lit(value: f32) -> String {
    format!("{value:?}")
}

/// A full-screen triangle at depth `z` whose fragments are `color`.
pub fn fullscreen_source(color: [f32; 4], z: f32) -> String {
    format!(
        "@vertex fn vs(@builtin(vertex_index) v: u32) -> @builtin(position) vec4<f32> {{\n\
         let x = f32(i32(v & 1u) * 4 - 1);\n\
         let y = f32(i32(v >> 1u) * 4 - 1);\n\
         return vec4<f32>(x, y, {z}, 1.0);\n\
         }}\n\
         @fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>({r}, {g}, {b}, {a}); }}\n",
        z = lit(z),
        r = lit(color[0]),
        g = lit(color[1]),
        b = lit(color[2]),
        a = lit(color[3]),
    )
}

/// A graphics description for [`fullscreen_source`], one `format` target, no depth.
pub fn fullscreen_desc(
    library: &ShaderLibrary,
    color: [f32; 4],
    z: f32,
    format: Format,
) -> GraphicsPipelineDesc {
    let source = fullscreen_source(color, z);
    let mut desc = GraphicsPipelineDesc::new("cts.fullscreen", library.stage(&source, "vs"));
    desc.fragment = Some(library.stage(&source, "fs"));
    desc.color_targets = vec![ColorTarget::new(format)];
    desc
}

/// Draws a full-screen triangle of `color` into `target` with `pipeline`, loading what was there.
pub fn draw_fullscreen(device: &Device, pipeline: PipelineHandle, target: Texture) {
    submit(device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.fullscreen".into(),
            color: vec![ColorAttachment::load(target)],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(pipeline);
        encoder.draw(3, 1, 0, 0);
        encoder.end_render_pass();
    });
}

/// Points on an 8×8 target: vertex `v` of instance `i` lights pixel `(v, i)` white.
pub const POINTS: &str = r#"
@vertex fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = (f32(v) + 0.5) / 4.0 - 1.0;
    let y = 1.0 - (f32(i) + 0.5) / 4.0;
    return vec4<f32>(x, y, 0.5, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0, 1.0, 1.0, 1.0); }
"#;

/// A point-list pipeline for [`POINTS`] into `Rgba8Unorm`.
pub fn points_pipeline(device: &Device, library: &ShaderLibrary) -> PipelineHandle {
    let mut desc = GraphicsPipelineDesc::new("cts.points", library.stage(POINTS, "vs"));
    desc.fragment = Some(library.stage(POINTS, "fs"));
    desc.raster.topology = PrimitiveTopology::PointList;
    desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    ready(device, library, PipelineDesc::Graphics(desc))
}

/// Records `draw` into a cleared 8×8 target with the points pipeline and returns the lit pixels.
pub fn lit_points(
    device: &Device,
    library: &ShaderLibrary,
    draw: impl FnOnce(&mut CommandEncoder),
) -> Vec<(u32, u32)> {
    let pipeline = points_pipeline(device, library);
    let target = target(device, 8, 8, Format::Rgba8Unorm);
    submit(device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.points".into(),
            color: vec![ColorAttachment::clear(target, [0.0, 0.0, 0.0, 1.0])],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(pipeline);
        draw(encoder);
        encoder.end_render_pass();
    });
    let rgba = device.read_texture_rgba8(target).unwrap();
    let mut lit = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            if pixel(&rgba, 8, x, y)[0] == 255 {
                lit.push((x, y));
            }
        }
    }
    lit
}

/// Every pixel in `xs × ys`, row by row.
pub fn grid(xs: std::ops::Range<u32>, ys: std::ops::Range<u32>) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for y in ys {
        for x in xs.clone() {
            out.push((x, y));
        }
    }
    out
}

/// A directory under the system temp folder, removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("euc_rhi_cts_{name}_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The pipeline cache file inside the directory.
    pub fn cache_file(&self) -> PathBuf {
        self.0.join(euc_rhi::settings::PSO_CACHE_FILE)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// FNV-1a 64 over `bytes`, as the docs name it.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// xorshift64*, for deterministic data.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}
