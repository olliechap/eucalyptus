//! The helpers the included area files use, on the Vulkan backend.

#![allow(dead_code)]

use std::time::Duration;

use euc_rhi::{gpu_required, DeviceDesc, InstanceDesc, QueueKind, RhiError, REQUIRE_GPU_VAR};
use euc_rhi_vulkan::{CommandEncoder, Device, Instance};

/// How long a test waits for the GPU before it calls it a failure.
pub const WAIT: Duration = Duration::from_secs(60);

/// A device on the best Vulkan adapter, with the validation layer on when it is installed, or
/// `None` when the machine has none (the test then passes), unless `EUC_REQUIRE_GPU=1`.
pub fn device() -> Option<Device> {
    device_with(&DeviceDesc::default())
}

pub fn device_with(desc: &DeviceDesc) -> Option<Device> {
    static NAMED: std::sync::Once = std::sync::Once::new();
    let instance = Instance::new(&InstanceDesc {
        api_validation: true,
        ..InstanceDesc::default()
    })
    .unwrap_or_else(|err| panic!("instance: {err}"));
    let Some(best) = instance.best_adapter() else {
        assert!(
            !gpu_required(),
            "{REQUIRE_GPU_VAR}=1 but this machine has no Vulkan 1.3 adapter"
        );
        return None;
    };
    match instance.create_device(best, desc) {
        Ok(device) => {
            NAMED.call_once(|| {
                use std::io::Write;
                let info = device.info();
                let _ = writeln!(
                    std::io::stderr(),
                    "Vulkan CTS runs on {:?} ({:?}, driver {:?}), validation layer {}",
                    info.name,
                    info.device_type,
                    info.driver_version,
                    if device.validation_layer() {
                        "on"
                    } else {
                        "not installed"
                    }
                );
            });
            Some(device)
        }
        Err(RhiError::NoAdapter) if !gpu_required() => None,
        Err(err) => panic!("device: {err}"),
    }
}

pub fn no_errors(device: &Device) {
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

/// Records with `f` and submits on the graphics queue.
pub fn submit(device: &Device, f: impl FnOnce(&mut CommandEncoder)) -> u64 {
    let mut encoder = device.encoder(QueueKind::Graphics);
    f(&mut encoder);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap()
}
