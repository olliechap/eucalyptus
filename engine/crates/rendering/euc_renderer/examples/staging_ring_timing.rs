//! Times one frame's uploads for RHI-06's acceptance measurement: the CPU time of
//! `Renderer::render` with every instance dirty each frame and many small `write_buffer` calls,
//! before the staging ring (02cfdb79) and with it (f78feb4d). The file builds unchanged at both
//! commits; `tools/rhi06-measure.sh` and `tools/rhi06-measure.ps1` copy it into a worktree of
//! each and run it.
//!
//! ```text
//! cargo run --release -p euc_renderer --example staging_ring_timing -- [options]
//! ```
//!
//! Options: `--frames N` timed frames (300), `--warmup N` untimed frames first (60),
//! `--instances N` cubes, every one moved each frame (10000), `--writes N` `write_buffer` calls a
//! frame (1000), `--write-bytes N` bytes per call, a multiple of 4 (64), `--size N` view width and
//! height in pixels (256, kept small so the GPU does not set the pace), `--backend
//! auto|vulkan|dx12|metal|gl` (auto, the engine's own pick).
//!
//! Each frame is three timed steps on the calling thread: `dirty` (`set_transform` on every
//! instance; CPU bookkeeping only, the same code at both commits), `writes` (the `write_buffer`
//! calls) and `render` (`Renderer::render`, which uploads the dirty instances and, with the ring,
//! flushes the frame's staged writes). `upload` is `writes + render`, the time the two commits
//! spend on the same uploads. The last line is `result: key=value ...`, medians and 90th
//! percentiles in milliseconds.

use std::time::Instant;

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, InstanceId, MaterialParams, MeshData, Renderer, RendererDesc, View,
    ViewId,
};
use euc_rhi::{BackendPreference, BufferDesc, BufferUsage, DeviceDesc, Instance};

struct Options {
    frames: usize,
    warmup: usize,
    instances: usize,
    writes: usize,
    write_bytes: usize,
    size: u32,
    backend: BackendPreference,
}

fn usage() -> ! {
    eprintln!(
        "usage: staging_ring_timing [--frames N] [--warmup N] [--instances N] [--writes N] \
         [--write-bytes N] [--size N] [--backend auto|vulkan|dx12|metal|gl]"
    );
    std::process::exit(2);
}

fn options() -> Options {
    let mut o = Options {
        frames: 300,
        warmup: 60,
        instances: 10_000,
        writes: 1000,
        write_bytes: 64,
        size: 256,
        backend: BackendPreference::Auto,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().unwrap_or_else(|| usage());
        let number = || value.parse::<usize>().unwrap_or_else(|_| usage());
        match arg.as_str() {
            "--frames" => o.frames = number().max(1),
            "--warmup" => o.warmup = number(),
            "--instances" => o.instances = number(),
            "--writes" => o.writes = number(),
            "--write-bytes" => o.write_bytes = number(),
            "--size" => o.size = u32::try_from(number()).unwrap_or_else(|_| usage()),
            "--backend" => {
                o.backend = match value.as_str() {
                    "auto" => BackendPreference::Auto,
                    "vulkan" => BackendPreference::Vulkan,
                    "dx12" => BackendPreference::Dx12,
                    "metal" => BackendPreference::Metal,
                    "gl" => BackendPreference::Gl,
                    _ => usage(),
                }
            }
            _ => usage(),
        }
    }
    if o.write_bytes == 0 || !o.write_bytes.is_multiple_of(4) {
        usage();
    }
    o
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// The grid position of instance `i` in frame `frame`: every instance moves every frame.
fn place(i: usize, frame: usize) -> WorldPos {
    let side = 100;
    let shift = (frame % 64) as f64 * 0.001;
    at(
        (i % side) as f64 * 0.25 - 12.5 + shift,
        0.0,
        -((i / side) as f64) * 0.25,
    )
}

/// The median and 90th percentile, in milliseconds.
fn stats(samples: &[f64]) -> (f64, f64) {
    let mut s = samples.to_vec();
    s.sort_by(f64::total_cmp);
    let pick = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
    (pick(0.5), pick(0.9))
}

fn main() {
    let o = options();
    let instance = Instance::new(&euc_rhi::InstanceDesc {
        backend: o.backend,
        ..euc_rhi::InstanceDesc::default()
    })
    .expect("an instance");
    let adapter = instance.best_adapter().expect("an adapter");
    let device = instance
        .create_device(adapter, &DeviceDesc::default())
        .expect("a device");
    let info = device.info();
    println!(
        "adapter: {} ({:?}, {:?}, driver {})",
        info.name, info.backend, info.device_type, info.driver_version
    );
    let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("a renderer");

    let (geometry, material) = {
        let scene = renderer.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("the cube");
        let geometry = scene
            .meshes_mut()
            .single(mesh)
            .expect("the cube's geometry");
        (geometry, scene.add_material(MaterialParams::default()))
    };
    let scale = Vec3::new(0.1, 0.1, 0.1);
    let ids: Vec<InstanceId> = (0..o.instances)
        .map(|i| {
            let mut desc = InstanceDesc::new(geometry, place(i, 0));
            desc.material = material;
            desc.scale = scale;
            renderer.scene_mut().spawn(desc).expect("spawn")
        })
        .collect();
    let target = device
        .create_buffer(&BufferDesc::new(
            "staging_ring_timing.writes",
            (o.writes.max(1) * o.write_bytes) as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))
        .expect("the write target");
    let view = View::perspective(ViewId(0), at(0.0, 6.0, 6.0), 1.0, o.size, o.size)
        .looking_at(at(0.0, 0.0, -12.0));
    let views = [view];

    let mut dirty = Vec::with_capacity(o.frames);
    let mut writes = Vec::with_capacity(o.frames);
    let mut render = Vec::with_capacity(o.frames);
    let mut upload = Vec::with_capacity(o.frames);
    let mut data = vec![0u8; o.write_bytes];
    let mut uploaded_bytes = 0;
    for frame in 1..=o.warmup + o.frames {
        let t0 = Instant::now();
        for (i, &id) in ids.iter().enumerate() {
            renderer
                .scene_mut()
                .set_transform(id, place(i, frame), Quat::IDENTITY, scale)
                .expect("set_transform");
        }
        let t1 = Instant::now();
        for w in 0..o.writes {
            data[0] = frame as u8;
            data[1] = w as u8;
            device
                .write_buffer(target, (w * o.write_bytes) as u64, &data)
                .expect("write_buffer");
        }
        let t2 = Instant::now();
        let report = renderer
            .render(&FrameInput {
                views: &views,
                time: frame as f32 / 60.0,
            })
            .expect("render");
        let t3 = Instant::now();
        if frame > o.warmup {
            let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1e3;
            dirty.push(ms(t0, t1));
            writes.push(ms(t1, t2));
            render.push(ms(t2, t3));
            upload.push(ms(t1, t3));
            uploaded_bytes = report.scene.uploaded_bytes;
        }
    }
    device.wait_idle().expect("wait_idle");
    let errors = device.take_validation_errors();
    for error in errors.iter().take(5) {
        eprintln!("validation: {error:?}");
    }

    let (dirty_med, dirty_p90) = stats(&dirty);
    let (writes_med, writes_p90) = stats(&writes);
    let (render_med, render_p90) = stats(&render);
    let (upload_med, upload_p90) = stats(&upload);
    println!(
        "result: frames={} instances={} writes={} write_bytes={} size={} scene_uploaded_bytes={} \
         validation_errors={} dirty_med_ms={dirty_med:.3} dirty_p90_ms={dirty_p90:.3} \
         writes_med_ms={writes_med:.3} writes_p90_ms={writes_p90:.3} \
         render_med_ms={render_med:.3} render_p90_ms={render_p90:.3} \
         upload_med_ms={upload_med:.3} upload_p90_ms={upload_p90:.3}",
        o.frames,
        o.instances,
        o.writes,
        o.write_bytes,
        o.size,
        uploaded_bytes,
        errors.len(),
    );
}
