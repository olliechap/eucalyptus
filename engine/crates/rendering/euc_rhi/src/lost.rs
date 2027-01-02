//! Device-lost reports (module spec "GPU crash diagnostics", RHI-08).
//!
//! `wgpu` cannot write a buffer between passes from the command stream, and nothing can be
//! mapped once the device is lost, so the breadcrumbs are kept on the CPU: every submit keeps
//! the passes its command lists recorded ([`crate::PassMark`]), by serial. When the device is
//! lost, the newest serial the GPU had finished splits them into finished passes and passes that
//! were still queued or running. The granularity is one submit: a submit that did not finish may
//! have run some of its passes. The Vulkan backend has the GPU mark each pass as it begins and ends
//! (RHI-12c), so its report says how far each one got ([`PassProgress`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use euc_diagnostics::{CrashKind, CrashReport};
use serde_json::json;

use crate::lost_core::{LostSnapshot, PassProgress};
use crate::pipeline::PipelineHandle;
use crate::readback_core::Wakers;
use crate::validation::RhiValidationError;

/// Whether the device is lost, and why. Made before the `wgpu` device's lost callback is
/// registered and shared by the callback, the timeline and the staging and readback rings, so a
/// loss is never dropped however early it comes.
#[derive(Default)]
pub(crate) struct LossState {
    lost: AtomicBool,
    reason: Mutex<Option<String>>,
    /// Reads polled as futures; a loss wakes each once, so it sees the loss.
    pub(crate) wakers: Arc<Wakers>,
    /// The test fault hook (RHI-30): the next poll fails as `wgpu` 30's does on a hal loss.
    #[cfg(test)]
    fault: AtomicBool,
}

impl LossState {
    pub(crate) fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// Marks the device lost with `reason`. True the first time. The reason lock is only
    /// tried, since the driver can report the loss from inside a call that reads it.
    pub(crate) fn mark(&self, reason: &str) -> bool {
        if let Ok(mut slot) = self.reason.try_lock()
            && slot.is_none()
        {
            *slot = Some(reason.to_string());
        }
        let first = !self.lost.swap(true, Ordering::AcqRel);
        if first {
            self.wakers.wake_all();
        }
        first
    }

    pub(crate) fn reason(&self) -> String {
        self.reason
            .lock()
            .ok()
            .and_then(|r| r.clone())
            .unwrap_or_else(|| "device lost".into())
    }

    /// `device.poll(poll)`, or `None` when the device is lost. `wgpu` 30 panics in
    /// `Device::poll` when the driver reports the device lost (`handle_error_fatal`), after
    /// `wgpu-core` has run the lost callback that marks this state, so the call is caught here
    /// and a panic that comes with a loss becomes the loss. An installed panic hook still sees
    /// it, and it needs `panic = "unwind"`: under abort the process ends. Tied to `wgpu` 30;
    /// remove it once `wgpu` reports a loss through `PollError`.
    pub(crate) fn poll(
        &self,
        device: &wgpu::Device,
        poll: wgpu::PollType,
    ) -> Option<Result<wgpu::PollStatus, wgpu::PollError>> {
        self.guard(|| {
            #[cfg(test)]
            self.fire_fault();
            device.poll(poll)
        })
    }

    /// Makes the next [`Self::poll`] do what `wgpu` 30's `Device::poll` does on a hal loss:
    /// mark the loss (its lost callback) and then panic, so tests drive the timeline's waits
    /// and the staging ring through a real panicking poll (RHI-30).
    #[cfg(test)]
    pub(crate) fn fail_next_poll(&self) {
        self.fault.store(true, Ordering::Release);
    }

    /// Whether a fault set by [`Self::fail_next_poll`] has not fired yet.
    #[cfg(test)]
    pub(crate) fn fault_armed(&self) -> bool {
        self.fault.load(Ordering::Acquire)
    }

    #[cfg(test)]
    fn fire_fault(&self) {
        if self.fault.swap(false, Ordering::AcqRel) {
            self.mark("Parent device is lost (fault hook)");
            panic!("Error in Device::poll: Parent device is lost (fault hook)");
        }
    }

    /// Runs `call` unless the device is lost. A panic in it while the device became lost is
    /// the loss; any other panic is a bug, not a loss, and goes on unwinding. The panic is
    /// caught with `euc_platform::catch_expected`, so the crash handler writes a `Panic` report
    /// only for a panic that is not a loss (RHI-30): a recovered loss is reported as a device
    /// loss, not as a crash.
    pub(crate) fn guard<T>(&self, call: impl FnOnce() -> T) -> Option<T> {
        if self.is_lost() {
            return None;
        }
        match euc_platform::catch_expected(call) {
            Ok(value) if !self.is_lost() => Some(value),
            Ok(_) => None,
            Err(panic) if self.is_lost() => {
                panic.recovered();
                None
            }
            Err(panic) => panic.resume(),
        }
    }
}

/// The attachment's name in the crash report.
pub const GPU_CRASH_ATTACHMENT: &str = "rhi.gpu_crash";

/// A pass that was on the GPU when the device was lost, with its pipelines' labels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LostPass {
    pub name: String,
    pub pipelines: Vec<String>,
    /// Pipelines the pass bound that its breadcrumb's cap dropped ([`crate::PassMark::dropped`]).
    pub dropped_pipelines: u32,
    /// How far the GPU had got with it.
    pub progress: PassProgress,
}

/// What a lost device was doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceLostInfo {
    /// The driver's message, or the reason given to [`crate::Device::simulate_loss`].
    pub reason: String,
    /// The newest frame passed to [`crate::Device::end_frame`].
    pub frame: u64,
    /// The newest serial the GPU had finished.
    pub completed_serial: u64,
    /// The newest serial submitted.
    pub submitted_serial: u64,
    /// The last pass known to have finished, of those the device still had breadcrumbs for: the last
    /// of the newest finished submit, or a later one the GPU marked as finished.
    pub last_finished_pass: Option<String>,
    /// The first pass, of the submits that had not finished, that was or may have been running: one
    /// marked as started, or with no mark. Only where there is none, the first that had not started;
    /// submits on two queues do not run in order.
    pub last_started_pass: Option<String>,
    /// Every pass of the submits that had not finished, in submission order.
    pub in_flight_passes: Vec<LostPass>,
    /// The newest validation errors, oldest first.
    pub validation_tail: Vec<RhiValidationError>,
}

impl DeviceLostInfo {
    /// `label` names a pipeline handle, as the pipeline cache does.
    pub fn new(
        snapshot: LostSnapshot,
        frame: u64,
        validation_tail: Vec<RhiValidationError>,
        label: impl Fn(PipelineHandle) -> Option<String>,
    ) -> Self {
        let completed = snapshot.completed;
        let last_finished_pass = snapshot
            .submits
            .iter()
            .rev()
            .find_map(|submit| {
                submit.passes.iter().rev().find(|(_, progress)| {
                    submit.serial <= completed || *progress == PassProgress::Finished
                })
            })
            .map(|(pass, _)| pass.name.clone());
        let in_flight_passes: Vec<LostPass> = snapshot
            .submits
            .iter()
            .filter(|submit| submit.serial > completed)
            .flat_map(|submit| &submit.passes)
            .map(|(pass, progress)| LostPass {
                name: pass.name.clone(),
                pipelines: pass
                    .pipelines
                    .iter()
                    .map(|&p| label(p).unwrap_or_else(|| format!("pipeline {}", p.0)))
                    .collect(),
                dropped_pipelines: pass.dropped,
                progress: *progress,
            })
            .collect();
        Self {
            reason: snapshot.reason,
            frame,
            completed_serial: completed,
            submitted_serial: snapshot.submitted,
            last_finished_pass,
            last_started_pass: {
                let first = |of: &[PassProgress]| {
                    let found = in_flight_passes
                        .iter()
                        .find(|pass| of.contains(&pass.progress));
                    found.map(|pass| pass.name.clone())
                };
                first(&[PassProgress::Started, PassProgress::Unknown])
                    .or_else(|| first(&[PassProgress::Queued]))
            },
            in_flight_passes,
            validation_tail,
        }
    }

    /// The `rhi.gpu_crash` attachment's JSON.
    pub fn to_json(&self) -> String {
        let pipelines: Vec<&str> = {
            let mut all = Vec::new();
            for pass in &self.in_flight_passes {
                for pipeline in &pass.pipelines {
                    if !all.contains(&pipeline.as_str()) {
                        all.push(pipeline.as_str());
                    }
                }
            }
            all
        };
        let marked = self
            .in_flight_passes
            .iter()
            .any(|pass| pass.progress != PassProgress::Unknown);
        json!({
            "reason": self.reason,
            "frame": self.frame,
            "queue": "graphics",
            "granularity": if marked { "pass" } else { "submit" },
            "completed_serial": self.completed_serial,
            "submitted_serial": self.submitted_serial,
            "last_started_pass": self.last_started_pass,
            "last_finished_pass": self.last_finished_pass,
            "pass_names": self.in_flight_passes.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            // Beside `pass_names`, one each.
            "pass_progress": self.in_flight_passes.iter().map(|p| p.progress.name()).collect::<Vec<_>>(),
            "pipeline_keys": pipelines,
            // Pipelines the in-flight passes bound past their breadcrumbs' cap, not listed.
            "pipelines_dropped": self.in_flight_passes.iter().map(|p| u64::from(p.dropped_pipelines)).sum::<u64>(),
            "validation_tail": self.validation_tail.iter().map(|e| e.to_string()).collect::<Vec<_>>(),
        })
        .to_string()
    }

    /// A one-line summary, which is what telemetry's crash upload carries.
    pub fn summary(&self, device: &str) -> String {
        let after = match &self.last_finished_pass {
            Some(pass) => format!(" after pass {pass}"),
            None => String::new(),
        };
        format!("GPU device {device} lost{after} ({})", self.reason)
    }

    /// The crash report: [`CrashKind::DeviceLost`], the summary as its message, the in-flight
    /// passes as its frames (oldest first) and the `rhi.gpu_crash` attachment.
    pub fn report(&self, device: &str) -> CrashReport {
        let frames = self
            .in_flight_passes
            .iter()
            .map(|pass| format!("pass {}", pass.name))
            .collect();
        CrashReport::new(CrashKind::DeviceLost, self.summary(device), frames)
            .with_attachment(GPU_CRASH_ATTACHMENT, self.to_json())
    }
}

#[cfg(test)]
mod tests {
    use std::panic::AssertUnwindSafe;

    use super::*;
    use crate::command::{PassMark, MAX_MARK_PIPELINES};
    use crate::lost_core::LostSubmit;

    /// Pipeline handles 0.. are named by `NAMES`.
    const NAMES: [&str; 4] = ["shadow", "pbr", "tonemap", "fxaa"];

    /// A submit of passes whose progress only its serial tells.
    fn submit(serial: u64, passes: Vec<PassMark>) -> LostSubmit {
        let passes = passes.into_iter().map(|p| (p, PassProgress::Unknown));
        LostSubmit {
            serial,
            passes: passes.collect(),
        }
    }

    fn mark(name: &str, pipelines: &[&str]) -> PassMark {
        PassMark {
            name: name.into(),
            pipelines: pipelines
                .iter()
                .map(|p| PipelineHandle(NAMES.iter().position(|n| n == p).unwrap() as u64))
                .collect(),
            dropped: 0,
        }
    }

    fn label(handle: PipelineHandle) -> Option<String> {
        NAMES.get(handle.0 as usize).map(|n| n.to_string())
    }

    #[test]
    fn breadcrumbs_split_at_the_completed_serial() {
        let snapshot = LostSnapshot {
            reason: "reset".into(),
            completed: 2,
            submitted: 4,
            submits: vec![
                submit(1, vec![mark("shadow", &["shadow"])]),
                submit(2, vec![mark("gbuffer", &["pbr"]), mark("lighting", &[])]),
                // A copy-only submit with no passes.
                submit(3, vec![]),
                submit(
                    4,
                    vec![mark("post", &["tonemap", "fxaa"]), mark("ui", &["tonemap"])],
                ),
            ],
        };
        let info = DeviceLostInfo::new(snapshot, 7, Vec::new(), label);
        assert_eq!(info.last_finished_pass.as_deref(), Some("lighting"));
        assert_eq!(info.last_started_pass.as_deref(), Some("post"));
        assert_eq!(info.in_flight_passes.len(), 2);
        let json: serde_json::Value = serde_json::from_str(&info.to_json()).unwrap();
        assert_eq!(json["frame"], 7);
        assert_eq!(json["pass_names"], json!(["post", "ui"]));
        assert_eq!(json["pipeline_keys"], json!(["tonemap", "fxaa"]));
        let report = info.report("game");
        assert_eq!(report.kind, CrashKind::DeviceLost);
        assert_eq!(
            report.message,
            "GPU device game lost after pass lighting (reset)"
        );
        assert_eq!(report.frames, ["pass post", "pass ui"]);
        assert!(report.attachment(GPU_CRASH_ATTACHMENT).is_some());
        assert_eq!(json["granularity"], "submit");
    }

    #[test]
    fn a_pass_the_gpu_marked_is_placed_by_its_mark() {
        use PassProgress::{Finished, Queued, Started, Unknown};
        let pass = |name, progress| (mark(name, &[]), progress);
        let info = |passes| {
            let old = submit(1, vec![mark("old", &[])]);
            let snapshot = LostSnapshot {
                completed: 1,
                submitted: 2,
                submits: vec![old, LostSubmit { serial: 2, passes }],
                ..LostSnapshot::default()
            };
            DeviceLostInfo::new(snapshot, 0, Vec::new(), label)
        };
        // A pass may begin before one ahead of it has finished: the first is the likelier culprit.
        let hung = info(vec![
            pass("shadow", Finished),
            pass("light", Started),
            pass("sky", Started),
            pass("post", Queued),
        ]);
        assert_eq!(hung.last_finished_pass.as_deref(), Some("shadow"));
        assert_eq!(hung.last_started_pass.as_deref(), Some("light"));
        assert_eq!(hung.in_flight_passes.len(), 4);
        let json: serde_json::Value = serde_json::from_str(&hung.to_json()).unwrap();
        assert_eq!(json["granularity"], "pass");
        assert_eq!(
            json["pass_progress"],
            json!(["finished", "started", "started", "queued"])
        );
        // The older submit waits on one queue while another runs: the one that runs is named.
        let elsewhere = info(vec![pass("async", Queued), pass("light", Started)]);
        assert_eq!(elsewhere.last_started_pass.as_deref(), Some("light"));
        let unmarked = info(vec![pass("async", Queued), pass("light", Unknown)]);
        assert_eq!(unmarked.last_started_pass.as_deref(), Some("light"));
        let waiting = info(vec![pass("shadow", Finished), pass("light", Queued)]);
        assert_eq!(waiting.last_started_pass.as_deref(), Some("light"));
        let none_marked = info(vec![pass("shadow", Unknown)]);
        assert_eq!(none_marked.last_finished_pass.as_deref(), Some("old"));
        let all_done = info(vec![pass("shadow", Finished)]);
        assert_eq!(all_done.last_started_pass, None);
    }

    #[test]
    fn a_loss_before_anything_finished_names_no_finished_pass() {
        let snapshot = LostSnapshot {
            reason: "hang".into(),
            completed: 0,
            submitted: 1,
            submits: vec![submit(1, vec![mark("first", &[])])],
        };
        let info = DeviceLostInfo::new(snapshot, 0, Vec::new(), label);
        assert_eq!(info.last_finished_pass, None);
        assert_eq!(info.last_started_pass.as_deref(), Some("first"));
        assert_eq!(info.summary("d"), "GPU device d lost (hang)");
    }

    #[test]
    fn a_panicking_poll_becomes_the_loss() {
        // `wgpu` 30 runs the lost callback, then panics in `Device::poll`.
        let loss = LossState::default();
        let polled = loss.guard(|| -> u32 {
            loss.mark("Parent device is lost");
            panic!("Error in Device::poll: Parent device is lost")
        });
        assert_eq!(polled, None);
        assert!(loss.is_lost());
        assert_eq!(loss.reason(), "Parent device is lost");
        // Once lost, nothing runs, and the first reason stays.
        assert_eq!(loss.guard(|| 1), None);
        assert!(!loss.mark("later"));
        assert_eq!(loss.reason(), "Parent device is lost");
        let fresh = LossState::default();
        assert_eq!(fresh.guard(|| 2), Some(2));
        assert!(!fresh.is_lost());
    }

    #[test]
    fn a_panic_without_a_loss_propagates() {
        let loss = LossState::default();
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            loss.guard(|| -> u32 { panic!("a wgpu bug") })
        }));
        let payload = result.expect_err("the panic goes on");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"a wgpu bug"));
        assert!(!loss.is_lost(), "a bug is not a loss");
    }

    #[test]
    fn a_driver_loss_and_a_caught_poll_panic_report_on_a_real_device() {
        let Some(device) = crate::Device::headless_for_test() else {
            return;
        };
        device.submit_with("work", |encoder| encoder.breadcrumb("work"));
        device.wait_idle().unwrap();
        // The driver's callback marks only the loss state; the snapshot comes on first read.
        let loss = std::sync::Arc::clone(&device.shared.timeline.loss);
        assert!(loss.mark("driver reset"));
        assert!(device.is_lost());
        let info = device.lost_info().expect("lost info whenever lost");
        assert_eq!(info.reason, "driver reset");
        assert_eq!(info.last_finished_pass.as_deref(), Some("work"));
        // Polls and waits after it return without calling `wgpu`.
        device.poll();
        assert!(matches!(
            device.wait_idle(),
            Err(crate::RhiError::DeviceLost(_))
        ));

        // A poll that panics inside `wgpu` after its lost callback (a hal loss) becomes the
        // loss, on a fresh device.
        let Some(device) = crate::Device::headless_for_test() else {
            return;
        };
        let loss = &device.shared.timeline.loss;
        assert_eq!(
            loss.guard(|| -> () {
                loss.mark("Parent device is lost");
                panic!("Error in Device::poll: Parent device is lost")
            }),
            None
        );
        assert!(device.is_lost());
        assert!(device
            .lost_report()
            .unwrap()
            .message
            .contains("Parent device is lost"));
    }

    #[test]
    fn a_pass_over_the_pipeline_cap_keeps_the_last_ones_and_counts_the_rest() {
        let mut pass = PassMark {
            name: "busy".into(),
            ..PassMark::default()
        };
        let cap = MAX_MARK_PIPELINES as u32;
        for p in 0..cap + 4 {
            pass.note(PipelineHandle(u64::from(p)));
        }
        let kept: Vec<u32> = pass.pipelines.iter().map(|p| p.0 as u32).collect();
        assert_eq!(
            kept,
            (4..cap + 4).collect::<Vec<_>>(),
            "the last 16, oldest first"
        );
        assert_eq!(pass.dropped, 4);
        // A pipeline bound again moves to the newest end and drops nothing.
        pass.note(PipelineHandle(4));
        assert_eq!(pass.pipelines.last(), Some(&PipelineHandle(4)));
        assert_eq!(pass.pipelines.len(), MAX_MARK_PIPELINES);
        assert_eq!(pass.dropped, 4);
        // The loss report carries the count.
        let snapshot = LostSnapshot {
            reason: "reset".into(),
            completed: 0,
            submitted: 1,
            submits: vec![submit(1, vec![pass])],
        };
        let info = DeviceLostInfo::new(snapshot, 1, Vec::new(), |_| None);
        assert_eq!(info.in_flight_passes[0].dropped_pipelines, 4);
        assert_eq!(info.in_flight_passes[0].pipelines.len(), MAX_MARK_PIPELINES);
        let json: serde_json::Value = serde_json::from_str(&info.to_json()).unwrap();
        assert_eq!(json["pipelines_dropped"], 4);
    }

    const REPORT_CHILD: &str = "EUC_RHI_LOSS_REPORT_DIR";

    /// In a child run of this test binary (see the test below): install the crash handler,
    /// lose the device through a panicking poll, then panic for real once, caught.
    #[test]
    fn child_recovers_a_loss_under_the_crash_handler() {
        let Some(dir) = std::env::var_os(REPORT_CHILD) else {
            return;
        };
        let _hook = euc_platform::CrashHook::install(dir.into(), "dev").unwrap();
        let Some(device) = crate::Device::headless_for_test() else {
            println!("no device");
            return;
        };
        device.submit_with("work", |encoder| encoder.breadcrumb("work"));
        device.shared.timeline.loss.fail_next_poll();
        assert!(device.wait_idle().is_err());
        assert!(device.is_lost());
        // A panic that is not a loss still writes a report.
        let other = LossState::default();
        let bug = std::panic::catch_unwind(AssertUnwindSafe(|| {
            other.guard(|| -> u8 { panic!("a wgpu bug, not a loss") })
        }));
        assert!(bug.is_err());
        println!("recovered");
    }

    #[test]
    fn a_recovered_loss_writes_no_panic_report() {
        let dir = std::env::temp_dir().join(format!("euc_rhi_loss_report_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "lost::tests::child_recovers_a_loss_under_the_crash_handler",
            ])
            .args(["--nocapture", "--test-threads", "1"])
            .env(REPORT_CHILD, &dir)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{text}");
        if text.contains("no device") {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        assert!(text.contains("recovered"), "{text}");
        let reports = euc_diagnostics::find_crash_reports(&dir).unwrap();
        let messages: Vec<&str> = reports.iter().map(|(_, r)| r.message.as_str()).collect();
        assert_eq!(messages.len(), 1, "only the bug is reported: {messages:?}");
        assert!(
            messages[0].starts_with("a wgpu bug, not a loss"),
            "{messages:?}"
        );
        assert_eq!(reports[0].1.kind, euc_diagnostics::CrashKind::Panic);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_fault_hook_turns_a_timeline_wait_into_a_loss() {
        let Some(device) = crate::Device::headless_for_test() else {
            return;
        };
        let timeline = &device.shared.timeline;
        let loss = &timeline.loss;
        // A wait for finished work returns before it polls, so retry until one polls: the
        // order of `wgpu`'s callbacks decides how many submits that takes, not time.
        let mut result = Ok(());
        for _ in 0..64 {
            let serial = device.submit_with("work", |encoder| encoder.breadcrumb("work"));
            loss.fail_next_poll();
            result = timeline.wait(serial, None);
            if !loss.fault_armed() {
                break;
            }
            loss.fault.store(false, Ordering::Release);
        }
        assert!(!loss.fault_armed(), "a wait polled");
        match result {
            Err(crate::RhiError::DeviceLost(reason)) => {
                assert!(reason.contains("fault hook"), "{reason}")
            }
            other => panic!("the panicking poll is a loss: {other:?}"),
        }
        assert!(device.is_lost());
        let info = device.lost_info().expect("lost info");
        assert!(info.reason.contains("fault hook"), "{}", info.reason);
        // After it, waits return at once without calling `wgpu`.
        assert!(matches!(
            device.wait_idle(),
            Err(crate::RhiError::DeviceLost(_))
        ));

        // `wait_idle` always polls.
        let Some(device) = crate::Device::headless_for_test() else {
            return;
        };
        device.submit_with("work", |encoder| encoder.breadcrumb("work"));
        device.shared.timeline.loss.fail_next_poll();
        assert!(matches!(
            device.wait_idle(),
            Err(crate::RhiError::DeviceLost(_))
        ));
        assert!(device.is_lost());
    }

    #[test]
    fn the_fault_hook_turns_a_staging_poll_into_a_loss() {
        let Some(device) = crate::Device::headless_for_test() else {
            return;
        };
        let chunk = crate::staging::STAGING_CHUNK_BYTES;
        let staging = device.staging();
        // Fill a chunk, close it with a submit and let the GPU finish it, without a frame end
        // to retire it: the next full-chunk slice must poll before it grows the ring.
        let _ = staging
            .alloc(chunk, 8, |bytes| bytes.fill(1))
            .expect("first slice");
        device.submit_with("upload", |_| {});
        // The timeline's own wait: the device's would also retire the chunk.
        device.shared.timeline.wait_idle().expect("idle");
        let loss = &device.shared.timeline.loss;
        loss.fail_next_poll();
        let second = staging.alloc(chunk, 8, |bytes| bytes.fill(2));
        assert!(!loss.fault_armed(), "the ring polled");
        assert!(
            device.is_lost(),
            "the panicking poll is a loss, not a panic"
        );
        assert!(device
            .lost_info()
            .expect("lost info")
            .reason
            .contains("fault hook"));
        // Whatever the slice did, later calls report the loss and nothing panics.
        drop(second);
        assert!(matches!(
            device.wait_idle(),
            Err(crate::RhiError::DeviceLost(_))
        ));
    }
}
