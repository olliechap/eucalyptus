//! The installed game's first launch: the PSO warm-up on the game's device, in one call.
//!
//! A package carries the PSO payload its materials need, in `pso/` beside `content/`
//! (`euc-materials pso-payload` writes it with no GPU, and `euc-package package --pso` packs
//! it). On the first launch, and again after a driver or payload change, [`warm_pipelines`]
//! finds the package root from the running executable, checks the payload against the package
//! manifest ([`PsoWarmup::checked_install`]), and compiles every pipeline of it on the game's
//! device through `euc_materials::PsoPrewarmer`, before the material runtime asks for them. It
//! records in the player's cache folder that it ran for this driver; later launches read the
//! record and skip it, and the driver's own shader cache keeps what it compiled. Run from cargo
//! there is no package, and it does nothing.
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

use euc_materials::PsoPrewarmer;
use euc_platform::{known_dir, KnownDir};
use euc_rhi::Device;

use crate::warmup::{
    DriverId, PrewarmFn, PsoEntry, PsoWarmup, WarmupOutcome, WarmupProgress, WarmupReport,
    WarmupStatus,
};
use crate::{install_root, PackageError};

/// The warm-up's record, in the player's cache folder.
pub const PSO_WARMUP_RECORD: &str = "pso_warmup.ron";

/// The PSO warm-up of the running game's package on `device`, before the first frame. `game`
/// names the player's cache folder (`euc_platform::known_dir`), such as the game's folder name.
/// `None` when the game is not running from a package (from cargo), or the package has no
/// payload. A problem is printed, never fatal: the material runtime compiles whatever the
/// warm-up did not.
pub fn warm_pipelines(game: &str, device: &Device) -> Option<WarmupReport> {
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
    match warm_install(&root, device, &record) {
        Ok(Some(report)) => {
            if report.outcome == WarmupOutcome::Finished {
                eprintln!(
                    "{game}: PSO warm-up compiled {} of {} pipelines in {} ms ({} failed)",
                    report.prewarmed,
                    report.total,
                    started.elapsed().as_millis(),
                    report.failed.len()
                );
            }
            Some(report)
        }
        Ok(None) => None,
        Err(e) => {
            eprintln!("{game}: PSO warm-up: {e}");
            None
        }
    }
}

/// The warm-up of the package at `root` on `device`, recorded at `record`. It reads only a
/// payload that passes [`PsoWarmup::checked_install`]. `None` when the package has no payload.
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
    let Some(payload) = PsoWarmup::checked_install(root, record)? else {
        return Ok(None);
    };
    let driver = driver_id(device);
    // The blobs load only when there is work to do.
    let prewarmer = match payload.warmup.status(&driver) {
        WarmupStatus::Done => None,
        WarmupStatus::Needed(_) => Some(
            PsoPrewarmer::from_payload(device, &payload.dir)
                .map_err(|e| PackageError::Warmup(e.to_string()))?,
        ),
    };
    let mut prewarm = PrewarmFn::new(driver, |entry: &PsoEntry| match &prewarmer {
        Some(prewarmer) => prewarmer
            .prewarm_entry(&entry.text)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        None => Err("the payload is not loaded".into()),
    });
    payload.warmup.run(&mut prewarm, progress).map(Some)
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
