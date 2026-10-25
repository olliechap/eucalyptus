//! The installed game's PSO warm-up on the game's device, in one call, on every launch.
//!
//! A package carries the PSO payload its materials need, in `pso/` beside `content/`
//! (`euc-materials pso-payload` writes it with no GPU, and `euc-package package --pso` packs
//! it). [`warm_pipelines`] finds the package root from the running executable and checks the
//! payload against the package manifest ([`PsoWarmup::checked_install`]). Then:
//!
//! - **The first launch**, and again after a driver change, a payload change or an interrupted
//!   run, walks the payload and compiles every pipeline on the game's device through
//!   `euc_materials::PsoPrewarmer`, blocking, before the material runtime asks for them. It
//!   writes the RHI's on-disk pipeline cache (`rhi.pso_cache_path`, RHI-05) and only then
//!   records in the player's cache folder that it ran for this driver.
//! - **Every later launch** reads that record and starts a background boot walk instead
//!   ([`BootWarmup`]): each pipeline is requested without waiting, the RHI's compile worker
//!   builds it from the on-disk cache (the driver's blob where the backend has one, Vulkan
//!   today), and a run-time request for the same pipeline shares its handle. A menu shows
//!   [`BootWarmup::progress`]. Nothing blocks the first frame.
//!
//! Run from cargo there is no package, and it does nothing.
//!
//! A game calls it once, after it makes its device:
//!
//! ```ignore
//! euc_package::prewarm::warm_pipelines("lift-shaft", &device);
//! ```
//!
//! The payload holds whatever materials the game's package was cooked with, so a game with
//! materials of its own adds them when the payload is written, not here.

use std::ops::ControlFlow;
use std::path::Path;
use std::time::Instant;

use std::time::Duration;

use euc_materials::PsoPrewarmer;
use euc_platform::{known_dir, KnownDir};
use euc_rhi::{Device, PipelineHandle, PipelineStatus};

use crate::warmup::{
    DriverId, PipelinePrewarm, PsoEntry, PsoWarmup, WarmupOutcome, WarmupProgress, WarmupReport,
    WarmupStatus,
};
use crate::{install_root, PackageError};

/// The warm-up's record, in the player's cache folder.
pub const PSO_WARMUP_RECORD: &str = "pso_warmup.ron";

/// This launch's PSO warm-up of the running game's package on `device`, before the first
/// frame: the blocking walk on a first launch, or the background boot walk on a later one.
/// `game` names the player's cache folder (`euc_platform::known_dir`), such as the game's
/// folder name. `None` when the game is not running from a package (from cargo), or the
/// package has no payload. A problem is printed, never fatal: the material runtime compiles
/// whatever the warm-up did not.
pub fn warm_pipelines(game: &str, device: &Device) -> Option<LaunchWarmup> {
    let exe = std::env::current_exe().ok()?;
    let root = install_root(&exe)?;
    let record = match known_dir(game, KnownDir::Cache) {
        Ok(dir) => dir.join(PSO_WARMUP_RECORD),
        Err(e) => {
            eprintln!("{game}: PSO warm-up skipped, no cache folder: {e}");
            return None;
        }
    };
    let started = Instant::now();
    match launch_install(&root, device, &record, &mut |_| ControlFlow::Continue(())) {
        Ok(Some(launch)) => {
            if launch.report.outcome == WarmupOutcome::Finished {
                eprintln!(
                    "{game}: PSO warm-up compiled {} of {} pipelines in {} ms ({} failed)",
                    launch.report.prewarmed,
                    launch.report.total,
                    started.elapsed().as_millis(),
                    launch.report.failed.len()
                );
            }
            Some(launch)
        }
        Ok(None) => None,
        Err(e) => {
            eprintln!("{game}: PSO warm-up: {e}");
            None
        }
    }
}

/// What a launch's warm-up did: the blocking walk's report, and on a later launch the boot
/// walk it started.
pub struct LaunchWarmup {
    /// `AlreadyDone` on a later launch, with nothing prewarmed by the blocking walk.
    pub report: WarmupReport,
    pub boot: Option<BootWarmup>,
}

/// This launch's warm-up of the package at `root` on `device`, recorded at `record`: the
/// blocking walk ([`warm_install_with`], with `progress`) unless the record says this payload
/// is warm for this driver, and then the background boot walk. `None` when the package has no
/// payload.
pub fn launch_install(
    root: &Path,
    device: &Device,
    record: &Path,
    progress: &mut dyn FnMut(&WarmupProgress) -> ControlFlow<()>,
) -> Result<Option<LaunchWarmup>, PackageError> {
    let Some(payload) = PsoWarmup::checked_install(root, record)? else {
        return Ok(None);
    };
    if payload.warmup.status(&driver_id(device)) != WarmupStatus::Done {
        return Ok(
            walk(&payload, device, progress)?.map(|report| LaunchWarmup { report, boot: None })
        );
    }
    let prewarmer = PsoPrewarmer::from_payload(device, &payload.dir)
        .map_err(|e| PackageError::Warmup(e.to_string()))?;
    let boot = BootWarmup::start(device, &prewarmer, payload.warmup.entries());
    let total = boot.total;
    Ok(Some(LaunchWarmup {
        report: WarmupReport {
            outcome: WarmupOutcome::AlreadyDone,
            total,
            done: total,
            prewarmed: 0,
            failed: Vec::new(),
        },
        boot: Some(boot),
    }))
}

/// A later launch's boot walk: every pipeline of the payload requested from the RHI's compile
/// worker without waiting. A pipeline the runtime asks for meanwhile shares its handle.
pub struct BootWarmup {
    device: Device,
    handles: Vec<PipelineHandle>,
    /// Entries that could not even be requested (a record the RHI refused).
    refused: u32,
    total: u32,
}

impl BootWarmup {
    /// Requests every entry of `entries` through `prewarmer`.
    pub fn start(device: &Device, prewarmer: &PsoPrewarmer, entries: &[PsoEntry]) -> Self {
        let mut handles = Vec::with_capacity(entries.len());
        let mut refused = 0;
        for entry in entries {
            match prewarmer.request_entry(&entry.text) {
                Ok(handle) => handles.push(handle),
                Err(_) => refused += 1,
            }
        }
        Self {
            device: device.clone(),
            handles,
            refused,
            total: entries.len() as u32,
        }
    }

    /// Pipelines no longer compiling, for a menu. `done` never goes down: a pipeline only
    /// leaves pending.
    pub fn progress(&self) -> WarmupProgress {
        let cache = self.device.pipeline_cache();
        let mut progress = WarmupProgress {
            done: self.refused,
            total: self.total,
            failed: self.refused,
        };
        for handle in &self.handles {
            match cache.status(*handle) {
                PipelineStatus::Pending => {}
                PipelineStatus::Ready => progress.done += 1,
                PipelineStatus::Failed => {
                    progress.done += 1;
                    progress.failed += 1;
                }
            }
        }
        progress
    }

    pub fn is_finished(&self) -> bool {
        let progress = self.progress();
        progress.done == progress.total
    }

    /// Waits up to `timeout` for each pipeline still compiling, then reports progress.
    pub fn wait(&self, timeout: Duration) -> WarmupProgress {
        let cache = self.device.pipeline_cache();
        for handle in &self.handles {
            cache.wait(*handle, timeout);
        }
        self.progress()
    }
}

/// The blocking walk of the package at `root` on `device`, recorded at `record`, unless the
/// record says it is done for this driver. It reads only a payload that passes
/// [`PsoWarmup::checked_install`], and writes the device's on-disk pipeline cache before it
/// records the walk finished. `None` when the package has no payload.
pub fn warm_install(
    root: &Path,
    device: &Device,
    record: &Path,
) -> Result<Option<WarmupReport>, PackageError> {
    warm_install_with(root, device, record, &mut |_| ControlFlow::Continue(()))
}

/// [`warm_install`] with a progress callback, as [`PsoWarmup::run`] takes, for a loading
/// screen. Returning `ControlFlow::Break` stops early and keeps the progress for next time.
pub fn warm_install_with(
    root: &Path,
    device: &Device,
    record: &Path,
    progress: &mut dyn FnMut(&WarmupProgress) -> ControlFlow<()>,
) -> Result<Option<WarmupReport>, PackageError> {
    match PsoWarmup::checked_install(root, record)? {
        Some(payload) => walk(&payload, device, progress),
        None => Ok(None),
    }
}

/// The blocking walk of a checked payload.
fn walk(
    payload: &crate::warmup::InstalledPayload,
    device: &Device,
    progress: &mut dyn FnMut(&WarmupProgress) -> ControlFlow<()>,
) -> Result<Option<WarmupReport>, PackageError> {
    let driver = driver_id(device);
    // The blobs load only when there is work to do.
    let prewarmer = match payload.warmup.status(&driver) {
        WarmupStatus::Done => None,
        WarmupStatus::Needed(_) => Some(
            PsoPrewarmer::from_payload(device, &payload.dir)
                .map_err(|e| PackageError::Warmup(e.to_string()))?,
        ),
    };
    let mut prewarm = InstallPrewarm {
        driver,
        device,
        prewarmer,
    };
    payload.warmup.run(&mut prewarm, progress).map(Some)
}

/// The blocking walk's hook: compiles each entry and waits, and when the walk ends writes the
/// RHI's on-disk pipeline cache, so the record says done only once the cache file is written.
struct InstallPrewarm<'a> {
    driver: DriverId,
    device: &'a Device,
    prewarmer: Option<PsoPrewarmer>,
}

impl PipelinePrewarm for InstallPrewarm<'_> {
    fn driver(&self) -> DriverId {
        self.driver.clone()
    }

    fn prewarm(&mut self, entry: &PsoEntry) -> Result<(), String> {
        match &self.prewarmer {
            Some(prewarmer) => prewarmer
                .prewarm_entry(&entry.text)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            None => Err("the payload is not loaded".into()),
        }
    }

    fn finish(&mut self) -> Result<(), String> {
        // A device with no cache path (`rhi.pso_cache_path` empty and no cache folder, or the
        // web) keeps its pipelines in memory only.
        let cache = self.device.pipeline_cache();
        if cache.disk_report().is_none() {
            return Ok(());
        }
        cache
            .save_to_disk()
            .map(|_| ())
            .map_err(|e| format!("pipeline cache: {e}"))
    }
}

/// The adapter and driver the warm-up record is kept for.
pub fn driver_id(device: &Device) -> DriverId {
    let info = device.info();
    DriverId {
        backend: format!("{:?}", info.backend).to_lowercase(),
        vendor: info.vendor_id,
        device: info.device_id,
        driver_version: info.driver_version.clone(),
    }
}
