//! The rings charged to `MemTag::GpuStaging`, their gauges, and the trim on pressure (RHI-23).
//! Its own test binary: the memory budgets are process-wide. Runs on whatever adapter is present
//! (lavapipe here) on both staging backings, and returns early when the machine has no adapter.

use std::sync::{Mutex, MutexGuard, PoisonError};

use euc_diagnostics::Metrics;
use euc_memory::{MemTag, MemoryBudget, MemorySystem, PressureLevel, PressureScope};
use euc_rhi::*;

const BACKINGS: [StagingBacking; 2] = [StagingBacking::Mapped, StagingBacking::WriteThrough];
const MIB: u64 = 1 << 20;

/// The tests share the process's budgets: one at a time, and each leaves none behind.
static BUDGETS: Mutex<()> = Mutex::new(());

struct Budgets(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Budgets {
    fn take() -> Self {
        let guard = BUDGETS.lock().unwrap_or_else(PoisonError::into_inner);
        MemorySystem::init(Vec::new());
        Budgets(guard)
    }

    fn set(&self, soft_bytes: u64, hard_bytes: u64) {
        MemorySystem::init(vec![MemoryBudget {
            tag: MemTag::GpuStaging,
            soft_bytes,
            hard_bytes,
        }]);
    }
}

impl Drop for Budgets {
    fn drop(&mut self) {
        MemorySystem::init(Vec::new());
    }
}

fn device_on(backing: StagingBacking) -> Option<Device> {
    let desc = DeviceDesc {
        staging: StagingDesc {
            backing,
            ..StagingDesc::default()
        },
        ..DeviceDesc::for_test()
    };
    Device::for_test(Device::headless_with(&desc))
}

fn buffer(device: &Device, size: u64) -> Buffer {
    device
        .create_buffer(&BufferDesc::new(
            "staging_memory.test",
            size,
            BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
        ))
        .unwrap()
}

/// Three 3 MiB uploads: three pooled chunks, since two never share a 4 MiB one.
fn grow(device: &Device, target: Buffer) {
    for k in 0..3u8 {
        device.write_buffer(target, 0, &vec![k; 3 << 20]).unwrap();
    }
}

fn staging_live(device: &Device) -> u64 {
    let s = device.staging().stats();
    s.pooled_bytes + s.dedicated_bytes
}

fn readback_live(device: &Device) -> u64 {
    let r = device.readback_stats();
    r.pooled_bytes + r.dedicated_bytes
}

fn gauge_u64(metrics: &Metrics, name: &str) -> u64 {
    assert!(metrics.has_gauge(name), "{name} published");
    u64::try_from(metrics.gauge(name)).unwrap()
}

/// Every gauge equals the device's rings, and the tag holds exactly what the telemetry charged.
fn check_gauges(device: &Device, telemetry: &StagingTelemetry, metrics: &Metrics) {
    let staging = device.staging().stats();
    let readback = device.readback_stats();
    for desc in STAGING_METRICS
        .iter()
        .chain(READBACK_METRICS)
        .chain(STAGING_MEMORY_METRICS)
    {
        assert!(metrics.has_gauge(desc.name), "{} published", desc.name);
    }
    let staging_cap = gauge_u64(metrics, "euc.rhi.staging.capacity_bytes");
    assert_eq!(staging_cap, staging_live(device), "{staging:?}");
    assert_eq!(
        gauge_u64(metrics, "euc.rhi.staging.in_flight_bytes"),
        staging.in_flight_bytes
    );
    assert_eq!(
        gauge_u64(metrics, "euc.rhi.staging.frame_bytes"),
        staging.frame_bytes
    );
    assert_eq!(
        gauge_u64(metrics, "euc.rhi.staging.grows_total"),
        u64::from(staging.grows)
    );
    assert_eq!(
        gauge_u64(metrics, "euc.rhi.readback.capacity_bytes"),
        readback_live(device),
        "{readback:?}"
    );
    let charged = telemetry.stats().charged_bytes;
    assert_eq!(charged, staging_live(device) + readback_live(device));
    assert_eq!(gauge_u64(metrics, "euc.rhi.staging.charged_bytes"), charged);
    assert_eq!(MemorySystem::reserved_bytes(MemTag::GpuStaging), charged);
}

#[test]
fn staging_gauges_follow_the_ring() {
    let _budgets = Budgets::take();
    for backing in BACKINGS {
        let Some(device) = device_on(backing) else {
            return;
        };
        assert_eq!(MemorySystem::reserved_bytes(MemTag::GpuStaging), 0);
        let metrics = Metrics::new();
        let mut telemetry = StagingTelemetry::new();
        let target = buffer(&device, 16 * MIB);

        // Three pooled chunks and a pooled readback chunk.
        grow(&device, target);
        assert_eq!(device.read_buffer(target, 0, 1024).unwrap(), [2u8; 1024]);
        device.end_frame(0);
        telemetry.end_frame(&device, &metrics);
        check_gauges(&device, &telemetry, &metrics);
        assert!(device.staging().stats().pooled_chunks >= 3);
        assert!(telemetry.stats().charged_bytes >= 12 * MIB);
        assert!(gauge_u64(&metrics, "euc.rhi.staging.frame_bytes") >= 9 * MIB);

        // A dedicated chunk is charged while it lives and released once it retires.
        let pooled = telemetry.stats().charged_bytes;
        device.write_buffer(target, 0, &vec![7; 10 << 20]).unwrap();
        device.end_frame(1);
        telemetry.end_frame(&device, &metrics);
        check_gauges(&device, &telemetry, &metrics);
        assert_eq!(telemetry.stats().charged_bytes, pooled + 10 * MIB);
        device.wait_idle().unwrap();
        device.end_frame(2);
        telemetry.end_frame(&device, &metrics);
        check_gauges(&device, &telemetry, &metrics);
        assert_eq!(telemetry.stats().charged_bytes, pooled);

        // No budgets, no pressure: nothing was trimmed or refused.
        let stats = telemetry.stats();
        assert_eq!(stats.level, PressureLevel::Ok);
        assert_eq!((stats.pressure_trims, stats.charge_refusals), (0, 0));
        assert_eq!(device.staging().stats().trims, 0);

        // A closed client leaves nothing on the tag.
        drop(telemetry);
        assert_eq!(MemorySystem::reserved_bytes(MemTag::GpuStaging), 0);
    }
}

/// Ends the device's frame, then the telemetry's, and checks every gauge.
fn end_frame(
    device: &Device,
    telemetry: &mut StagingTelemetry,
    metrics: &Metrics,
    frame: &mut u64,
) {
    device.end_frame(*frame);
    *frame += 1;
    telemetry.end_frame(device, metrics);
    check_gauges(device, telemetry, metrics);
}

#[test]
fn pressure_trims_idle_chunks() {
    let budgets = Budgets::take();
    for backing in BACKINGS {
        let Some(device) = device_on(backing) else {
            return;
        };
        MemorySystem::init(Vec::new());
        let metrics = Metrics::new();
        let mut telemetry = StagingTelemetry::new();
        let target = buffer(&device, 16 * MIB);
        let mut frame = 0;

        // Grown, retired and idle, with no pressure: kept.
        grow(&device, target);
        device.read_buffer(target, 0, 1024).unwrap();
        device.wait_idle().unwrap();
        end_frame(&device, &mut telemetry, &metrics, &mut frame);
        let chunks = device.staging().stats().pooled_chunks;
        assert!(chunks >= 3);
        assert_eq!(telemetry.stats().pressure_trims, 0);

        // A soft budget under the charge: the rise trims every free chunk.
        budgets.set(1, u64::MAX / 2);
        end_frame(&device, &mut telemetry, &metrics, &mut frame);
        let staging = device.staging().stats();
        assert_eq!((staging.pooled_chunks, staging.pooled_bytes), (0, 0));
        assert_eq!(staging.trims, chunks);
        let stats = telemetry.stats();
        assert_eq!(stats.level, PressureLevel::Soft);
        assert_eq!((stats.pressure_trims, stats.chunks_trimmed), (1, chunks));
        assert_eq!(stats.charged_bytes, readback_live(&device));
        assert_eq!(
            gauge_u64(&metrics, "euc.rhi.staging.pressure_trims_total"),
            1
        );

        // Held at Soft: chunks that grow and go idle again are kept.
        grow(&device, target);
        device.wait_idle().unwrap();
        end_frame(&device, &mut telemetry, &metrics, &mut frame);
        assert_eq!(telemetry.stats().level, PressureLevel::Soft);
        assert_eq!(telemetry.stats().pressure_trims, 1);
        let chunks = device.staging().stats().pooled_chunks;
        assert!(chunks >= 3);

        // A hard budget 2 MiB over the charge (soft at hard): the level falls back to Ok.
        let held = telemetry.stats().charged_bytes;
        let hard = held + 2 * MIB;
        budgets.set(hard, hard);
        end_frame(&device, &mut telemetry, &metrics, &mut frame);
        assert_eq!(telemetry.stats().level, PressureLevel::Ok);
        let trims = telemetry.stats().pressure_trims;

        // Every free chunk taken, and one more grown: the growth is refused, the old charge is
        // kept, and the trim it starts finds nothing idle.
        grow(&device, target);
        device.write_buffer(target, 0, &vec![9; 3 << 20]).unwrap();
        device.end_frame(frame);
        frame += 1;
        telemetry.end_frame(&device, &metrics);
        let stats = telemetry.stats();
        assert_eq!(stats.charge_refusals, 1, "{backing:?} {stats:?}");
        assert_eq!(stats.level, PressureLevel::Hard);
        assert_eq!(
            stats.charged_bytes, held,
            "the refused growth is not charged"
        );
        assert_eq!(MemorySystem::reserved_bytes(MemTag::GpuStaging), held);
        assert_eq!(gauge_u64(&metrics, "euc.rhi.staging.charged_bytes"), held);
        assert!(staging_live(&device) + readback_live(&device) > hard);
        assert_eq!(stats.pressure_trims, trims + 1);
        assert_eq!(device.staging().stats().pooled_chunks, chunks + 1);
        assert_eq!(
            gauge_u64(&metrics, "euc.rhi.staging.charge_refusals_total"),
            1
        );

        // Once they retire, the next refusal (still Hard, no rise) trims what went idle, and the
        // charge follows the ring down.
        device.wait_idle().unwrap();
        end_frame(&device, &mut telemetry, &metrics, &mut frame);
        let stats = telemetry.stats();
        assert_eq!(stats.charge_refusals, 2);
        assert_eq!(stats.pressure_trims, trims + 2);
        assert_eq!(device.staging().stats().pooled_chunks, 0);
        assert_eq!(stats.charged_bytes, readback_live(&device));

        // Growth larger than the whole hard budget: the memory system does not latch that
        // refusal as pressure, but the telemetry still reads it as Hard and trims.
        budgets.set(MIB, MIB);
        end_frame(&device, &mut telemetry, &metrics, &mut frame);
        assert_eq!(telemetry.stats().level, PressureLevel::Ok);
        device.write_buffer(target, 0, &vec![5; 3 << 20]).unwrap();
        device.wait_idle().unwrap();
        end_frame(&device, &mut telemetry, &metrics, &mut frame);
        let stats = telemetry.stats();
        assert_eq!(stats.charge_refusals, 3);
        assert_eq!(
            MemorySystem::scope_pressure(PressureScope::Tag(MemTag::GpuStaging)).level,
            PressureLevel::Ok
        );
        assert_eq!(stats.level, PressureLevel::Hard);
        assert_eq!(stats.pressure_trims, trims + 3);
        assert_eq!(device.staging().stats().pooled_chunks, 0);

        drop(telemetry);
        assert_eq!(MemorySystem::reserved_bytes(MemTag::GpuStaging), 0);
    }
}
