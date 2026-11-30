//! Queues and synchronisation: submission serials on the device timeline, completed serials,
//! `wait_idle`, `flush_uploads`, and timeline fences (values, waits, ordering rules and
//! cross-queue waits).

use std::time::Duration;

use crate::target::*;

use crate::util::*;

fn empty_list(device: &Device, kind: QueueKind) -> CommandList {
    device.encoder(kind).finish()
}

#[test]
fn every_submit_gets_a_higher_serial() {
    let Some(device) = device() else { return };
    let queue = device.queue(QueueKind::Graphics);
    let mut last = device.submitted_serial();
    for _ in 0..5 {
        let serial = queue
            .submit(vec![empty_list(&device, QueueKind::Graphics)], &[], &[])
            .unwrap();
        assert!(serial > last, "{serial} after {last}");
        assert_eq!(device.submitted_serial(), serial, "the newest submit");
        last = serial;
    }
}

#[test]
fn serials_rise_across_queue_kinds_on_one_timeline() {
    let Some(device) = device() else { return };
    let mut last = device.submitted_serial();
    for kind in [
        QueueKind::Graphics,
        QueueKind::AsyncCompute,
        QueueKind::Copy,
        QueueKind::Graphics,
    ] {
        let serial = device
            .queue(kind)
            .submit(vec![empty_list(&device, kind)], &[], &[])
            .unwrap();
        assert!(serial > last);
        last = serial;
    }
}

#[test]
fn submit_with_returns_the_newest_serial() {
    let Some(device) = device() else { return };
    let before = device.submitted_serial();
    let serial = device.submit_with("cts.submit_with", |_| {});
    assert!(serial > before);
    assert_eq!(device.submitted_serial(), serial);
}

#[test]
fn completed_never_passes_submitted() {
    let Some(device) = device() else { return };
    for _ in 0..3 {
        submit(&device, |_| {});
        device.poll();
        assert!(device.completed_serial() <= device.submitted_serial());
    }
}

needs! {
    memory, pipelines;
    #[test]
    fn wait_idle_completes_everything_submitted() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let layout = layout(&device, &[BindingType::STORAGE_RW]);
        let busy = compute(
            &device,
            &library,
            "@group(0) @binding(0) var<storage, read_write> v: array<u32>;\n@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id: vec3<u32>) { for (var i = 0u; i < 64u; i++) { v[id.x] = v[id.x] * 3u + i; } }",
            vec![layout],
        );
        let buffer = storage(&device, 64 * 64 * 4);
        let group = group(&device, layout, vec![BindingResource::buffer(buffer)]);
        for _ in 0..4 {
            dispatch(&device, busy, &[group], [64, 1, 1]);
        }
        device.wait_idle().unwrap();
        assert!(device.completed_serial() >= device.submitted_serial());
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn flush_uploads_submits_only_when_something_is_pending() {
        let Some(device) = device() else { return };
        device.wait_idle().unwrap();
        assert_eq!(device.flush_uploads(), 0);
        let buffer = storage(&device, 16);
        device.write_buffer(buffer, 0, &[1; 16]).unwrap();
        let serial = device.flush_uploads();
        assert_ne!(serial, 0);
        assert_eq!(device.submitted_serial(), serial);
        assert_eq!(device.flush_uploads(), 0);
        assert_eq!(device.read_buffer(buffer, 0, 16).unwrap(), vec![1; 16]);
    }
}

#[test]
fn a_new_fence_starts_at_its_initial_value() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(5).unwrap();
    assert_eq!(fence.completed_value(), 5);
    assert!(fence.signalled_value() >= 5);
    fence.wait(5, Duration::from_millis(1)).unwrap();
    fence.wait(3, Duration::from_millis(1)).unwrap();
}

#[test]
fn signals_promise_then_complete() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(0).unwrap();
    let queue = device.queue(QueueKind::Graphics);
    queue
        .submit(
            vec![empty_list(&device, QueueKind::Graphics)],
            &[],
            &[(fence.clone(), 3)],
        )
        .unwrap();
    assert_eq!(fence.signalled_value(), 3);
    fence.wait(3, WAIT).unwrap();
    assert_eq!(fence.completed_value(), 3);
    assert!(fence.completed_value() <= fence.signalled_value());
}

#[test]
fn fence_clones_share_one_counter() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(0).unwrap();
    let clone = fence.clone();
    device
        .queue(QueueKind::Graphics)
        .submit(
            vec![empty_list(&device, QueueKind::Graphics)],
            &[],
            &[(fence, 2)],
        )
        .unwrap();
    assert_eq!(clone.signalled_value(), 2);
    clone.wait(2, WAIT).unwrap();
}

#[test]
fn one_submit_signals_several_fences() {
    let Some(device) = device() else { return };
    let (a, b) = (
        device.create_fence(0).unwrap(),
        device.create_fence(10).unwrap(),
    );
    device
        .queue(QueueKind::Graphics)
        .submit(
            vec![empty_list(&device, QueueKind::Graphics)],
            &[],
            &[(a.clone(), 1), (b.clone(), 11)],
        )
        .unwrap();
    a.wait(1, WAIT).unwrap();
    b.wait(11, WAIT).unwrap();
    assert_eq!((a.completed_value(), b.completed_value()), (1, 11));
}

#[test]
fn a_signal_must_raise_the_fence() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(4).unwrap();
    let queue = device.queue(QueueKind::Graphics);
    assert!(
        queue
            .submit(Vec::new(), &[], &[(fence.clone(), 4)])
            .is_err(),
        "equal does not raise"
    );
    assert!(queue
        .submit(Vec::new(), &[], &[(fence.clone(), 2)])
        .is_err());
    assert!(queue.submit(Vec::new(), &[], &[(fence.clone(), 5)]).is_ok());
    assert!(queue
        .submit(Vec::new(), &[], &[(fence.clone(), 5)])
        .is_err());
}

#[test]
fn a_refused_submit_changes_no_fence() {
    let Some(device) = device() else { return };
    let waited = device.create_fence(0).unwrap();
    let signalled = device.create_fence(0).unwrap();
    let before = device.submitted_serial();
    let result = device.queue(QueueKind::Graphics).submit(
        Vec::new(),
        &[(waited, 9)],
        &[(signalled.clone(), 1)],
    );
    assert!(
        matches!(result, Err(RhiError::Validation(ref e)) if e.kind == ValidationKind::FenceOrder)
    );
    assert_eq!(signalled.signalled_value(), 0);
    assert_eq!(device.submitted_serial(), before);
}

#[test]
fn waiting_on_an_unpromised_value_is_an_error_not_a_hang() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(1).unwrap();
    assert!(fence.wait(50, Duration::from_secs(5)).is_err());
}

needs! {
    memory, staging, readback, commands;
    #[test]
    fn a_wait_on_a_promised_value_orders_queues() {
        let Some(device) = device() else { return };
        let src = storage(&device, 16);
        let dst = storage(&device, 16);
        let fence = device.create_fence(0).unwrap();
        let mut graphics = device.encoder(QueueKind::Graphics);
        graphics.update_buffer(src, 0, &[7; 16]);
        device
            .queue(QueueKind::Graphics)
            .submit(vec![graphics.finish()], &[], &[(fence.clone(), 1)])
            .unwrap();
        let mut compute = device.encoder(QueueKind::AsyncCompute);
        compute.copy_buffer(src, 0, dst, 0, 16);
        device
            .queue(QueueKind::AsyncCompute)
            .submit(
                vec![compute.finish()],
                &[(fence.clone(), 1)],
                &[(fence.clone(), 2)],
            )
            .unwrap();
        fence.wait(2, WAIT).unwrap();
        assert_eq!(device.read_buffer(dst, 0, 16).unwrap(), vec![7; 16]);
    }
}

#[test]
fn fences_can_be_waited_on_from_another_thread() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(0).unwrap();
    device
        .queue(QueueKind::Graphics)
        .submit(
            vec![empty_list(&device, QueueKind::Graphics)],
            &[],
            &[(fence.clone(), 1)],
        )
        .unwrap();
    let waiter = std::thread::spawn(move || fence.wait(1, WAIT));
    waiter.join().unwrap().unwrap();
}

#[test]
fn poll_and_end_frame_are_safe_with_nothing_submitted() {
    let Some(device) = device() else { return };
    device.poll();
    device.end_frame(0);
    device.end_frame(1);
    device.wait_idle().unwrap();
    no_errors(&device);
}
