//! What compute on the Vulkan backend promises beyond the shared suite (RHI-12a): dispatches ordered
//! against copies and each other with the layer's synchronisation checks on, bind groups and
//! pipelines that outlive the lists using them and no longer, descriptor pools that do not grow, and
//! every command the driver must not see refused with a message of the backend's own. On lavapipe
//! here; each test returns early without a Vulkan 1.3 adapter unless `EUC_REQUIRE_GPU=1`.

use euc_rhi::*;
use euc_rhi_vulkan::{CommandEncoder, Device, Instance};

const RW: BufferUsage = BufferUsage::STORAGE
    .union(BufferUsage::COPY_SRC)
    .union(BufferUsage::COPY_DST);

fn device() -> Option<Device> {
    let instance = Instance::new(&InstanceDesc {
        api_validation: true,
        ..InstanceDesc::default()
    })
    .unwrap();
    let Some(best) = instance.best_adapter() else {
        assert!(!gpu_required(), "{REQUIRE_GPU_VAR}=1 without an adapter");
        return None;
    };
    Some(
        instance
            .create_device(best, &DeviceDesc::for_test())
            .unwrap(),
    )
}

fn no_errors(device: &Device) {
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

/// The one error logged since the last take: its kind, and its text holds `text`.
#[track_caller]
fn one_error(device: &Device, kind: ValidationKind, text: &str) {
    let errors = device.take_validation_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].kind, kind, "{errors:?}");
    assert!(errors[0].message.contains(text), "{errors:?}");
}

fn words(device: &Device, values: &[u32]) -> Buffer {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    device
        .create_buffer_init(&BufferDesc::new("words", bytes.len() as u64, RW), &bytes)
        .unwrap()
}

fn read(device: &Device, buffer: Buffer, count: usize) -> Vec<u32> {
    let bytes = device.read_buffer(buffer, 0, count as u64 * 4).unwrap();
    let words = bytes.as_chunks::<4>().0.iter();
    words.map(|b| u32::from_le_bytes(*b)).collect()
}

fn layout(device: &Device, types: &[BindingType]) -> BindGroupLayout {
    let entry = |(i, ty): (usize, &BindingType)| {
        BindGroupLayoutEntry::new(i as u32, ShaderStages::COMPUTE, *ty)
    };
    let entries = types.iter().enumerate().map(entry).collect();
    device
        .create_bind_group_layout(&BindGroupLayoutDesc::new("compute", entries))
        .unwrap()
}

fn compute(source: &str, layouts: &[BindGroupLayout], push: u32) -> (ShaderLibrary, PipelineDesc) {
    let library = ShaderLibrary::new();
    let desc = PipelineDesc::Compute(ComputePipelineDesc {
        label: "compute".into(),
        shader: library.stage(source, "main"),
        layouts: layouts.to_vec(),
        push_constant_bytes: push,
    });
    (library, desc)
}

#[track_caller]
fn pipeline(
    device: &Device,
    source: &str,
    layouts: &[BindGroupLayout],
    push: u32,
) -> PipelineHandle {
    let (library, desc) = compute(source, layouts, push);
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(&desc, &library);
    assert_eq!(cache.error(handle), None);
    handle
}

/// Why `source` makes no pipeline.
#[track_caller]
fn refusal(device: &Device, source: &str, layouts: &[BindGroupLayout], push: u32) -> String {
    let (library, desc) = compute(source, layouts, push);
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(&desc, &library);
    let error = cache.error(handle).expect("the pipeline is refused");
    // Only the backend's own message is logged: the driver and the layer saw nothing.
    one_error(device, ValidationKind::Backend, &error);
    error
}

fn group(device: &Device, layout: BindGroupLayout, of: Vec<BindingResource>) -> BindGroup {
    device
        .create_bind_group(&BindGroupDesc::sequential("group", layout, of))
        .unwrap()
}

fn submit(device: &Device, encoder: CommandEncoder) {
    let queue = device.queue(encoder.queue());
    queue.submit(vec![encoder.finish()], &[], &[]).unwrap();
}

fn pass(encoder: &mut CommandEncoder, record: impl FnOnce(&mut CommandEncoder)) {
    encoder.begin_compute_pass(&ComputePassDesc::new("pass"));
    record(encoder);
    encoder.end_compute_pass();
}

/// `b[i] = b[i] * 3 + a[i] + n` over 16 words.
const MIX: &str = "
var<immediate> n: u32;
@group(0) @binding(0) var<storage, read> a: array<u32>;
@group(0) @binding(1) var<storage, read_write> b: array<u32>;
@compute @workgroup_size(16) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    b[id.x] = b[id.x] * 3u + a[id.x] + n;
}";
const MIXED: [BindingType; 2] = [BindingType::STORAGE_READ, BindingType::STORAGE_RW];

#[test]
fn random_dispatches_copies_and_clears_run_in_order() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &MIXED);
    let mix = pipeline(&device, MIX, &[layout], 4);
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut expected: Vec<Vec<u32>> = (0..4u32)
        .map(|b| (0..16).map(|i| b * 100 + i).collect())
        .collect();
    let buffers: Vec<Buffer> = expected.iter().map(|v| words(&device, v)).collect();
    let bind = |a: usize, b: usize| {
        let of = [buffers[a], buffers[b]]
            .map(BindingResource::buffer)
            .to_vec();
        BindGroupDesc::sequential("mix", layout, of)
    };
    for _ in 0..12 {
        let mut encoder = device.encoder(QueueKind::Graphics);
        for _ in 0..24 {
            let (a, b) = (next(4), next(4));
            match next(5) {
                0 | 1 if a != b => {
                    let n = next(1000) as u32;
                    // One pass or several: a dispatch waits for the last either way.
                    pass(&mut encoder, |encoder| {
                        encoder.set_pipeline(mix);
                        encoder.bind_transient(0, &bind(a, b));
                        for n in [n, n + 1] {
                            encoder.push_constants(&n.to_le_bytes());
                            encoder.dispatch(1, 1, 1);
                            let from = expected[a].clone();
                            for (b, a) in expected[b].iter_mut().zip(from) {
                                *b = b.wrapping_mul(3).wrapping_add(a).wrapping_add(n);
                            }
                        }
                    });
                }
                2 | 3 if a != b => {
                    let (from, to, len) = (next(8), next(8), 1 + next(8));
                    let bytes = |at: usize| at as u64 * 4;
                    encoder.copy_buffer(buffers[a], bytes(from), buffers[b], bytes(to), bytes(len));
                    let part = expected[a][from..from + len].to_vec();
                    expected[b][to..to + len].copy_from_slice(&part);
                }
                _ => {
                    encoder.clear_buffer(buffers[a], 16, Some(16));
                    expected[a][4..8].fill(0);
                }
            }
        }
        submit(&device, encoder);
    }
    for (buffer, expected) in buffers.iter().zip(&expected) {
        assert_eq!(&read(&device, *buffer, 16), expected);
    }
    no_errors(&device);
}

#[test]
fn images_move_between_stores_reads_and_copies() {
    let Some(device) = device() else { return };
    let storage = |access| BindingType::StorageTexture {
        format: Format::R32Uint,
        access,
        dimension: ViewDimension::D2,
    };
    let stores = layout(&device, &[storage(StorageAccess::WriteOnly)]);
    let loads = layout(
        &device,
        &[BindingType::TEXTURE_2D_UINT, BindingType::STORAGE_RW],
    );
    let fill = pipeline(
        &device,
        "@group(0) @binding(0) var image: texture_storage_2d<r32uint, write>;
         @compute @workgroup_size(4, 4) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
             textureStore(image, id.xy, vec4<u32>(id.x + id.y * 4u + 1u, 0u, 0u, 0u));
         }",
        &[stores],
        0,
    );
    let sum = pipeline(
        &device,
        "@group(0) @binding(0) var image: texture_2d<u32>;
         @group(0) @binding(1) var<storage, read_write> out: array<u32>;
         @compute @workgroup_size(4, 4) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
             out[id.x + id.y * 4u] += textureLoad(image, id.xy, 0).x;
         }",
        &[loads],
        0,
    );
    let usage = TextureUsage::STORAGE
        | TextureUsage::SAMPLED
        | TextureUsage::COPY_SRC
        | TextureUsage::COPY_DST;
    let image = |usage| {
        device
            .create_texture(&TextureDesc::d2("image", 4, 4, Format::R32Uint, usage))
            .unwrap()
    };
    // One that is stored to, and one that is only sampled: they are read in different layouts.
    let (drawn, copied) = (
        image(usage),
        image(TextureUsage::SAMPLED | TextureUsage::COPY_DST),
    );
    let out = words(&device, &[0; 16]);
    let mut encoder = device.encoder(QueueKind::Graphics);
    let load = |encoder: &mut CommandEncoder, from: Texture| {
        pass(encoder, |encoder| {
            encoder.set_pipeline(sum);
            let of = vec![BindingResource::Texture(from), BindingResource::buffer(out)];
            encoder.bind_transient(0, &BindGroupDesc::sequential("load", loads, of));
            encoder.dispatch(1, 1, 1);
        });
    };
    for _ in 0..2 {
        pass(&mut encoder, |encoder| {
            encoder.set_pipeline(fill);
            let of = vec![BindingResource::Texture(drawn)];
            encoder.bind_transient(0, &BindGroupDesc::sequential("fill", stores, of));
            encoder.dispatch(1, 1, 1);
        });
        load(&mut encoder, drawn);
        let whole = TextureRegion::full(4, 4);
        encoder.copy_texture(drawn, &whole, copied, &whole);
        load(&mut encoder, copied);
        load(&mut encoder, drawn);
    }
    submit(&device, encoder);
    let expected: Vec<u32> = (1..=16).map(|v| v * 6).collect();
    assert_eq!(read(&device, out, 16), expected);
    no_errors(&device);
}

#[test]
fn an_in_place_write_never_lands_under_a_dispatch_that_reads_the_buffer() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &MIXED);
    let mix = pipeline(&device, MIX, &[layout], 4);
    let source = device
        .create_buffer(
            &BufferDesc::new("in place", 64, RW).with_memory(MemoryLocation::DeviceUpload),
        )
        .unwrap();
    let out = words(&device, &[0; 16]);
    let of = [source, out].map(BindingResource::buffer).to_vec();
    let group = group(&device, layout, of);
    let mut expected = 0u32;
    for value in 1..=40u32 {
        let bytes: Vec<u8> = value.to_le_bytes().repeat(16);
        device.write_buffer(source, 0, &bytes).unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        pass(&mut encoder, |encoder| {
            encoder.set_pipeline(mix);
            encoder.set_bind_group(0, group);
            encoder.dispatch(1, 1, 1);
        });
        submit(&device, encoder);
        expected = expected.wrapping_mul(3).wrapping_add(value);
    }
    assert_eq!(read(&device, out, 16), [expected; 16]);
    no_errors(&device);
}

#[test]
fn a_group_and_pipeline_let_go_stay_until_their_list_is_done() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &MIXED);
    let mix = pipeline(&device, MIX, &[layout], 4);
    let (a, b) = (words(&device, &[5; 16]), words(&device, &[1; 16]));
    let of = || [a, b].map(BindingResource::buffer).to_vec();
    let record = |group| {
        let mut encoder = device.encoder(QueueKind::Graphics);
        pass(&mut encoder, |encoder| {
            encoder.set_pipeline(mix);
            encoder.set_bind_group(0, group);
            encoder.dispatch(1, 1, 1);
        });
        encoder.finish()
    };
    let settle = || {
        device.wait_idle().unwrap();
        device.collect_garbage();
        let report = device.memory_report();
        (report.bind_groups, report.pending_destroy, report.pipelines)
    };
    let kept = group(&device, layout, of());
    let (waits, dropped) = (record(kept), record(kept));
    device.destroy_bind_group(kept);
    device.pipeline_cache().release(mix);
    assert_eq!(settle(), (0, 1, 1), "two lists hold both");
    // New groups must not take the set the waiting lists name.
    let (c, d) = (words(&device, &[0; 16]), words(&device, &[0; 16]));
    for _ in 0..64 {
        group(
            &device,
            layout,
            [c, d].map(BindingResource::buffer).to_vec(),
        );
    }
    drop(dropped);
    assert_eq!(settle(), (64, 1, 1), "one list still holds both");
    let queue = device.queue(QueueKind::Graphics);
    queue.submit(vec![waits], &[], &[]).unwrap();
    assert_eq!(read(&device, b, 16), [8; 16]);
    assert_eq!(settle(), (64, 0, 0));
    no_errors(&device);
}

#[test]
fn a_group_with_a_destroyed_resource_is_never_bound() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &MIXED);
    let mix = pipeline(&device, MIX, &[layout], 4);
    let (a, b) = (words(&device, &[5; 16]), words(&device, &[1; 16]));
    let group = group(
        &device,
        layout,
        [a, b].map(BindingResource::buffer).to_vec(),
    );
    let record = || {
        let mut encoder = device.encoder(QueueKind::Graphics);
        pass(&mut encoder, |encoder| {
            encoder.set_pipeline(mix);
            encoder.set_bind_group(0, group);
            encoder.dispatch(1, 1, 1);
        });
        encoder.finish()
    };
    // Destroyed after the list was recorded: the list still runs, as on `wgpu` (RHI-12b).
    let list = record();
    device.destroy_buffer(a);
    let queue = device.queue(QueueKind::Graphics);
    queue.submit(vec![list], &[], &[]).unwrap();
    let mixed = read(&device, b, 16);
    assert_ne!(mixed, [1; 16]);
    no_errors(&device);
    // And before: the dispatch is skipped.
    device.wait_idle().unwrap();
    device.collect_garbage();
    let list = record();
    assert_eq!((list.stats().dispatches, list.stats().skipped), (0, 1));
    one_error(&device, ValidationKind::InvalidHandle, "was destroyed");
    queue.submit(vec![list], &[], &[]).unwrap();
    assert_eq!(read(&device, b, 16), mixed);
    no_errors(&device);
}

#[test]
fn descriptor_pools_grow_past_one_and_are_reused() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &MIXED);
    let mix = pipeline(&device, MIX, &[layout], 4);
    let (a, b) = (words(&device, &[1; 16]), words(&device, &[0; 16]));
    let desc = || {
        let of = [a, b].map(BindingResource::buffer).to_vec();
        BindGroupDesc::sequential("many", layout, of)
    };
    let mut expected = 0u32;
    for _ in 0..3 {
        // More groups than a pool holds, kept and for one pass.
        let groups: Vec<BindGroup> = (0..300)
            .map(|_| device.create_bind_group(&desc()).unwrap())
            .collect();
        let mut encoder = device.encoder(QueueKind::Graphics);
        pass(&mut encoder, |encoder| {
            encoder.set_pipeline(mix);
            for group in &groups {
                encoder.set_bind_group(0, *group);
                encoder.dispatch(1, 1, 1);
                encoder.bind_transient(0, &desc());
                encoder.dispatch(1, 1, 1);
                expected = expected.wrapping_mul(9).wrapping_add(4);
            }
        });
        submit(&device, encoder);
        for group in groups {
            device.destroy_bind_group(group);
        }
        device.wait_idle().unwrap();
        device.collect_garbage();
        assert_eq!(device.memory_report().pending_destroy, 0);
    }
    assert_eq!(read(&device, b, 16), [expected; 16]);
    no_errors(&device);
}

#[test]
fn push_constants_are_zero_until_set_and_kept_between_dispatches() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &MIXED);
    let mix = pipeline(&device, MIX, &[layout], 4);
    let (a, b) = (words(&device, &[0; 16]), words(&device, &[0; 16]));
    let group = group(
        &device,
        layout,
        [a, b].map(BindingResource::buffer).to_vec(),
    );
    let mut encoder = device.encoder(QueueKind::Graphics);
    for _ in 0..2 {
        pass(&mut encoder, |encoder| {
            encoder.set_pipeline(mix);
            encoder.set_bind_group(0, group);
            encoder.dispatch(1, 1, 1); // b * 3 + 0
            encoder.push_constants(&7u32.to_le_bytes());
            encoder.dispatch(1, 1, 1); // b * 3 + 7
            encoder.set_pipeline(mix);
            encoder.dispatch(1, 1, 1); // b * 3 + 7
        });
    }
    submit(&device, encoder);
    assert_eq!(read(&device, b, 16), [28 * 27 + 28; 16]);
    no_errors(&device);
}

#[test]
fn a_group_stays_bound_when_the_pipeline_changes_its_layout() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &MIXED);
    let mix = pipeline(&device, MIX, &[layout], 4);
    // Other push constants make another pipeline layout, which unbinds every Vulkan set.
    let plain = MIX
        .replace("var<immediate> n: u32;", "")
        .replace("+ n;", ";");
    let plain = pipeline(&device, &plain, &[layout], 0);
    let (a, b) = (words(&device, &[1; 16]), words(&device, &[0; 16]));
    let group = group(
        &device,
        layout,
        [a, b].map(BindingResource::buffer).to_vec(),
    );
    let mut encoder = device.encoder(QueueKind::Graphics);
    pass(&mut encoder, |encoder| {
        encoder.set_bind_group(0, group);
        for pipeline in [mix, plain, mix] {
            encoder.set_pipeline(pipeline);
            encoder.dispatch(1, 1, 1);
        }
    });
    submit(&device, encoder);
    assert_eq!(read(&device, b, 16), [13; 16]);
    no_errors(&device);
}

#[test]
fn a_group_destroyed_before_its_submit_waits_for_that_submit() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let slow = pipeline(
        &device,
        "@group(0) @binding(0) var<storage, read_write> b: array<u32>;
         @compute @workgroup_size(16) fn main(@builtin(local_invocation_id) id: vec3<u32>) {
             for (var i = 0u; i < 3000000u; i++) { b[id.x] = b[id.x] * 5u + i; }
         }",
        &[layout],
        0,
    );
    let b = words(&device, &[0; 16]);
    let group = group(&device, layout, vec![BindingResource::buffer(b)]);
    let mut encoder = device.encoder(QueueKind::Graphics);
    pass(&mut encoder, |encoder| {
        encoder.set_pipeline(slow);
        encoder.set_bind_group(0, group);
        encoder.dispatch(4, 1, 1);
    });
    let list = encoder.finish();
    device.wait_idle().unwrap();
    device.destroy_bind_group(group);
    let queue = device.queue(QueueKind::Graphics);
    let serial = queue.submit(vec![list], &[], &[]).unwrap();
    device.collect_garbage();
    let pending = device.memory_report().pending_destroy;
    assert!(device.completed_serial() < serial, "too quick to tell");
    assert_eq!(pending, 1, "the GPU still reads the group");
    device.wait_idle().unwrap();
    device.collect_garbage();
    assert_eq!(device.memory_report().pending_destroy, 0);
    no_errors(&device);
}

#[test]
fn a_shader_reaches_nothing_outside_the_range_it_was_given() {
    let Some(device) = device() else { return };
    let align = 256;
    let bytes: Vec<u8> = (0..align * 3).map(|i| (i / align) as u8 + 1).collect();
    let desc = BufferDesc::new("ranges", bytes.len() as u64, RW);
    let secret = device.create_buffer_init(&desc, &bytes).unwrap();
    let layout = layout(&device, &MIXED);
    let probe = pipeline(
        &device,
        "@group(0) @binding(0) var<storage, read> a: array<u32>;
         @group(0) @binding(1) var<storage, read_write> b: array<u32>;
         @compute @workgroup_size(16) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
             b[id.x + 1000u * (id.x / 8u)] = a[id.x * 40u];
         }",
        &[layout],
        0,
    );
    let out = words(&device, &[9; 16]);
    let of = vec![
        BindingResource::Buffer {
            buffer: secret,
            offset: align as u64,
            size: Some(16),
        },
        BindingResource::Buffer {
            buffer: out,
            offset: 0,
            size: Some(32),
        },
    ];
    let group = group(&device, layout, of);
    let mut encoder = device.encoder(QueueKind::Graphics);
    pass(&mut encoder, |encoder| {
        encoder.set_pipeline(probe);
        encoder.set_bind_group(0, group);
        encoder.dispatch(1, 1, 1);
    });
    submit(&device, encoder);
    let out = read(&device, out, 16);
    assert_eq!(out[..8], [0x0202_0202; 8], "only the range's own bytes");
    assert_eq!(out[8..], [9; 8], "a store past the range stays in it");
    no_errors(&device);
}

#[test]
fn what_a_dispatch_lacks_is_reported_and_the_driver_sees_nothing() {
    let Some(device) = device() else { return };
    let mixed = layout(&device, &MIXED);
    let single = layout(&device, &[BindingType::STORAGE_RW]);
    let mix = pipeline(&device, MIX, &[mixed], 4);
    let wide = pipeline(
        &device,
        "struct Wide { words: array<u32, 16> }
         @group(0) @binding(0) var<storage, read_write> b: Wide;
         @compute @workgroup_size(1) fn main() { b.words[0] = 1u; }",
        &[single],
        0,
    );
    let (a, b) = (words(&device, &[5; 16]), words(&device, &[1; 16]));
    let pair = |a, b| group(&device, mixed, [a, b].map(BindingResource::buffer).to_vec());
    let good = pair(a, b);
    let one = group(&device, single, vec![BindingResource::buffer(b)]);
    let small = BindingResource::Buffer {
        buffer: b,
        offset: 0,
        size: Some(60),
    };
    let small = group(&device, single, vec![small]);
    let both = pair(b, b);
    let check_kind = |kind, text: &str, record: &dyn Fn(&mut CommandEncoder)| {
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_compute_pass(&ComputePassDesc::new("bad"));
        record(&mut encoder);
        encoder.end_compute_pass();
        assert_eq!(encoder.stats().dispatches, 0);
        submit(&device, encoder);
        one_error(&device, kind, text);
    };
    let check = |text: &str, record: &dyn Fn(&mut CommandEncoder)| {
        check_kind(ValidationKind::EncoderState, text, record);
    };
    check("without a pipeline", &|e| e.dispatch(1, 1, 1));
    check("needs a bind group at 0", &|e| {
        e.set_pipeline(mix);
        e.dispatch(1, 1, 1);
    });
    check("another layout", &|e| {
        e.set_pipeline(mix);
        e.set_bind_group(0, one);
        e.dispatch(1, 1, 1);
    });
    check("the shader needs 64", &|e| {
        e.set_pipeline(wide);
        e.set_bind_group(0, small);
        e.dispatch(1, 1, 1);
    });
    check("written and used in another way", &|e| {
        e.set_pipeline(mix);
        e.set_bind_group(0, both);
        e.dispatch(1, 1, 1);
    });
    check("this adapter allows", &|e| {
        e.set_pipeline(mix);
        e.set_bind_group(0, good);
        e.dispatch(u32::MAX, 1, 1);
    });
    check("a pass has 8 groups", &|e| e.set_bind_group(8, good));
    check("without INDIRECT", &|e| e.dispatch_indirect(a, 0));
    check("copy_buffer inside a pass", &|e| {
        e.copy_buffer(a, 0, b, 0, 4)
    });
    check("clear_buffer inside a pass", &|e| {
        e.clear_buffer(b, 0, None)
    });
    check("barriers inside a pass", &|e| e.barriers(&[]));
    check("begin_compute_pass inside a pass", &|e| {
        e.begin_compute_pass(&ComputePassDesc::new("nested"));
    });
    let args = device
        .create_buffer(&BufferDesc::new("args", 16, BufferUsage::INDIRECT))
        .unwrap();
    for offset in [2, 8, u64::MAX - 3] {
        check("dispatch_indirect reads 12 bytes", &|e| {
            e.set_pipeline(mix);
            e.set_bind_group(0, good);
            e.dispatch_indirect(args, offset);
        });
    }
    device.destroy_buffer(args);
    check_kind(ValidationKind::InvalidHandle, "was destroyed", &|e| {
        e.set_pipeline(mix);
        e.set_bind_group(0, good);
        e.dispatch_indirect(args, 0);
    });
    assert_eq!(read(&device, b, 16), [1; 16]);
    no_errors(&device);
}

#[test]
fn groups_the_driver_must_not_see_are_refused() {
    let Some(device) = device() else { return };
    let refused = |ty: BindingType, resource: BindingResource, text: &str| {
        let layout = layout(&device, &[ty]);
        let desc = BindGroupDesc::sequential("bad", layout, vec![resource]);
        let err = device.create_bind_group(&desc).unwrap_err().to_string();
        assert!(err.contains(text), "{err}");
    };
    let buffer = |size, usage| {
        device
            .create_buffer(&BufferDesc::new("part", size, usage))
            .unwrap()
    };
    let part = |buffer, offset, size| BindingResource::Buffer {
        buffer,
        offset,
        size: Some(size),
    };
    let storage = buffer(1024, RW);
    let uniform = buffer(1 << 20, BufferUsage::UNIFORM);
    refused(BindingType::STORAGE_RW, part(uniform, 0, 16), "lacks");
    refused(BindingType::STORAGE_RW, part(storage, 1, 16), "multiple");
    refused(BindingType::STORAGE_RW, part(storage, 0, 0), "0 bytes");
    refused(
        BindingType::STORAGE_RW,
        part(storage, 0, 6),
        "multiple of 4",
    );
    refused(
        BindingType::STORAGE_RW,
        part(storage, u64::MAX - 255, 256),
        "of 1024",
    );
    refused(
        BindingType::UniformBuffer,
        part(uniform, 0, 1 << 20),
        "this adapter binds",
    );
    let texture = |format, usage, mips| {
        device
            .create_texture(&TextureDesc::d2("image", 8, 8, format, usage).with_mips(mips))
            .unwrap()
    };
    let sampled = texture(Format::Rgba8Unorm, TextureUsage::SAMPLED, 1);
    let target = texture(Format::Rgba8Unorm, TextureUsage::COLOR_TARGET, 1);
    let floats = texture(Format::R32Float, TextureUsage::SAMPLED, 1);
    let bind = BindingResource::Texture;
    refused(BindingType::TEXTURE_2D, bind(target), "lacks");
    refused(
        BindingType::TEXTURE_2D_UINT,
        bind(sampled),
        "does not read as",
    );
    refused(BindingType::DEPTH_2D, bind(sampled), "does not read as");
    if !device.caps().float32_filterable {
        refused(BindingType::TEXTURE_2D, bind(floats), "does not read as");
    }
    refused(BindingType::STORAGE_RW, bind(sampled), "the layout has");
    let cube = BindingType::SampledTexture {
        sample: SampleKind::Float { filterable: true },
        dimension: ViewDimension::Cube,
        multisampled: false,
    };
    refused(cube, bind(sampled), "is not the layout's Cube");
    let stored = |format| BindingType::StorageTexture {
        format,
        access: StorageAccess::WriteOnly,
        dimension: ViewDimension::D2,
    };
    let mips = texture(Format::Rgba8Unorm, TextureUsage::STORAGE, 2);
    let whole = device
        .create_texture_view(mips, &TextureViewDesc::default())
        .unwrap();
    refused(
        stored(Format::Rgba8Unorm),
        BindingResource::View(whole),
        "one mip",
    );
    refused(stored(Format::R32Uint), bind(mips), "is not the layout's");
    let sampler =
        |desc: SamplerDesc| BindingResource::Sampler(device.create_sampler(&desc).unwrap());
    let kind = BindingType::Sampler;
    refused(
        kind(SamplerKind::Comparison),
        sampler(SamplerDesc::linear("s")),
        "compares nothing",
    );
    refused(
        kind(SamplerKind::NonFiltering),
        sampler(SamplerDesc::linear("s")),
        "it filters",
    );
    // Layouts too.
    let mut entries =
        vec![BindGroupLayoutEntry::new(0, ShaderStages::COMPUTE, BindingType::STORAGE_RW); 2];
    for text in ["twice", "array"] {
        let desc = BindGroupLayoutDesc::new("bad", entries.clone());
        let err = device
            .create_bind_group_layout(&desc)
            .unwrap_err()
            .to_string();
        assert!(err.contains(text), "{err}");
        entries.truncate(1);
        entries[0].count = Some(4);
    }
    no_errors(&device);
}

#[test]
fn a_shader_that_does_not_fit_its_pipeline_says_why() {
    let Some(device) = device() else { return };
    let empty = "@compute @workgroup_size(1) fn main() {}";
    let error = refusal(&device, "\n\nfn main( {", &[], 0);
    assert!(error.contains("wgsl:3:"), "{error}");
    // Checked by the validator, not the parser.
    let source = "\n@group(0) @binding(0) var<uniform> loose: array<u32, 4>;
        @compute @workgroup_size(1) fn main() { _ = loose[0]; }";
    let error = refusal(&device, source, &[], 0);
    assert!(error.contains("wgsl:2:"), "{error}");
    let buffer = "@group(0) @binding(0) var<storage, read_write> b: array<u32>;
        @compute @workgroup_size(1) fn main() { b[0] = 1u; }";
    let error = refusal(
        &device,
        buffer,
        &[layout(&device, &[BindingType::STORAGE_READ])],
        0,
    );
    assert!(error.contains("b is group 0 binding 0"), "{error}");
    let hidden = BindGroupLayoutEntry::new(0, ShaderStages::FRAGMENT, BindingType::STORAGE_RW);
    let hidden = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new("hidden", vec![hidden]))
        .unwrap();
    let error = refusal(&device, buffer, &[hidden], 0);
    assert!(error.contains("hides"), "{error}");
    let error = refusal(&device, MIX, &[layout(&device, &MIXED)], 0);
    assert!(error.contains("takes 4 push-constant bytes"), "{error}");
    let error = refusal(&device, empty, &[], 132);
    assert!(error.contains("at most 128"), "{error}");
    let error = refusal(
        &device,
        "@compute @workgroup_size(16384) fn main() {}",
        &[],
        0,
    );
    assert!(error.contains("workgroup size"), "{error}");
    let sampled = [
        BindingType::TEXTURE_2D_UNFILTERED,
        BindingType::Sampler(SamplerKind::Filtering),
        BindingType::STORAGE_RW,
    ];
    let source = "@group(0) @binding(0) var t: texture_2d<f32>;
        @group(0) @binding(1) var s: sampler;
        @group(0) @binding(2) var<storage, read_write> b: array<vec4<f32>>;
        @compute @workgroup_size(1) fn main() {
            b[0] = textureSampleLevel(t, s, vec2<f32>(0.5), 0.0);
        }";
    let error = refusal(&device, source, &[layout(&device, &sampled)], 0);
    assert!(error.contains("a filtering sampler"), "{error}");
    let many = vec![layout(&device, &[BindingType::STORAGE_RW]); 9];
    let error = refusal(&device, empty, &many, 0);
    assert!(error.contains("9 bind group layouts"), "{error}");
    // An override takes its default, in a workgroup size too.
    let source = "override size: u32 = 4;
        @compute @workgroup_size(size) fn main() {}";
    pipeline(&device, source, &[], 0);
    no_errors(&device);
}

#[test]
fn an_index_past_a_binding_array_stays_in_it() {
    let Some(device) = device() else { return };
    if !device.caps().bindless {
        return;
    }
    let mut entries = vec![
        BindGroupLayoutEntry::new(0, ShaderStages::COMPUTE, BindingType::TEXTURE_2D_UINT),
        BindGroupLayoutEntry::new(1, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
    ];
    entries[0].count = Some(3);
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new("array", entries))
        .unwrap();
    let load = pipeline(
        &device,
        "enable wgpu_binding_array;
         @group(0) @binding(0) var images: binding_array<texture_2d<u32>>;
         @group(0) @binding(1) var<storage, read_write> out: array<u32>;
         @compute @workgroup_size(8) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
             out[id.x] = textureLoad(images[id.x], vec2<u32>(0u), 0).x;
         }",
        &[layout],
        0,
    );
    let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
    let image = |value: u32| {
        let desc = TextureDesc::d2("one", 1, 1, Format::R32Uint, usage);
        let texture = device.create_texture(&desc).unwrap();
        let region = TextureRegion::full(1, 1);
        device
            .write_texture(texture, &region, &value.to_le_bytes(), None)
            .unwrap();
        texture
    };
    let out = words(&device, &[0; 8]);
    let of = vec![
        BindingResource::TextureArray(vec![image(10), image(20), image(30)]),
        BindingResource::buffer(out),
    ];
    let group = group(&device, layout, of);
    let mut encoder = device.encoder(QueueKind::Graphics);
    pass(&mut encoder, |encoder| {
        encoder.set_pipeline(load);
        encoder.set_bind_group(0, group);
        encoder.dispatch(1, 1, 1);
    });
    submit(&device, encoder);
    assert_eq!(read(&device, out, 8), [10, 20, 30, 30, 30, 30, 30, 30]);
    no_errors(&device);
}

#[test]
fn a_texel_past_the_edge_reads_as_zero() {
    let Some(device) = device() else { return };
    let layout = layout(
        &device,
        &[BindingType::TEXTURE_2D_UINT, BindingType::STORAGE_RW],
    );
    let load = pipeline(
        &device,
        "@group(0) @binding(0) var image: texture_2d<u32>;
         @group(0) @binding(1) var<storage, read_write> out: array<u32>;
         @compute @workgroup_size(16) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
             out[id.x] = textureLoad(image, vec2<i32>(i32(id.x % 4u) - 1, 0), id.x / 4u % 2u).x;
         }",
        &[layout],
        0,
    );
    let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
    let desc = TextureDesc::d2("small", 2, 2, Format::R32Uint, usage).with_mips(2);
    let image = device.create_texture(&desc).unwrap();
    let bytes = 5u32.to_le_bytes().repeat(4);
    for (mip, size) in [(0, 2), (1, 1)] {
        let mut region = TextureRegion::full(size, size);
        region.mip = mip;
        let len = (size * size * 4) as usize;
        device
            .write_texture(image, &region, &bytes[..len], None)
            .unwrap();
    }
    let out = words(&device, &[9; 16]);
    let of = vec![
        BindingResource::Texture(image),
        BindingResource::buffer(out),
    ];
    let group = group(&device, layout, of);
    let mut encoder = device.encoder(QueueKind::Graphics);
    pass(&mut encoder, |encoder| {
        encoder.set_pipeline(load);
        encoder.set_bind_group(0, group);
        encoder.dispatch(1, 1, 1);
    });
    submit(&device, encoder);
    let expected = [[0, 5, 5, 0], [0, 5, 0, 0]].concat().repeat(2);
    assert_eq!(read(&device, out, 16), expected);
    no_errors(&device);
}

#[test]
fn second_destroys_report_and_views_of_one_part_share_an_object() {
    let Some(device) = device() else { return };
    let usage = TextureUsage::SAMPLED;
    let desc = TextureDesc::d2("image", 8, 8, Format::Rgba8Unorm, usage);
    let texture = device.create_texture(&desc).unwrap();
    let whole = TextureViewDesc::default();
    let views = [(); 2].map(|()| device.create_texture_view(texture, &whole).unwrap());
    assert_ne!(views[0], views[1]);
    device.destroy_texture_view(views[0]);
    assert_eq!(device.view_texture(views[0]), None);
    assert_eq!(device.view_texture(views[1]), Some(texture));
    let sampler = device.create_sampler(&SamplerDesc::linear("s")).unwrap();
    device.destroy_sampler(sampler);
    let layout = layout(&device, &[BindingType::TEXTURE_2D]);
    let bound = group(&device, layout, vec![BindingResource::View(views[1])]);
    device.destroy_bind_group(bound);
    no_errors(&device);
    let kind = ValidationKind::InvalidHandle;
    device.destroy_texture_view(views[0]);
    one_error(&device, kind, "destroy_texture_view");
    device.destroy_sampler(sampler);
    one_error(&device, kind, "destroy_sampler");
    device.destroy_bind_group(bound);
    one_error(&device, kind, "destroy_bind_group");
    device.destroy_texture(texture);
    let desc = BindGroupDesc::sequential("gone", layout, vec![BindingResource::View(views[1])]);
    assert!(matches!(
        device.create_bind_group(&desc),
        Err(RhiError::InvalidHandle(_))
    ));
    no_errors(&device);
}

#[test]
fn a_device_dropped_while_it_compiles_waits_for_the_compile() {
    for _ in 0..4 {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let cache = device.pipeline_cache();
        for n in 1..40u32 {
            let source = format!("@compute @workgroup_size({n}) fn main() {{}}");
            let desc = PipelineDesc::Compute(ComputePipelineDesc {
                label: "queued".into(),
                shader: library.stage(&source, "main"),
                layouts: Vec::new(),
                push_constant_bytes: 0,
            });
            cache.get_or_create(&desc, &library);
        }
        no_errors(&device);
        drop(device);
        // The cache's handle keeps the device, and its thread, until it goes too.
        assert!(cache.stats().entries == 39);
    }
}

#[test]
fn a_lost_device_frees_nothing_its_last_batch_may_use() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &MIXED);
    let mix = pipeline(&device, MIX, &[layout], 4);
    let (a, b) = (words(&device, &[5; 16]), words(&device, &[1; 16]));
    let group = group(
        &device,
        layout,
        [a, b].map(BindingResource::buffer).to_vec(),
    );
    let mut encoder = device.encoder(QueueKind::Graphics);
    pass(&mut encoder, |encoder| {
        encoder.set_pipeline(mix);
        encoder.set_bind_group(0, group);
        encoder.dispatch(1, 1, 1);
    });
    submit(&device, encoder);
    device.simulate_loss("test");
    device.destroy_bind_group(group);
    device.pipeline_cache().release(mix);
    device.collect_garbage();
    let report = device.memory_report();
    assert_eq!((report.pending_destroy, report.pipelines), (1, 1));
    // Recording and creating on it fail without a panic.
    let mut encoder = device.encoder(QueueKind::Graphics);
    pass(&mut encoder, |encoder| {
        encoder.set_pipeline(mix);
        let of = [a, b].map(BindingResource::buffer).to_vec();
        encoder.bind_transient(0, &BindGroupDesc::sequential("lost", layout, of));
        encoder.dispatch(1, 1, 1);
    });
    drop(encoder.finish());
    assert!(device.create_sampler(&SamplerDesc::linear("lost")).is_err());
}

#[test]
fn an_encoder_with_an_open_pass_outlives_its_device() {
    let Some(device) = device() else { return };
    let pipeline = pipeline(&device, "@compute @workgroup_size(1) fn main() {}", &[], 0);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.begin_compute_pass(&ComputePassDesc::new("open"));
    encoder.set_pipeline(pipeline);
    no_errors(&device);
    drop(device);
    // The encoder has the last hold on the device, and its pass one on the pipeline.
    drop(encoder);
}

#[test]
fn a_colour_texture_a_barrier_calls_depth_is_sampled_in_its_own_layout() {
    let Some(device) = device() else { return };
    let layout = layout(
        &device,
        &[BindingType::TEXTURE_2D_UINT, BindingType::STORAGE_RW],
    );
    let load = pipeline(
        &device,
        "@group(0) @binding(0) var image: texture_2d<u32>;
         @group(0) @binding(1) var<storage, read_write> out: array<u32>;
         @compute @workgroup_size(1) fn main() {
             out[0] = textureLoad(image, vec2<u32>(0u), 0).x;
         }",
        &[layout],
        0,
    );
    let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
    let desc = TextureDesc::d2("colour", 1, 1, Format::R32Uint, usage);
    let image = device.create_texture(&desc).unwrap();
    device
        .write_texture(image, &TextureRegion::full(1, 1), &7u32.to_le_bytes(), None)
        .unwrap();
    let out = words(&device, &[0]);
    let of = vec![
        BindingResource::Texture(image),
        BindingResource::buffer(out),
    ];
    let group = group(&device, layout, of);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[Barrier::Texture {
        texture: image,
        range: SubresourceRange::ALL,
        before: TextureState::CopyDst,
        after: TextureState::DepthRead,
        queue_transfer: None,
        split: SplitPhase::Full,
    }]);
    pass(&mut encoder, |encoder| {
        encoder.set_pipeline(load);
        encoder.set_bind_group(0, group);
        encoder.dispatch(1, 1, 1);
    });
    submit(&device, encoder);
    one_error(&device, ValidationKind::BarrierMismatch, "colour");
    assert_eq!(read(&device, out, 1), [7]);
    no_errors(&device);
}

#[test]
fn layouts_no_driver_need_take_are_refused() {
    let Some(device) = device() else { return };
    let refused = |entry: BindGroupLayoutEntry, text: &str| {
        let desc = BindGroupLayoutDesc::new("bad", vec![entry]);
        let err = device
            .create_bind_group_layout(&desc)
            .unwrap_err()
            .to_string();
        assert!(err.contains(text), "{err}");
        no_errors(&device);
    };
    let entry = |at, ty| BindGroupLayoutEntry::new(at, ShaderStages::COMPUTE, ty);
    for at in [1000, u32::MAX] {
        refused(entry(at, BindingType::STORAGE_RW), "are below 1000");
    }
    if device.caps().bindless {
        for count in [device.caps().max_bindless_resources + 1, u32::MAX] {
            let mut array = entry(0, BindingType::TEXTURE_2D);
            array.count = Some(count);
            refused(array, "is an array of");
        }
    }
    for access in [
        StorageAccess::ReadOnly,
        StorageAccess::WriteOnly,
        StorageAccess::ReadWrite,
    ] {
        let format = Format::Bgra8Unorm;
        let dimension = ViewDimension::D2;
        let ty = BindingType::StorageTexture {
            format,
            access,
            dimension,
        };
        refused(entry(0, ty), "no shader stores to Bgra8Unorm");
    }
    let last = BindGroupLayoutDesc::new("last", vec![entry(999, BindingType::STORAGE_RW)]);
    device.create_bind_group_layout(&last).unwrap();
    no_errors(&device);
}
