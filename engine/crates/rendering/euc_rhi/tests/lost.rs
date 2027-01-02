//! Device loss (RHI-08) on whatever adapter is present (lavapipe in CI): `Device::simulate_loss`
//! destroys the real `wgpu` device. Each test returns early when there is no adapter.

use std::path::PathBuf;

use crate::target::*;
use euc_diagnostics::{CrashKind, CrashReport};

/// The API these run on. The Vulkan backend's suite includes this file, and its own `target` is
/// then the one they see (RHI-12c).
#[allow(unused_imports, dead_code)]
mod target {
    pub use euc_rhi::*;

    pub fn device() -> Option<Device> {
        Device::headless_for_test()
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_rhi_lost_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn buffer(device: &Device, label: &str) -> Buffer {
    device
        .create_buffer(&BufferDesc::new(
            label,
            256,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
        ))
        .expect("buffer")
}

/// One submit of `passes` compute passes named `name.0`, `name.1`, ...
fn submit(device: &Device, name: &str, passes: u32) -> u64 {
    let mut encoder = device.encoder(QueueKind::Graphics);
    for i in 0..passes {
        encoder.begin_compute_pass(&ComputePassDesc::new(format!("{name}.{i}")));
        encoder.end_compute_pass();
    }
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .expect("submit")
}

#[test]
fn device_lost_writes_report() {
    let Some(device) = device() else { return };
    let target = buffer(&device, "target");
    let timestamps = device
        .caps()
        .timestamps
        .then(|| device.create_timestamp_pool(2).expect("pool"));
    let first = submit(&device, "shadow", 1);
    let second = submit(&device, "gbuffer", 2);
    device.wait_idle().unwrap();
    assert!(device.completed_serial() >= second && second > first);
    assert_eq!(device.lost_info(), None);
    assert!(device.lost_report().is_none());

    device.end_frame(9);
    device.simulate_loss("driver reset (test)");
    assert!(device.is_lost());

    let info = device.lost_info().expect("lost");
    assert_eq!(info.reason, "driver reset (test)");
    assert_eq!(info.frame, 9);
    assert_eq!(info.last_finished_pass.as_deref(), Some("gbuffer.1"));
    assert_eq!(info.last_started_pass, None, "nothing was on the GPU");
    assert_eq!(info.completed_serial, second);

    let dir = temp("report");
    let path = device.write_lost_report(&dir).unwrap().expect("written");
    let report = CrashReport::read(&path).unwrap();
    assert_eq!(report.kind, CrashKind::DeviceLost);
    assert!(
        report.message.contains("after pass gbuffer.1"),
        "{}",
        report.message
    );
    let json: serde_json::Value =
        serde_json::from_str(report.attachment(GPU_CRASH_ATTACHMENT).expect("attachment")).unwrap();
    assert_eq!(json["last_finished_pass"], "gbuffer.1");
    assert_eq!(json["granularity"], "submit");
    let _ = std::fs::remove_dir_all(&dir);

    // Nothing panics after the loss: submits do nothing, fallible calls say the device is lost.
    let lost = |result: Result<(), RhiError>| {
        assert!(matches!(result, Err(RhiError::DeviceLost(_))), "{result:?}")
    };
    let submitted = device.submitted_serial();
    lost(
        device
            .queue(QueueKind::Graphics)
            .submit(vec![device.encoder(QueueKind::Graphics).finish()], &[], &[])
            .map(drop),
    );
    assert_eq!(device.submit_with("after", |_| {}), 0);
    assert_eq!(device.submitted_serial(), submitted);
    lost(device.wait_idle());
    lost(device.read_buffer(target, 0, 16).map(drop));
    lost(device.write_buffer(target, 0, &[1, 2, 3, 4]));
    assert_eq!(device.flush_uploads(), 0);
    lost(
        device
            .create_buffer(&BufferDesc::new("new", 16, BufferUsage::STORAGE))
            .map(drop),
    );
    lost(device.read_buffer_async(target, 0, 16).map(drop));
    if let Some(pool) = timestamps {
        lost(device.read_timestamps(pool, 0, 2).map(drop));
        lost(device.read_timestamps_async(pool, 0, 2).map(drop));
    }
    device.end_frame(10);
    device.poll();
    assert_eq!(
        device.completed_serial(),
        second,
        "the timeline froze at the loss"
    );
    // The loss is reported once, however often it is read.
    assert_eq!(device.lost_info().unwrap().reason, "driver reset (test)");
}

#[test]
fn a_loss_with_work_in_flight_names_the_running_passes() {
    let Some(device) = device() else { return };
    let done = submit(&device, "early", 1);
    device.wait_idle().unwrap();
    // Lost straight after a submit, before anything polled it finished.
    let pending = submit(&device, "late", 2);
    device.simulate_loss("hang");
    let info = device.lost_info().expect("lost");
    assert_eq!(info.completed_serial, done);
    assert_eq!(info.submitted_serial, pending);
    // A backend whose GPU marks its passes may have seen it past some of them.
    let (finished, unfinished): (Vec<&LostPass>, Vec<&LostPass>) = info
        .in_flight_passes
        .iter()
        .partition(|pass| pass.progress == PassProgress::Finished);
    assert_eq!(
        info.last_finished_pass.as_deref(),
        Some(finished.last().map_or("early.0", |pass| &pass.name))
    );
    assert_eq!(
        info.last_started_pass.as_deref(),
        unfinished.first().map(|pass| pass.name.as_str())
    );
    let names: Vec<&str> = info
        .in_flight_passes
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["late.0", "late.1"]);
    let report = device.lost_report().unwrap();
    assert_eq!(report.frames, ["pass late.0", "pass late.1"]);
}

#[test]
fn a_new_device_after_loss_works() {
    let Some(device) = device() else { return };
    submit(&device, "before", 1);
    device.simulate_loss("reset");
    drop(device);
    let device = self::device().expect("recreated");
    assert!(!device.is_lost());
    let target = buffer(&device, "again");
    device.write_buffer(target, 0, &[7; 16]).unwrap();
    let serial = submit(&device, "after", 1);
    assert!(serial > 0);
    assert_eq!(device.read_buffer(target, 0, 16).unwrap(), [7; 16]);
    assert!(device.lost_info().is_none());
}

/// Counts its wakes.
struct CountWakes(std::sync::atomic::AtomicU32);

impl std::task::Wake for CountWakes {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn a_pending_read_fails_when_the_device_is_lost() {
    use std::future::Future;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::task::{Context, Poll, Waker};
    let Some(device) = device() else { return };
    let target = buffer(&device, "target");
    let mut read = device.read_buffer_async(target, 0, 16).expect("read");
    let mut awaited = device.read_buffer_async(target, 16, 16).expect("read");
    let count = Arc::new(CountWakes(AtomicU32::new(0)));
    let waker = Waker::from(Arc::clone(&count));
    let mut cx = Context::from_waker(&waker);
    // Polled before the GPU has run it, so its waker is stored.
    let first = std::pin::Pin::new(&mut awaited).poll(&mut cx);
    if first.is_ready() {
        // The copy already landed on a fast adapter; the wake is then not owed.
        return;
    }
    let before = count.0.load(Ordering::SeqCst);
    device.simulate_loss("driver reset (test)");
    assert!(
        count.0.load(Ordering::SeqCst) > before,
        "the loss woke the waiting future"
    );
    let got = read.try_take();
    assert!(matches!(got, Some(Err(RhiError::DeviceLost(_)))), "{got:?}");
    assert!(read.try_take().is_none(), "taken once");
    assert!(matches!(
        std::pin::Pin::new(&mut awaited).poll(&mut cx),
        Poll::Ready(Err(RhiError::DeviceLost(_)))
    ));
}

#[test]
fn a_landed_read_is_refused_after_a_loss() {
    let Some(device) = device() else { return };
    let target = buffer(&device, "target");
    let mut read = device.read_buffer_async(target, 0, 16).expect("read");
    device.wait_idle().expect("idle");
    device.poll();
    device.simulate_loss("driver reset (test)");
    let got = read.try_take();
    assert!(matches!(got, Some(Err(RhiError::DeviceLost(_)))), "{got:?}");
}
