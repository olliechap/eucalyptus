//! The probe on a real device: adapter facts from the RHI's adapter info and its canned timed
//! pass, run once per GPU before the first interactive frame.
//!
//! With no adapter (a headless server, a CI runner with no GPU driver) there is nothing to
//! probe, and the store keeps whatever it had.

use euc_reflect::settings::Tier;
use euc_rhi::{run_timed_pass, AdapterInfo, Device, DeviceType, GpuVendor, TimedPassDesc};

use crate::probe::{AdapterCaps, AdapterFacts, AdapterKind};
use crate::store::SettingsStore;
use crate::SettingsError;

/// The facts the adapter info gives, without the timed pass.
pub fn facts_from_info(info: &AdapterInfo) -> AdapterFacts {
    let kind = match (info.vendor, info.device_type) {
        (GpuVendor::Software, _) | (_, DeviceType::Cpu) => AdapterKind::Software,
        (_, DeviceType::Discrete) => AdapterKind::Discrete,
        (_, DeviceType::Integrated) => AdapterKind::Integrated,
        (_, DeviceType::Virtual | DeviceType::Other) => AdapterKind::Unknown,
    };
    AdapterFacts {
        name: info.name.clone(),
        vendor: info.vendor_id,
        kind,
        vram_mb: info.dedicated_memory_bytes / (1024 * 1024),
        caps: AdapterCaps {
            ray_tracing: info.caps.ray_query || info.caps.ray_pipelines,
            mesh_shaders: info.caps.mesh_shaders,
            bindless: info.caps.bindless,
        },
        handheld: false,
        pass_us: None,
    }
}

/// The facts for `device`, with the canned timed pass (`desc`) unless the adapter is a
/// software rasteriser, which gets Low either way. A pass that cannot be built leaves
/// [`AdapterFacts::pass_us`] empty, and memory alone decides.
pub fn adapter_facts_with(device: &Device, desc: &TimedPassDesc) -> AdapterFacts {
    let mut facts = facts_from_info(device.info());
    if facts.kind != AdapterKind::Software {
        facts.pass_us = run_timed_pass(device, desc)
            .ok()
            .map(|pass| pass.frame_us());
    }
    facts
}

/// [`adapter_facts_with`] with the default pass: 1280×720, up to eight passes in 300 ms.
pub fn adapter_facts(device: &Device) -> AdapterFacts {
    adapter_facts_with(device, &TimedPassDesc::default())
}

impl SettingsStore {
    /// The recommended preset for `device`'s GPU. The cache answers when its name is the one
    /// probed before; a new GPU runs the timed pass and is cached (and saved).
    pub fn probe_device(&mut self, device: &Device) -> Result<Tier, SettingsError> {
        self.probe_device_with(device, &TimedPassDesc::default())
    }

    pub fn probe_device_with(
        &mut self,
        device: &Device,
        desc: &TimedPassDesc,
    ) -> Result<Tier, SettingsError> {
        let name = device.info().name.clone();
        self.probe_with(&name, || adapter_facts_with(device, desc))
    }

    /// Probes the best adapter without a window. `None` when the machine has no adapter or
    /// its device cannot be opened, so a headless run skips the probe and keeps the cached
    /// recommendation.
    pub fn probe_headless(&mut self) -> Result<Option<Tier>, SettingsError> {
        match Device::headless() {
            Ok(device) => self.probe_device(&device).map(Some),
            Err(_) => Ok(None),
        }
    }
}
