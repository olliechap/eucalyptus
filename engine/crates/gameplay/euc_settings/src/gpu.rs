//! The probe on a real device: adapter facts from the RHI's adapter info and its canned timed
//! pass, run once per GPU before the first interactive frame.
//!
//! With no adapter (a headless server, a CI runner with no GPU driver) there is nothing to
//! probe, and the store keeps whatever it had.

use euc_reflect::settings::Tier;
use euc_rhi::{
    run_timed_pass, start_timed_pass, AdapterInfo, Device, DeviceType, GpuVendor, TimedPassDesc,
    TimedPassProbe,
};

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
        phone: false,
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

/// [`crate::device_facts`] without waiting, for a page (SET-14), where [`adapter_facts`] cannot
/// run its timed pass. The canned pass starts at once ([`start_timed_pass`]) and
/// [`PendingFacts::poll`] answers once its timestamps are back, a few frames later. A software
/// adapter, or a device that cannot time the pass without waiting (no GPU timestamps), answers
/// on the first poll with the adapter info's facts alone.
pub struct PendingFacts {
    facts: AdapterFacts,
    pass: Option<TimedPassProbe>,
    answered: bool,
    polls: u32,
    give_up_after: u32,
}

/// Polls after which [`PendingFacts`] stops waiting for a timed pass whose readback never lands
/// (a lost device) and answers without it (SET-15): 600, ten seconds at 60 frames a second.
pub const PROBE_GIVE_UP_POLLS: u32 = 600;

/// Starts [`PendingFacts`] for `device` with the default pass. Never blocks.
pub fn start_device_facts(device: &Device) -> PendingFacts {
    start_device_facts_with(device, &TimedPassDesc::default())
}

/// [`start_device_facts`] with the pass `desc`; its `budget` does not apply, since nothing waits.
pub fn start_device_facts_with(device: &Device, desc: &TimedPassDesc) -> PendingFacts {
    PendingFacts::start(device, facts_from_info(device.info()), desc)
}

impl PendingFacts {
    /// Times the pass on `device` for `facts` the caller already has (usually
    /// [`facts_from_info`]); a software adapter is never timed.
    pub fn start(device: &Device, facts: AdapterFacts, desc: &TimedPassDesc) -> Self {
        let pass = (facts.kind != AdapterKind::Software)
            .then(|| start_timed_pass(device, desc).ok())
            .flatten();
        Self {
            facts,
            pass,
            answered: false,
            polls: 0,
            give_up_after: PROBE_GIVE_UP_POLLS,
        }
    }

    /// The same, giving up after `polls` polls instead of [`PROBE_GIVE_UP_POLLS`].
    pub fn give_up_after(mut self, polls: u32) -> Self {
        self.give_up_after = polls;
        self
    }

    /// `Some` once the facts are known: `Some(None)` when the probe still cannot rank the GPU
    /// (see [`crate::known_facts`]). `None` while the pass is on the GPU, and after the answer.
    /// Never blocks; call it once a frame.
    pub fn poll(&mut self) -> Option<Option<AdapterFacts>> {
        if self.answered {
            return None;
        }
        if let Some(pass) = &mut self.pass {
            self.polls += 1;
            match pass.poll() {
                Some(timed) => self.facts.pass_us = timed.ok().map(|pass| pass.frame_us()),
                // The readback never landed: answer without the pass, so the GPU reads as
                // unranked where memory cannot rank it, and stop polling.
                None if self.polls >= self.give_up_after => self.facts.pass_us = None,
                None => return None,
            }
            self.pass = None;
        }
        self.answered = true;
        Some(crate::known_facts(self.facts.clone()))
    }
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
