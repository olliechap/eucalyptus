//! The PSO payload the package carries covers what the client's materials request, and an
//! installed package warms it once per driver. The payload is the engine's standard one
//! (`PsoCook::standard`, which `mer-materials pso-payload` writes in CI), and the warm-up is the
//! engine's (`mer_package::prewarm`). The GPU tests return early with no adapter.

use mer_materials::{
    standard_material, MaterialDomain, MaterialInstance, MaterialRuntime, MaterialSettings,
    PsoCook, STANDARD_OPAQUE,
};
use mer_package::codesign::CodeSignConfig;
use mer_package::notices::{CrateNotice, Notices};
use mer_package::pack::{PackRequest, Packager};
use mer_package::prewarm::{warm_install, warm_pipelines};
use mer_package::settings::PackageSettings;
use mer_package::sign::SigningKey;
use mer_package::warmup::WarmupOutcome;
use mer_package::{Arch, KeyKind, PcOs, PcStore, PlatformTarget};
use mer_renderer::{Renderer, RendererDesc};
use mer_rhi::Device;

/// The payload CI packs for the game.
fn pso_cook() -> PsoCook {
    PsoCook::standard(MaterialSettings::default()).unwrap()
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("spd_install_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn the_payload_is_the_client_materials_pipelines() {
    // Both cull states of the standard opaque material, each on both vertex paths.
    let manifest = pso_cook().manifest().unwrap();
    assert_eq!(manifest.records.len(), 4);
    let Ok(device) = Device::headless() else {
        return;
    };
    // The client's runtime, with a one-sided and a two-sided glTF material.
    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let mut runtime = MaterialRuntime::new(&device, MaterialSettings::default()).unwrap();
    runtime
        .add_material(standard_material(MaterialDomain::Surface))
        .unwrap();
    for (name, two_sided) in [("one", false), ("two", true)] {
        let instance = MaterialInstance {
            two_sided: Some(two_sided),
            ..MaterialInstance::new(name, STANDARD_OPAQUE)
        };
        runtime
            .add_instance(renderer.scene_mut(), instance)
            .unwrap();
    }
    assert_eq!(
        runtime.pso_manifest().unwrap().to_ron().unwrap(),
        manifest.to_ron().unwrap()
    );
}

#[test]
fn an_installed_package_warms_its_pipelines_once_per_driver() {
    let Ok(device) = Device::headless() else {
        return;
    };
    let dir = temp("warm");
    let pso = dir.join("pso");
    pso_cook().cook(&pso).unwrap();
    let exe = dir.join("sky-pool-drop");
    std::fs::write(&exe, b"stand-in executable").unwrap();
    let notices = Notices::new(
        "sky-pool-drop",
        vec![CrateNotice {
            name: "sky_pool_drop".into(),
            version: "0.1.0".into(),
            licence: "MIT OR Apache-2.0".into(),
            first_party: true,
            authors: Vec::new(),
            text: None,
        }],
        Vec::new(),
    )
    .unwrap();
    let request = PackRequest {
        product: "sky-pool-drop".into(),
        version: "0.1.0".into(),
        target: PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload),
        profile: "release".into(),
        shipping: false,
        build_id: None,
        executable: exe,
        runtime_dir: None,
        content_dir: None,
        pso_dir: Some(pso),
        notices,
        bundle_id: None,
    };
    let key = SigningKey::from_seed(KeyKind::Dev, [7; 32]);
    let packer = Packager::new(&PackageSettings {
        jobs: 1,
        chunk_avg_kib: 32,
    })
    .unwrap();
    let image = packer
        .pack(
            &request,
            &dir.join("image"),
            &key,
            &CodeSignConfig::default(),
        )
        .unwrap();
    let record = dir.join("cache").join("pso_warmup.ron");

    let first = warm_install(&image.dir, &device, &record).unwrap().unwrap();
    assert_eq!(first.outcome, WarmupOutcome::Finished);
    assert_eq!((first.total, first.prewarmed), (4, 4));
    assert!(first.failed.is_empty(), "{:?}", first.failed);
    let second = warm_install(&image.dir, &device, &record).unwrap().unwrap();
    assert_eq!(second.outcome, WarmupOutcome::AlreadyDone);

    // The client's runtime finds the warmed pipelines and compiles nothing.
    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let mut runtime = MaterialRuntime::new(&device, MaterialSettings::default()).unwrap();
    runtime
        .add_material(standard_material(MaterialDomain::Surface))
        .unwrap();
    let warmed = device.pipeline_cache().stats();
    runtime
        .add_instance(
            renderer.scene_mut(),
            MaterialInstance::new("one", STANDARD_OPAQUE),
        )
        .unwrap();
    assert_eq!(device.pipeline_cache().stats().misses, warmed.misses);

    // A changed blob is not read.
    let blobs = image.dir.join("pso").join("blobs");
    let blob = std::fs::read_dir(&blobs).unwrap().next().unwrap().unwrap();
    std::fs::write(blob.path(), b"changed").unwrap();
    std::fs::remove_file(&record).unwrap();
    let err = warm_install(&image.dir, &device, &record)
        .unwrap_err()
        .to_string();
    assert!(err.contains("differs from the package manifest"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_game_run_from_cargo_has_no_package_to_warm() {
    let Ok(device) = Device::headless() else {
        return;
    };
    let dir = temp("cargo");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(warm_install(&dir, &device, &dir.join("record.ron")).is_err());
    assert!(warm_pipelines("sky-pool-drop", &device).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
