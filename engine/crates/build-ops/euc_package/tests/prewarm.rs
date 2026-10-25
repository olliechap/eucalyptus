//! The first-launch PSO warm-up in one call (`euc_package::prewarm`): a packed install with the
//! engine's standard payload warms once per driver on a real device, a changed blob is not read,
//! and a game run from cargo has no package to warm. Returns early with no GPU adapter.

use euc_materials::{MaterialSettings, PsoCook};
use euc_package::codesign::CodeSignConfig;
use euc_package::notices::{CrateNotice, Notices};
use euc_package::pack::{PackRequest, Packager};
use euc_package::prewarm::{driver_id, warm_install, warm_pipelines, PSO_WARMUP_RECORD};
use euc_package::settings::PackageSettings;
use euc_package::sign::SigningKey;
use euc_package::warmup::WarmupOutcome;
use euc_package::{Arch, KeyKind, PcOs, PcStore, PlatformTarget};
use euc_rhi::Device;

fn temp(name: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("euc_package_prewarm_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Packs a stand-in game with the standard payload, as the playtest workflow does.
fn packed(dir: &std::path::Path) -> std::path::PathBuf {
    let pso = dir.join("pso");
    PsoCook::standard(MaterialSettings::default())
        .unwrap()
        .cook(&pso)
        .unwrap();
    let exe = dir.join("game");
    std::fs::write(&exe, b"stand-in executable").unwrap();
    let notices = Notices::new(
        "game",
        vec![CrateNotice {
            name: "game".into(),
            version: "0.1.0".into(),
            licence: "MIT".into(),
            first_party: true,
            authors: Vec::new(),
            text: None,
        }],
        Vec::new(),
    )
    .unwrap();
    let request = PackRequest {
        product: "game".into(),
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
    let packer = Packager::new(&PackageSettings {
        jobs: 1,
        chunk_avg_kib: 32,
    })
    .unwrap();
    packer
        .pack(
            &request,
            &dir.join("image"),
            &SigningKey::from_seed(KeyKind::Dev, [7; 32]),
            &CodeSignConfig::default(),
        )
        .unwrap()
        .dir
}

#[test]
fn an_installed_package_warms_its_pipelines_once_per_driver() {
    let Ok(device) = Device::headless() else {
        return;
    };
    let dir = temp("warm");
    let root = packed(&dir);
    let record = dir.join("cache").join(PSO_WARMUP_RECORD);

    let first = warm_install(&root, &device, &record).unwrap().unwrap();
    assert_eq!(first.outcome, WarmupOutcome::Finished);
    // The standard payload: the opaque material, one- and two-sided, in all four draw bins.
    assert_eq!((first.total, first.prewarmed), (8, 8));
    assert!(first.failed.is_empty(), "{:?}", first.failed);
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains(&driver_id(&device).label()), "{text}");
    let second = warm_install(&root, &device, &record).unwrap().unwrap();
    assert_eq!(second.outcome, WarmupOutcome::AlreadyDone);

    // A changed blob is not read.
    let blobs = root.join("pso").join("blobs");
    let blob = std::fs::read_dir(&blobs).unwrap().next().unwrap().unwrap();
    std::fs::write(blob.path(), b"changed").unwrap();
    std::fs::remove_file(&record).unwrap();
    let err = warm_install(&root, &device, &record).unwrap_err();
    assert!(
        err.to_string()
            .contains("differs from the package manifest"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_game_run_from_cargo_has_no_package_to_warm() {
    let Ok(device) = Device::headless() else {
        return;
    };
    let dir = temp("cargo");
    assert!(warm_install(&dir, &device, &dir.join("record.ron")).is_err());
    assert!(warm_pipelines("euc-package-prewarm-test", &device).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
