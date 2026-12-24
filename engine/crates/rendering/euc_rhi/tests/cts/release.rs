//! Releasing pipelines (RHI-25): holds, release, binding a released handle, freeing only once
//! no recorded or in-flight command uses the pipeline, taking a released pipeline back, and a
//! hot-reload loop that leaves the cache flat.

use crate::target::*;
use crate::util::*;

/// Writes `value` to word 0 of the bound storage buffer.
fn writer_source(value: u32) -> String {
    format!(
        "@group(0) @binding(0) var<storage, read_write> out: array<u32>;\n\
         @compute @workgroup_size(1) fn main() {{ out[0] = {value}u; }}"
    )
}

fn writer_desc(library: &ShaderLibrary, layout: BindGroupLayout, value: u32) -> PipelineDesc {
    PipelineDesc::Compute(ComputePipelineDesc {
        label: format!("cts.release.{value}"),
        shader: library.stage(&writer_source(value), "main"),
        layouts: vec![layout],
        push_constant_bytes: 0,
    })
}

struct Rig {
    device: Device,
    library: ShaderLibrary,
    layout: BindGroupLayout,
    out: Buffer,
    group: BindGroup,
}

fn rig() -> Option<Rig> {
    let device = device()?;
    let library = ShaderLibrary::new();
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let out = storage(&device, 16);
    let group = group(&device, layout, vec![BindingResource::buffer(out)]);
    Some(Rig {
        device,
        library,
        layout,
        out,
        group,
    })
}

impl Rig {
    fn pipeline(&self, value: u32) -> PipelineHandle {
        ready(
            &self.device,
            &self.library,
            writer_desc(&self.library, self.layout, value),
        )
    }

    fn record(&self, encoder: &mut CommandEncoder, pipeline: PipelineHandle) {
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.release"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, self.group);
        encoder.dispatch(1, 1, 1);
        encoder.end_compute_pass();
    }

    fn word(&self) -> u32 {
        read_words(&self.device, self.out, 1)[0]
    }

    fn clear(&self) {
        self.device.write_buffer(self.out, 0, &[0; 16]).unwrap();
    }

    fn settle(&self) {
        self.device.wait_idle().unwrap();
        self.device.collect_garbage();
    }
}

#[test]
fn hot_reload_swaps_leave_pipelines_flat() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let mut current = rig.pipeline(1);
    let mut warm = None;
    for swap in 2..=101u32 {
        // Each swap is an edited shader: a new pipeline, drawn, then the old one let go
        // while the frame that used it may still be on the GPU.
        let next = rig.pipeline(swap);
        submit(device, |encoder| rig.record(encoder, next));
        cache.release(current);
        current = next;
        device.end_frame(u64::from(swap));
        if swap == 11 {
            rig.settle();
            warm = Some((
                device.memory_report().pipelines,
                cache.stats().shader_modules,
            ));
        }
    }
    rig.settle();
    let (pipelines, modules) = warm.unwrap();
    assert_eq!(device.memory_report().pipelines, pipelines);
    assert_eq!(cache.stats().shader_modules, modules);
    let stats = cache.stats();
    assert!(stats.freed >= 100, "{stats:?}");
    assert_eq!(stats.released, 0, "{stats:?}");
    assert_eq!(rig.word(), 101);
    no_errors(device);
}

#[test]
fn binding_a_released_handle_logs_one_error_and_skips_the_dispatch() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let pipeline = rig.pipeline(7);
    rig.clear();
    no_errors(device);
    cache.release(pipeline);
    assert_eq!(cache.status(pipeline), PipelineStatus::Failed);
    assert_eq!(cache.error(pipeline).as_deref(), Some("pipeline released"));
    let errors = errors_during(device, || {
        submit(device, |encoder| rig.record(encoder, pipeline));
    });
    assert_eq!(errors, 1);
    assert_eq!(error_kinds(device), [ValidationKind::InvalidHandle]);
    assert_eq!(rig.word(), 0, "the dispatch was skipped");
    // Freed, and its slot reused: the old handle never reaches the new pipeline.
    rig.settle();
    let other = rig.pipeline(8);
    assert_ne!(other, pipeline);
    assert_eq!(cache.status(pipeline), PipelineStatus::Failed);
    assert_eq!(cache.label(pipeline), None);
    assert_eq!(
        errors_during(device, || {
            submit(device, |encoder| rig.record(encoder, pipeline));
        }),
        1
    );
    assert_eq!(error_kinds(device), [ValidationKind::InvalidHandle]);
    assert_eq!(rig.word(), 0);
    submit(device, |encoder| rig.record(encoder, other));
    assert_eq!(rig.word(), 8);
    no_errors(device);
}

#[test]
fn a_recorded_list_keeps_its_pipeline_until_its_submit_completes() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let pipeline = rig.pipeline(21);
    let entries = cache.stats().entries;
    let mut encoder = device.encoder(QueueKind::Graphics);
    rig.record(&mut encoder, pipeline);
    let list = encoder.finish();
    cache.release(pipeline);
    // Not submitted yet: however long the GPU idles, the pipeline is not freed.
    rig.settle();
    assert_eq!(cache.stats().entries, entries);
    assert_eq!(cache.stats().released, 1);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
        .unwrap();
    assert_eq!(
        rig.word(),
        21,
        "the recorded dispatch ran with its pipeline"
    );
    rig.settle();
    assert_eq!(cache.stats().entries, entries - 1);
    assert_eq!(cache.stats().released, 0);
    no_errors(device);
}

#[test]
fn an_open_encoder_keeps_its_pipeline() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let pipeline = rig.pipeline(22);
    let entries = cache.stats().entries;
    let mut encoder = device.encoder(QueueKind::Graphics);
    rig.record(&mut encoder, pipeline);
    cache.release(pipeline);
    rig.settle();
    assert_eq!(cache.stats().entries, entries);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap();
    assert_eq!(rig.word(), 22);
    rig.settle();
    assert_eq!(cache.stats().entries, entries - 1);
    no_errors(device);
}

#[test]
fn a_dropped_list_gives_its_pipelines_back() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let pipeline = rig.pipeline(23);
    let entries = cache.stats().entries;
    let mut encoder = device.encoder(QueueKind::Graphics);
    rig.record(&mut encoder, pipeline);
    drop(encoder.finish());
    cache.release(pipeline);
    rig.settle();
    assert_eq!(cache.stats().entries, entries - 1);
    no_errors(device);
}

#[test]
fn holds_are_counted() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let first = rig.pipeline(31);
    let second = cache.get_or_create(&writer_desc(&rig.library, rig.layout, 31), &rig.library);
    assert_eq!(first, second);
    cache.release(first);
    rig.settle();
    assert_eq!(cache.status(first), PipelineStatus::Ready);
    submit(device, |encoder| rig.record(encoder, first));
    assert_eq!(rig.word(), 31);
    cache.release(second);
    assert_eq!(cache.status(first), PipelineStatus::Failed);
    no_errors(device);
}

#[test]
fn asking_again_takes_a_released_pipeline_back() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let pipeline = rig.pipeline(41);
    let stats = cache.stats();
    let mut encoder = device.encoder(QueueKind::Graphics);
    rig.record(&mut encoder, pipeline);
    cache.release(pipeline);
    assert_eq!(cache.stats().released, 1);
    let again = cache.get_or_create(&writer_desc(&rig.library, rig.layout, 41), &rig.library);
    assert_eq!(again, pipeline, "the same pipeline, not a new compile");
    assert_eq!(cache.status(again), PipelineStatus::Ready);
    assert_eq!(cache.stats().misses, stats.misses);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap();
    rig.settle();
    assert_eq!(cache.stats().entries, stats.entries);
    assert_eq!(cache.stats().released, 0);
    submit(device, |encoder| rig.record(encoder, again));
    assert_eq!(rig.word(), 41);
    no_errors(device);
}

#[test]
fn releasing_a_stale_handle_logs_one_error() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let pipeline = rig.pipeline(51);
    cache.release(pipeline);
    no_errors(device);
    assert_eq!(errors_during(device, || cache.release(pipeline)), 1);
    rig.settle();
    assert_eq!(errors_during(device, || cache.release(pipeline)), 1);
    assert_eq!(
        error_kinds(device),
        [ValidationKind::InvalidHandle, ValidationKind::InvalidHandle]
    );
}

#[test]
fn shared_shader_modules_outlive_one_pipeline() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let source = writer_source(61);
    let desc = |label: &str, push: u32| {
        PipelineDesc::Compute(ComputePipelineDesc {
            label: label.into(),
            shader: rig.library.stage(&source, "main"),
            layouts: vec![rig.layout],
            push_constant_bytes: push,
        })
    };
    let modules = cache.stats().shader_modules;
    let a = ready(device, &rig.library, desc("a", 0));
    assert_eq!(cache.stats().shader_modules, modules + 1);
    // Another layout of the same shader: a second pipeline on the same module.
    let other_layout = layout(device, &[BindingType::STORAGE_RW, BindingType::STORAGE_RW]);
    let b = ready(
        device,
        &rig.library,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: "b".into(),
            shader: rig.library.stage(&source, "main"),
            layouts: vec![other_layout],
            push_constant_bytes: 0,
        }),
    );
    assert_ne!(a, b);
    assert_eq!(cache.stats().shader_modules, modules + 1);
    cache.release(a);
    rig.settle();
    assert_eq!(cache.stats().shader_modules, modules + 1);
    cache.release(b);
    rig.settle();
    assert_eq!(cache.stats().shader_modules, modules);
    no_errors(device);
}

#[test]
fn a_pipeline_released_while_compiling_is_dropped_quietly() {
    let Some(rig) = rig() else { return };
    let device = &rig.device;
    let cache = device.pipeline_cache();
    let entries = cache.stats().entries;
    let handles: Vec<PipelineHandle> = (100..116)
        .map(|v| cache.get_or_create(&writer_desc(&rig.library, rig.layout, v), &rig.library))
        .collect();
    for handle in &handles {
        cache.release(*handle);
    }
    rig.settle();
    assert_eq!(cache.stats().entries, entries);
    // New pipelines reuse the slots; none of them is touched by a compile that finishes late.
    let fresh = rig.pipeline(200);
    for handle in &handles {
        assert_ne!(*handle, fresh);
    }
    submit(device, |encoder| rig.record(encoder, fresh));
    assert_eq!(rig.word(), 200);
    no_errors(device);
}
