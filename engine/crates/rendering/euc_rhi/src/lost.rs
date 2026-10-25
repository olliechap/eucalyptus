//! Device-lost reports (module spec "GPU crash diagnostics", RHI-08).
//!
//! `wgpu` cannot write a buffer between passes from the command stream, and nothing can be
//! mapped once the device is lost, so the breadcrumbs are kept on the CPU: every submit keeps
//! the passes its command lists recorded ([`crate::PassMark`]), by serial. When the device is
//! lost, the newest serial the GPU had finished splits them into finished passes and passes that
//! were still queued or running. The granularity is one submit: a submit that did not finish may
//! have run some of its passes. The native backends (P4) will write real GPU breadcrumbs behind
//! the same encoder calls.

use euc_diagnostics::{CrashKind, CrashReport};
use serde_json::json;

use crate::command::PassMark;
use crate::queue::LostSnapshot;
use crate::validation::RhiValidationError;

/// The attachment's name in the crash report.
pub const GPU_CRASH_ATTACHMENT: &str = "rhi.gpu_crash";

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
    /// The last pass of the newest finished submit the device still had breadcrumbs for.
    pub last_finished_pass: Option<String>,
    /// The first pass of the oldest submit that had not finished: the first pass that may have
    /// been running.
    pub last_started_pass: Option<String>,
    /// Every pass of the submits that had not finished, in submission order.
    pub in_flight_passes: Vec<PassMark>,
    /// The newest validation errors, oldest first.
    pub validation_tail: Vec<RhiValidationError>,
}

impl DeviceLostInfo {
    pub(crate) fn new(
        snapshot: LostSnapshot,
        frame: u64,
        validation_tail: Vec<RhiValidationError>,
    ) -> Self {
        let completed = snapshot.completed;
        let last_finished_pass = snapshot
            .breadcrumbs
            .iter()
            .rev()
            .filter(|(serial, _)| *serial <= completed)
            .find_map(|(_, passes)| passes.last())
            .map(|pass| pass.name.clone());
        let in_flight_passes: Vec<PassMark> = snapshot
            .breadcrumbs
            .iter()
            .filter(|(serial, _)| *serial > completed)
            .flat_map(|(_, passes)| passes.iter().cloned())
            .collect();
        Self {
            reason: snapshot.reason,
            frame,
            completed_serial: completed,
            submitted_serial: snapshot.submitted,
            last_finished_pass,
            last_started_pass: in_flight_passes.first().map(|pass| pass.name.clone()),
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
        json!({
            "reason": self.reason,
            "frame": self.frame,
            "queue": "graphics",
            "granularity": "submit",
            "completed_serial": self.completed_serial,
            "submitted_serial": self.submitted_serial,
            "last_started_pass": self.last_started_pass,
            "last_finished_pass": self.last_finished_pass,
            "pass_names": self.in_flight_passes.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            "pipeline_keys": pipelines,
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
    use super::*;

    fn mark(name: &str, pipelines: &[&str]) -> PassMark {
        PassMark {
            name: name.into(),
            pipelines: pipelines.iter().map(|p| p.to_string()).collect(),
        }
    }

    #[test]
    fn breadcrumbs_split_at_the_completed_serial() {
        let snapshot = LostSnapshot {
            reason: "reset".into(),
            completed: 2,
            submitted: 4,
            breadcrumbs: vec![
                (1, vec![mark("shadow", &["shadow"])]),
                (2, vec![mark("gbuffer", &["pbr"]), mark("lighting", &[])]),
                // A copy-only submit with no passes.
                (3, vec![]),
                (
                    4,
                    vec![mark("post", &["tonemap", "fxaa"]), mark("ui", &["tonemap"])],
                ),
            ],
        };
        let info = DeviceLostInfo::new(snapshot, 7, Vec::new());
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
    }

    #[test]
    fn a_loss_before_anything_finished_names_no_finished_pass() {
        let snapshot = LostSnapshot {
            reason: "hang".into(),
            completed: 0,
            submitted: 1,
            breadcrumbs: vec![(1, vec![mark("first", &[])])],
        };
        let info = DeviceLostInfo::new(snapshot, 0, Vec::new());
        assert_eq!(info.last_finished_pass, None);
        assert_eq!(info.last_started_pass.as_deref(), Some("first"));
        assert_eq!(info.summary("d"), "GPU device d lost (hang)");
    }
}
