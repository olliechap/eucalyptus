//! The client publishes the staging and readback gauges and charges the rings to
//! `MemTag::GpuStaging` each frame (RHI-23). Its own test binary, since the memory budgets are
//! process-wide.

use euc_client::{frame, Client, ClientDesc, Game};
use euc_memory::{MemTag, MemorySystem};
use euc_rhi::{
    Buffer, BufferDesc, BufferUsage, Device, READBACK_METRICS, STAGING_MEMORY_METRICS,
    STAGING_METRICS,
};

/// Uploads 3 MiB a frame into its own buffer, so the staging ring has something to hold.
struct Uploads {
    target: Option<Buffer>,
}

impl Game for Uploads {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        client.begin_frame();
        let device = client.renderer.device();
        let target = *self.target.get_or_insert_with(|| {
            device
                .create_buffer(&BufferDesc::new(
                    "staging_telemetry.test",
                    3 << 20,
                    BufferUsage::COPY_DST,
                ))
                .unwrap()
        });
        device
            .write_buffer(target, 0, &vec![1u8; 3 << 20])
            .map_err(|e| e.to_string())?;
        Ok(true)
    }
}

fn live_bytes(device: &Device) -> u64 {
    let staging = device.staging().stats();
    let readback = device.readback_stats();
    staging.pooled_bytes
        + staging.dedicated_bytes
        + readback.pooled_bytes
        + readback.dedicated_bytes
}

#[test]
fn staging_gauges_are_published_each_frame() {
    let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft").two_d();
    desc.width = 64;
    desc.height = 36;
    desc.silent = true;
    let mut client = Client::headless_for_test(desc).unwrap();
    let registry = client.metric_registry();
    for metric in STAGING_METRICS
        .iter()
        .chain(READBACK_METRICS)
        .chain(STAGING_MEMORY_METRICS)
    {
        assert!(
            registry.get(metric.name).is_some(),
            "{} registered",
            metric.name
        );
        assert!(
            !client.metrics().has_gauge(metric.name),
            "not before a frame"
        );
    }

    let mut game = Uploads { target: None };
    for _ in 0..3 {
        frame(&mut client, &mut game).unwrap();
        let device = client.renderer.device();
        let staging = device.staging().stats();
        let metrics = client.metrics();
        for metric in STAGING_METRICS
            .iter()
            .chain(READBACK_METRICS)
            .chain(STAGING_MEMORY_METRICS)
        {
            assert!(metrics.has_gauge(metric.name), "{} published", metric.name);
        }
        assert_eq!(
            metrics.gauge("euc.rhi.staging.capacity_bytes"),
            i64::try_from(staging.pooled_bytes + staging.dedicated_bytes).unwrap()
        );
        assert_eq!(
            metrics.gauge("euc.rhi.staging.grows_total"),
            i64::from(staging.grows)
        );
        let live = live_bytes(device);
        assert!(live >= 3 << 20, "the frame's upload is held");
        assert_eq!(
            metrics.gauge("euc.rhi.staging.charged_bytes"),
            i64::try_from(live).unwrap()
        );
        assert_eq!(MemorySystem::reserved_bytes(MemTag::GpuStaging), live);
    }

    // A closed client leaves nothing on the tag.
    drop(client);
    assert_eq!(MemorySystem::reserved_bytes(MemTag::GpuStaging), 0);
}
