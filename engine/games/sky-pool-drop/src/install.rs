//! The installed game's first launch: the PSO warm-up.
//!
//! The playtest package (`.github/workflows/playtest.yml`) carries the PSO payload the client's
//! materials need, in `pso/` beside `content/`. `examples/pso_payload.rs` writes it from
//! [`pso_cook`] with no GPU, and `mer-package package --pso` packs it. On the first launch, and
//! again after a driver or payload change, [`warm_pipelines`] compiles every pipeline of it on
//! the window's device before the material runtime asks for them, and records in the player's
//! cache folder that it ran for this driver. Later launches read the record and skip it; the
//! driver's own shader cache keeps what it compiled. Run from cargo there is no package, and it
//! does nothing.

use std::ops::ControlFlow;
use std::path::Path;
use std::time::Instant;

use mer_materials::{
    standard_material, MaterialDomain, MaterialError, MaterialSettings, PsoCook, PsoManifest,
    PsoPrewarmer,
};
use mer_package::warmup::{
    DriverId, PrewarmFn, PsoEntry, PsoWarmup, WarmupOutcome, WarmupReport, WarmupStatus,
};
use mer_package::{install_root, Digest, FileRole, PackageManifest, MANIFEST_FILE};
use mer_platform::{known_dir, KnownDir};
use mer_rhi::Device;

/// The warm-up's record, in the player's cache folder.
pub const PSO_WARMUP_RECORD: &str = "pso_warmup.ron";

/// The pipelines the client's material runtime requests: the standard Surface material with
/// the default material settings and no includes, as `client` builds it, in both cull states,
/// since the glTF files decide at run time which of their materials are double-sided.
pub fn pso_cook() -> Result<PsoCook, MaterialError> {
    let mut cook = PsoCook::new(MaterialSettings::default());
    let material = standard_material(MaterialDomain::Surface);
    let name = material.name.clone();
    cook.add_material(material)?;
    for two_sided in [false, true] {
        cook.add_cull(&name, two_sided)?;
    }
    Ok(cook)
}

/// Writes the PSO payload folder (`pso_manifest.ron` and `blobs/`) for the package.
pub fn write_pso_payload(dir: &Path) -> Result<PsoManifest, MaterialError> {
    pso_cook()?.cook(dir)
}

/// The PSO warm-up of the installed package on `device`, before the first frame: the first
/// launch compiles the payload's pipelines, later ones skip it until the driver or the payload
/// changes. `None` when the game is not running from a package (from cargo) or the package
/// has no payload. A problem is printed, never fatal: the material runtime compiles whatever
/// the warm-up did not.
pub fn warm_pipelines(device: &Device) -> Option<WarmupReport> {
    let exe = std::env::current_exe().ok()?;
    let root = install_root(&exe)?;
    let record = match known_dir("sky-pool-drop", KnownDir::Cache) {
        Ok(dir) => dir.join(PSO_WARMUP_RECORD),
        Err(e) => {
            eprintln!("sky-pool-drop: PSO warm-up skipped, no cache folder: {e}");
            return None;
        }
    };
    let started = Instant::now();
    match warm_install(&root, device, &record) {
        Ok(Some(report)) => {
            if report.outcome == WarmupOutcome::Finished {
                eprintln!(
                    "sky-pool-drop: PSO warm-up compiled {} of {} pipelines in {} ms ({} failed)",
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
            eprintln!("sky-pool-drop: PSO warm-up: {e}");
            None
        }
    }
}

/// The warm-up of the package at `root` on `device`, recorded at `record`. Reads only payload
/// files whose size and hash match the package manifest, and the manifest only when its own
/// hash matches. It does not check the signature: a playtest package is signed with a key
/// made on the CI runner and thrown away, so the game holds no key to trust.
pub fn warm_install(
    root: &Path,
    device: &Device,
    record: &Path,
) -> Result<Option<WarmupReport>, String> {
    let path = root.join(MANIFEST_FILE);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let manifest = PackageManifest::from_bytes(&bytes).map_err(|e| e.to_string())?;
    let Some(pso) = &manifest.pso_payload else {
        return Ok(None);
    };
    for file in manifest.files.iter().filter(|f| f.role == FileRole::Pso) {
        let (hash, size) = Digest::of_file(&root.join(&file.path)).map_err(|e| e.to_string())?;
        if hash != file.hash || size != file.size {
            return Err(format!("{} differs from the package manifest", file.path));
        }
    }
    let Some(warmup) =
        PsoWarmup::from_install(root, &manifest, record).map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    let driver = driver_id(device);
    // The blobs load only when there is work to do.
    let prewarmer = match warmup.status(&driver) {
        WarmupStatus::Done => None,
        WarmupStatus::Needed(_) => Some(
            PsoPrewarmer::from_payload(device, &root.join(&pso.dir)).map_err(|e| e.to_string())?,
        ),
    };
    let mut prewarm = PrewarmFn::new(driver, |entry: &PsoEntry| match &prewarmer {
        Some(prewarmer) => prewarmer
            .prewarm_entry(&entry.text)
            .map(|_| ())
            .map_err(|e| e.to_string()),
        None => Err("the payload is not loaded".into()),
    });
    warmup
        .run(&mut prewarm, &mut |_| ControlFlow::Continue(()))
        .map(Some)
        .map_err(|e| e.to_string())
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
