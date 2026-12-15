//! REND-56: a borrowed pass label and the device's retiring allocate nothing of the RHI's own.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.
//! - Recording passes labelled with names borrowed from strings made at run time (as the
//!   render graph's pass names are) allocates exactly what recording the same passes with
//!   literal labels does: the RHI copies no label. What remains is `wgpu`'s own per pass.
//! - `Device::collect_garbage` allocates nothing once warm, while it retires the staging ring's
//!   chunks every frame and frees a destroyed buffer: its lists are kept and cleared.
//! - The readback ring's submit, frame end and retire allocate nothing of its own once warm,
//!   while a read goes through it every frame: the chunks it maps, unmaps and destroys go
//!   through kept lists (REND-56 review: `sync_maps`, `take_chunks`). What remains is the read's
//!   own bytes and `wgpu`'s map callback.

use euc_memory::CountingAllocator;
use euc_rhi::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

const PASSES: usize = 16;
const LITERALS: [&str; PASSES] = [
    "alloc.p00",
    "alloc.p01",
    "alloc.p02",
    "alloc.p03",
    "alloc.p04",
    "alloc.p05",
    "alloc.p06",
    "alloc.p07",
    "alloc.p08",
    "alloc.p09",
    "alloc.p10",
    "alloc.p11",
    "alloc.p12",
    "alloc.p13",
    "alloc.p14",
    "alloc.p15",
];

/// Allocations while recording [`PASSES`] compute passes labelled from `labels`.
fn record(device: &Device, labels: &[&str]) -> u64 {
    let mut encoder = device.encoder(QueueKind::Graphics);
    let before = allocations();
    for label in labels {
        encoder.begin_compute_pass(&ComputePassDesc::new(*label));
        encoder.end_compute_pass();
    }
    let used = allocations() - before;
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .expect("submit");
    device.wait_idle().expect("idle");
    device.collect_garbage();
    used
}

fn buffer(device: &Device) -> Buffer {
    device
        .create_buffer(&BufferDesc::new(
            "alloc.retired",
            256,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))
        .expect("buffer")
}

/// What one frame destroys after its `end_frame`.
#[derive(Clone, Copy)]
enum Doomed {
    /// A sampler: freeing it is the RHI's own retire path and nothing of the backend's.
    Sampler,
    /// A buffer: freeing it also runs wgpu's buffer destroy, which allocates inside wgpu.
    Buffer,
}

/// One frame that uploads through the staging ring and destroys a resource; returns what its
/// `collect_garbage` allocated and how many items it freed.
fn retiring_frame(device: &Device, upload: Buffer, frame: u64, doomed: Doomed) -> (u64, usize) {
    device
        .write_buffer(upload, 0, &[frame as u8; 256])
        .expect("write");
    let encoder = device.encoder(QueueKind::Graphics);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .expect("submit");
    // `end_frame` collects what is already finished, so the buffer is destroyed after it and
    // one more submit follows: the measured `collect_garbage` below is the one that frees it.
    device.end_frame(frame);
    match doomed {
        Doomed::Sampler => {
            let sampler = device
                .create_sampler(&SamplerDesc::linear("alloc.retired"))
                .expect("sampler");
            device.destroy_sampler(sampler);
        }
        Doomed::Buffer => device.destroy_buffer(buffer(device)),
    }
    let encoder = device.encoder(QueueKind::Graphics);
    let serial = device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .expect("submit");
    // Polled, not `wait_idle`, which collects itself.
    for _ in 0..10_000 {
        device.poll();
        if device.completed_serial() >= serial {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        device.completed_serial() >= serial,
        "the GPU finished the frame"
    );
    let before = allocations();
    let freed = device.collect_garbage();
    (allocations() - before, freed)
}

/// What one frame with a read through the readback ring allocates: (its submit and
/// `end_frame`, taking the read, the `collect_garbage` after it).
fn readback_frame(device: &Device, source: Buffer, frame: u64) -> (u64, u64, u64) {
    let mut read = device.read_buffer_async(source, 0, 256).expect("read");
    let encoder = device.encoder(QueueKind::Graphics);
    let lists = vec![encoder.finish()];
    let submitted = allocations();
    let serial = device
        .queue(QueueKind::Graphics)
        .submit(lists, &[], &[])
        .expect("submit");
    device.end_frame(frame);
    let submit = allocations() - submitted;
    let mut taken = 0;
    for _ in 0..10_000 {
        device.poll();
        let at = allocations();
        if let Some(bytes) = read.try_take() {
            taken = allocations() - at;
            assert_eq!(bytes.expect("bytes").len(), 256);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    drop(read);
    // A read can be ready before the device has seen its submit finish.
    for _ in 0..10_000 {
        if device.completed_serial() >= serial {
            break;
        }
        device.poll();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        device.completed_serial() >= serial,
        "the GPU finished the frame"
    );
    let at = allocations();
    device.collect_garbage();
    (submit, taken, allocations() - at)
}

fn main() {
    let Some(device) = Device::headless_for_test() else {
        println!("label_retire_alloc: no adapter, skipped");
        return;
    };
    let owned: Vec<String> = (0..PASSES).map(|i| format!("alloc.p{i:02}")).collect();
    let borrowed: Vec<&str> = owned.iter().map(String::as_str).collect();
    for _ in 0..8 {
        record(&device, &LITERALS);
        record(&device, &borrowed);
    }
    let literal: Vec<u64> = (0..8).map(|_| record(&device, &LITERALS)).collect();
    let runtime: Vec<u64> = (0..8).map(|_| record(&device, &borrowed)).collect();
    println!(
        "label_retire_alloc: recording {PASSES} compute passes allocates {literal:?} with \
         literal labels and {runtime:?} with borrowed run-time labels"
    );
    assert_eq!(
        literal.iter().min(),
        runtime.iter().min(),
        "a borrowed label costs what a literal one does: the RHI copies no label"
    );

    let upload = buffer(&device);
    for frame in 0..16 {
        retiring_frame(&device, upload, 2 * frame, Doomed::Sampler);
        retiring_frame(&device, upload, 2 * frame + 1, Doomed::Buffer);
    }
    let steady: Vec<(u64, usize)> = (32..48)
        .map(|frame| retiring_frame(&device, upload, frame, Doomed::Sampler))
        .collect();
    let buffers: Vec<(u64, usize)> = (48..52)
        .map(|frame| retiring_frame(&device, upload, frame, Doomed::Buffer))
        .collect();
    println!(
        "label_retire_alloc: collect_garbage per frame (allocations, freed): {steady:?}; \
         freeing a buffer, wgpu's destroy included: {buffers:?}"
    );
    assert!(
        buffers.iter().all(|&(_, freed)| freed > 0),
        "every buffer frame retires its buffer: {buffers:?}"
    );
    assert!(
        steady.iter().all(|&(_, freed)| freed > 0),
        "every frame retires something: {steady:?}"
    );
    assert!(
        steady.iter().all(|&(allocated, _)| allocated == 0),
        "retiring allocates nothing once warm: {steady:?}"
    );

    let source = device
        .create_buffer(&BufferDesc::new(
            "alloc.read",
            256,
            BufferUsage::STORAGE | BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
        ))
        .expect("buffer");
    for frame in 52..84 {
        readback_frame(&device, source, frame);
    }
    let reads: Vec<(u64, u64, u64)> = (84..100)
        .map(|frame| readback_frame(&device, source, frame))
        .collect();
    println!(
        "label_retire_alloc: a frame with one read (submit and end_frame, try_take, \
         collect_garbage): {reads:?}"
    );
    assert!(
        reads.iter().all(|&(_, taken, _)| taken == 1),
        "taking a read allocates its bytes and nothing else (its unmap list is kept): {reads:?}"
    );
    assert!(
        reads.iter().all(|&(_, _, collect)| collect == 0),
        "retiring the readback ring allocates nothing once warm: {reads:?}"
    );
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}
