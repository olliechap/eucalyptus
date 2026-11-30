//! Transient heaps, placed resources and the aliasing rule, and the memory budget (RHI-10b):
//! what every backend promises, whether it shares the memory (a native backend) or makes each
//! placed resource a dedicated one (`wgpu`).

use crate::target::*;

use crate::util::*;

const MIB: u64 = 1 << 20;

fn placed_buffer(device: &Device, heap: TransientHeap, offset: u64, size: u64) -> Buffer {
    device
        .place_buffer(heap, offset, &BufferDesc::new("cts.placed", size, RW))
        .unwrap()
}

/// A barrier that uses `buffer`, as the render graph records before each use.
fn use_of(buffer: Buffer) -> Barrier {
    Barrier::Buffer {
        buffer,
        before: AccessScope::SHADER_WRITE,
        after: AccessScope::SHADER_READ,
        queue_transfer: None,
    }
}

fn aliasing_errors(device: &Device) -> usize {
    device
        .take_validation_errors()
        .iter()
        .filter(|e| e.kind == ValidationKind::Aliasing)
        .count()
}

#[test]
fn aliasing_has_a_stable_code() {
    assert_eq!(ValidationKind::Aliasing.code(), 10);
}

#[test]
fn transient_heaps_round_up_and_report_their_size() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(1).unwrap();
    let size = device.transient_heap_size(heap).unwrap();
    assert!(
        size >= 1 && size.is_multiple_of(PLACEMENT_ALIGNMENT),
        "{size}"
    );
    assert!(device.create_transient_heap(0).is_err());
    assert!(device.create_transient_heap(u64::MAX).is_err());
    device.destroy_transient_heap(heap);
    assert_eq!(device.transient_heap_size(heap), None);
    no_errors(&device);
}

#[test]
fn placements_are_aligned_and_cover_the_resource() {
    let Some(device) = device() else { return };
    let desc = BufferDesc::new("cts.placement", 1000, RW);
    let buffer = device.buffer_placement(&desc).unwrap();
    assert!(buffer.size >= 1000 && buffer.alignment.is_power_of_two());
    let texture = device
        .texture_placement(&TextureDesc::d2(
            "cts.placement",
            64,
            64,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED,
        ))
        .unwrap();
    assert!(texture.size >= 64 * 64 * 4 && texture.alignment.is_power_of_two());
}

#[test]
fn placed_resources_must_be_aligned_and_inside_their_heap() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(MIB).unwrap();
    let size = device.transient_heap_size(heap).unwrap();
    let desc = BufferDesc::new("cts.placed", 4096, RW);
    let placement = device.buffer_placement(&desc).unwrap();
    let kind = |result: Result<Buffer, RhiError>| match result {
        Err(RhiError::Validation(error)) => Some(error.kind),
        _ => None,
    };
    if placement.alignment > 1 {
        assert_eq!(
            kind(device.place_buffer(heap, placement.alignment / 2 + 1, &desc)),
            Some(ValidationKind::Aliasing),
            "an offset off the alignment is refused"
        );
    }
    assert_eq!(
        kind(device.place_buffer(heap, size, &desc)),
        Some(ValidationKind::Aliasing),
        "a resource past the heap's end is refused"
    );
    assert!(matches!(
        device.place_buffer(heap, u64::MAX - 64, &desc),
        Err(RhiError::Validation(_))
    ));
    let last = (size - placement.size) / placement.alignment * placement.alignment;
    let fits = device.place_buffer(heap, last, &desc).unwrap();
    assert!(device.is_placed(fits.into()));
    assert_eq!(device.buffer_desc(fits).unwrap().size, 4096);
    no_errors(&device);
}

#[test]
fn placed_resources_count_in_the_report_and_free_their_heap() {
    let Some(device) = device() else { return };
    let before = device.memory_report();
    let heap = device.create_transient_heap(4 * MIB).unwrap();
    let buffer = placed_buffer(&device, heap, 0, 256);
    let texture = device
        .place_texture(
            heap,
            0,
            &TextureDesc::d2(
                "cts.placed",
                32,
                32,
                Format::Rgba8Unorm,
                TextureUsage::COLOR_TARGET,
            ),
        )
        .unwrap();
    let report = device.memory_report();
    assert_eq!(report.buffers, before.buffers + 1);
    assert_eq!(report.textures, before.textures + 1);
    assert!(device.is_placed(texture.into()));
    // A heap with resources placed in it is kept, and says so.
    device.destroy_transient_heap(heap);
    assert_eq!(error_kinds(&device), [ValidationKind::Aliasing]);
    assert!(device.transient_heap_size(heap).is_some());
    device.destroy_buffer(buffer);
    device.destroy_texture(texture);
    assert!(!device.is_placed(texture.into()));
    device.destroy_transient_heap(heap);
    device.wait_idle().unwrap();
    assert_eq!(device.transient_heap_size(heap), None);
    let after = device.memory_report();
    assert_eq!(
        (after.buffers, after.textures),
        (before.buffers, before.textures)
    );
    assert_eq!(after.pending_destroy, 0);
    no_errors(&device);
}

#[test]
fn aliased_resources_live_at_once_are_reported() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(MIB).unwrap();
    let a = placed_buffer(&device, heap, 0, 4096);
    let b = placed_buffer(&device, heap, 0, 4096);
    submit(&device, |encoder| {
        encoder.barriers(&[use_of(a)]);
        encoder.barriers(&[use_of(b)]);
    });
    assert_eq!(
        aliasing_errors(&device),
        1,
        "b used after a with no aliasing barrier"
    );
    // Across lists of one submit too.
    let mut first = device.encoder(QueueKind::Graphics);
    first.barriers(&[use_of(b)]);
    let mut second = device.encoder(QueueKind::Graphics);
    second.barriers(&[use_of(a)]);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![first.finish(), second.finish()], &[], &[])
        .unwrap();
    assert_eq!(aliasing_errors(&device), 1);
    device.wait_idle().unwrap();
}

#[test]
fn an_aliasing_barrier_hands_the_memory_over() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(MIB).unwrap();
    let a = placed_buffer(&device, heap, 0, 4096);
    let b = placed_buffer(&device, heap, 0, 4096);
    submit(&device, |encoder| {
        encoder.barriers(&[use_of(a)]);
        encoder.barriers(&[Barrier::Aliasing {
            before: Some(a.into()),
            after: b.into(),
        }]);
        encoder.barriers(&[use_of(b)]);
        encoder.barriers(&[Barrier::Aliasing {
            before: Some(b.into()),
            after: a.into(),
        }]);
        encoder.barriers(&[use_of(a)]);
    });
    // Separate submits never alias: each starts with nothing live.
    submit(&device, |encoder| encoder.barriers(&[use_of(b)]));
    no_errors(&device);
    device.wait_idle().unwrap();
}

#[test]
fn disjoint_placements_and_other_heaps_never_alias() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(MIB).unwrap();
    let other = device.create_transient_heap(MIB).unwrap();
    let desc = BufferDesc::new("cts.placed", 4096, RW);
    let step = device.buffer_placement(&desc).unwrap();
    let stride = step.size.next_multiple_of(step.alignment);
    let a = placed_buffer(&device, heap, 0, 4096);
    let b = placed_buffer(&device, heap, stride, 4096);
    let c = placed_buffer(&device, other, 0, 4096);
    let plain = storage(&device, 4096);
    submit(&device, |encoder| {
        encoder.barriers(&[use_of(a), use_of(b), use_of(c), use_of(plain)]);
    });
    no_errors(&device);
    device.wait_idle().unwrap();
}

#[test]
fn a_destroyed_placement_no_longer_aliases() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(MIB).unwrap();
    let a = placed_buffer(&device, heap, 0, 4096);
    device.destroy_buffer(a);
    let b = placed_buffer(&device, heap, 0, 4096);
    submit(&device, |encoder| encoder.barriers(&[use_of(b)]));
    no_errors(&device);
    device.wait_idle().unwrap();
}

#[test]
fn the_memory_budget_names_every_class() {
    let Some(device) = device() else { return };
    let budget = device.memory_budget();
    for class in [
        HeapClass::DeviceLocal,
        HeapClass::Upload,
        HeapClass::Readback,
    ] {
        let entry = budget
            .iter()
            .find(|b| b.class == class)
            .unwrap_or_else(|| panic!("no {class:?} in {budget:?}"));
        assert!((0.0..=1.0).contains(&entry.fragmentation), "{entry:?}");
    }
}

#[test]
fn the_aliasing_check_follows_validation() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(MIB).unwrap();
    let a = placed_buffer(&device, heap, 0, 4096);
    let b = placed_buffer(&device, heap, 0, 4096);
    device.set_validation(false);
    submit(&device, |encoder| {
        encoder.barriers(&[use_of(a)]);
        encoder.barriers(&[use_of(b)]);
    });
    assert_eq!(
        aliasing_errors(&device),
        0,
        "rhi.validate off checks nothing"
    );
    device.set_validation(true);
    device.wait_idle().unwrap();
}
