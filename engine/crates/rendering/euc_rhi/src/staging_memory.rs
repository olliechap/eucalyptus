//! What the staging and readback rings hold, in the client's gauges and the memory budgets
//! (RHI-23).
//!
//! The client owns one [`StagingTelemetry`] per device and runs it once a frame, after the
//! device's frame has ended and before the process's memory frame ends. It charges the bytes the
//! two rings keep alive to `MemTag::GpuStaging`, so CPU-visible upload and readback memory counts
//! in the process's budgets and pressure (the memory spec's "GPU staging accounting"); it gives
//! back the staging ring's idle chunks at once when pressure rises; and it publishes the
//! `euc.rhi.staging.*` and `euc.rhi.readback.*` gauges.

use euc_diagnostics::{MetricDesc, Metrics};
use euc_memory::{MemTag, MemorySystem, PressureLevel, PressureScope};

use crate::readback::publish_readback;
use crate::staging::publish_staging;
use crate::Device;

/// The telemetry's own gauges, beside [`crate::STAGING_METRICS`] and [`crate::READBACK_METRICS`].
pub const STAGING_MEMORY_METRICS: &[MetricDesc] = &[
    MetricDesc::gauge(
        "euc.rhi.staging.charged_bytes",
        "bytes",
        "Staging and readback bytes charged to GpuStaging.",
    ),
    MetricDesc::gauge(
        "euc.rhi.staging.pressure_trims_total",
        "count",
        "Staging trims memory pressure started.",
    ),
    MetricDesc::gauge(
        "euc.rhi.staging.charge_refusals_total",
        "count",
        "GpuStaging reservations refused.",
    ),
];

/// What a [`StagingTelemetry`] has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StagingTelemetryStats {
    /// Held on `MemTag::GpuStaging` now.
    pub charged_bytes: u64,
    /// Reservations refused; each kept the charge it had.
    pub charge_refusals: u32,
    /// Trims a rise in pressure, or a refusal, started.
    pub pressure_trims: u32,
    /// Chunks those trims destroyed.
    pub chunks_trimmed: u32,
    /// The level the last frame read: the worse of the global scope's and `GpuStaging`'s, and
    /// Hard in a frame whose reservation was refused.
    pub level: PressureLevel,
}

/// Charges a device's staging and readback rings to `MemTag::GpuStaging`, trims the staging ring
/// when pressure rises, and publishes the rings' gauges. One per device; dropping it releases
/// its charge.
#[derive(Debug, Default)]
pub struct StagingTelemetry {
    stats: StagingTelemetryStats,
}

impl StagingTelemetry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Once a frame, after `Device::end_frame`. Charges what the rings hold now, reads the
    /// pressure, trims the staging ring's free chunks when the level rises to Soft or above or
    /// the charge was refused, releases what the trim gave back, and sets every gauge in
    /// `metrics`.
    pub fn end_frame(&mut self, device: &Device, metrics: &Metrics) {
        let refused = !self.charge(live_bytes(device));
        let level = [
            MemorySystem::scope_pressure(PressureScope::Global).level,
            MemorySystem::scope_pressure(PressureScope::Tag(MemTag::GpuStaging)).level,
            if refused {
                PressureLevel::Hard
            } else {
                PressureLevel::Ok
            },
        ]
        .into_iter()
        .max()
        .unwrap_or_default();
        // A rise trims; so does a refusal, since the ring has outgrown its budget and the level
        // a refusal holds at Hard would otherwise never rise again to give back what frees later.
        if level >= PressureLevel::Soft && (level > self.stats.level || refused) {
            self.stats.pressure_trims += 1;
            self.stats.chunks_trimmed += device.staging().trim();
            // Release what the trim gave back. Never a reservation: after a refusal the rings
            // may still hold more than was charged, and that growth stays uncharged.
            let live = live_bytes(device);
            if live < self.stats.charged_bytes {
                self.charge(live);
            }
        }
        self.stats.level = level;

        publish_staging(metrics, &device.staging().stats());
        publish_readback(metrics, &device.readback_stats());
        let gauge = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        let values = [
            gauge(self.stats.charged_bytes),
            i64::from(self.stats.pressure_trims),
            i64::from(self.stats.charge_refusals),
        ];
        for (desc, value) in STAGING_MEMORY_METRICS.iter().zip(values) {
            metrics.set_gauge(desc.name, value);
        }
    }

    pub fn stats(&self) -> StagingTelemetryStats {
        self.stats
    }

    /// Moves the charge to `bytes`: reserves the growth or releases the shrink. A refused
    /// reservation keeps the charge it had and returns false.
    fn charge(&mut self, bytes: u64) -> bool {
        let held = self.stats.charged_bytes;
        if bytes > held {
            if MemorySystem::try_reserve(MemTag::GpuStaging, bytes - held).is_err() {
                self.stats.charge_refusals += 1;
                return false;
            }
        } else if bytes < held {
            MemorySystem::release(MemTag::GpuStaging, held - bytes);
        }
        self.stats.charged_bytes = bytes;
        true
    }
}

impl Drop for StagingTelemetry {
    fn drop(&mut self) {
        if self.stats.charged_bytes > 0 {
            MemorySystem::release(MemTag::GpuStaging, self.stats.charged_bytes);
        }
    }
}

/// Bytes the device's two rings keep alive: upload chunks (or the write-through backing's CPU
/// arenas) and readback chunks, pooled and dedicated.
fn live_bytes(device: &Device) -> u64 {
    let staging = device.staging().stats();
    let readback = device.readback_stats();
    staging.pooled_bytes
        + staging.dedicated_bytes
        + readback.pooled_bytes
        + readback.dedicated_bytes
}
