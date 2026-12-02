//! The materials cook's PSO payload warms a new device's pipeline cache through the
//! install-time warm-up. Returns early when there is no GPU adapter.

use std::ops::ControlFlow;

use euc_materials::{
    standard_material, MaterialDomain, MaterialRuntime, MaterialSettings, PsoPrewarmer,
    PSO_MANIFEST_FILE,
};
use euc_package::warmup::{DriverId, PrewarmFn, PsoEntry, PsoWarmup, WarmupOutcome};
use euc_package::Digest;
use euc_rhi::Device;

#[test]
fn the_materials_pso_payload_warms_a_new_device() {
    let Some(cook_device) = Device::headless_for_test() else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("euc_package_pso_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let settings = MaterialSettings {
        param_buffer_mb: 16,
        ..MaterialSettings::default()
    };
    let mut runtime = MaterialRuntime::new(&cook_device, settings).unwrap();
    runtime
        .add_material(standard_material(MaterialDomain::Surface))
        .unwrap();
    runtime
        .add_material(standard_material(MaterialDomain::Masked))
        .unwrap();
    let manifest = runtime.cook(&dir).unwrap();
    let text = std::fs::read_to_string(dir.join(PSO_MANIFEST_FILE)).unwrap();
    let warmup = PsoWarmup::new(
        Digest::of(text.as_bytes()),
        &text,
        dir.join("pso_warmup.ron"),
    )
    .unwrap();
    assert_eq!(warmup.entries().len(), manifest.records.len());

    let device = Device::headless_for_test().unwrap();
    let before = device.pipeline_cache().stats();
    let prewarmer = PsoPrewarmer::from_payload(&device, &dir).unwrap();
    let info = device.info();
    let driver = DriverId {
        backend: format!("{:?}", info.backend),
        vendor: info.vendor_id,
        device: info.device_id,
        driver_version: info.driver_version.clone(),
    };
    let mut prewarm = PrewarmFn::new(driver, |entry: &PsoEntry| {
        prewarmer
            .prewarm_entry(&entry.text)
            .map(|_| ())
            .map_err(|err| err.to_string())
    });
    let report = warmup
        .run(&mut prewarm, &mut |_| ControlFlow::Continue(()))
        .unwrap();
    assert_eq!(report.outcome, WarmupOutcome::Finished);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let after = device.pipeline_cache().stats();
    assert_eq!(after.ready - before.ready, manifest.records.len() as u32);
    let _ = std::fs::remove_dir_all(&dir);
}
