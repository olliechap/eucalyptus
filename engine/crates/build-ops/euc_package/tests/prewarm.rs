//! The PSO warm-up in one call (`euc_package::prewarm`): a packed install with the engine's
//! standard payload warms once per driver on a real device, a changed blob is not read, and a
//! game run from cargo has no package to warm. The warm-up lasts (PKG-04): the first launch
//! writes the RHI's on-disk pipeline cache, a later launch builds every pipeline from it in the
//! background with no new compile, a driver change walks again, and progress never goes back.
//! Returns early with no GPU adapter.

use std::ops::ControlFlow;
use std::path::Path;
use std::time::{Duration, Instant};

use euc_materials::{MaterialSettings, PsoCook};
use euc_package::codesign::CodeSignConfig;
use euc_package::notices::{CrateNotice, Notices};
use euc_package::pack::{PackRequest, Packager};
use euc_package::prewarm::{
    driver_id, launch_install, warm_install, warm_install_with, warm_pipelines, WarmupBar,
    PSO_WARMUP_RECORD,
};
use euc_package::settings::PackageSettings;
use euc_package::sign::SigningKey;
use euc_package::warmup::{
    DriverId, PrewarmFn, PsoEntry, PsoWarmup, WarmupOutcome, WarmupProgress,
};
use euc_package::{Arch, KeyKind, PcOs, PcStore, PlatformTarget};
use euc_rhi::{Device, DeviceDesc, Format, TextureDesc, TextureUsage};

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
        microphone_use: None,
        symbols: Default::default(),
    };
    let packer = Packager::new(&PackageSettings {
        jobs: 1,
        chunk_avg_kib: 32,
        ..PackageSettings::default()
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
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let dir = temp("warm");
    let root = packed(&dir);
    let record = dir.join("cache").join(PSO_WARMUP_RECORD);

    let first = warm_install(&root, &device, &record).unwrap().unwrap();
    assert_eq!(first.outcome, WarmupOutcome::Finished);
    // The standard payload: the opaque material, one- and two-sided, in all four winding bins.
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
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let dir = temp("cargo");
    assert!(warm_install(&dir, &device, &dir.join("record.ron")).is_err());
    assert!(warm_pipelines("euc-package-prewarm-test", &device).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The game's device on this launch, with its on-disk pipeline cache at `cache`.
fn launch(cache: &Path) -> Option<Device> {
    // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
    Device::for_test(Device::headless_with(&DeviceDesc {
        pso_cache: Some(cache.to_path_buf()),
        ..DeviceDesc::for_test()
    }))
}

const WAIT: Duration = Duration::from_secs(120);

#[test]
fn second_launch_skips_compiled_pipelines() {
    let dir = temp("second");
    let cache = dir.join("cache").join("pipelines.mpso");
    let Some(device) = launch(&cache) else {
        return;
    };
    let root = packed(&dir);
    let record = dir.join("cache").join(PSO_WARMUP_RECORD);
    let go = &mut |_: &WarmupProgress| ControlFlow::Continue(());

    // The first launch walks the payload, blocking, and writes the cache file.
    let first = launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap();
    assert_eq!(first.report.outcome, WarmupOutcome::Finished);
    assert_eq!(first.report.prewarmed, 8);
    assert!(first.boot.is_none());
    assert!(cache.exists());
    drop(device);

    // The second launch: no blocking walk, and the boot walk compiles nothing new.
    let device = launch(&cache).unwrap();
    let report = device.pipeline_cache().disk_report().unwrap();
    assert_eq!(report.loaded_keys, 8, "{report:?}");
    let before = device.pipeline_cache().stats();
    let second = launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap();
    assert_eq!(second.report.outcome, WarmupOutcome::AlreadyDone);
    assert_eq!(second.report.prewarmed, 0);
    let boot = second.boot.expect("a boot walk");
    let progress = boot.wait(WAIT);
    assert_eq!((progress.done, progress.total, progress.failed), (8, 8, 0));
    assert!(boot.is_finished());
    let after = device.pipeline_cache().stats();
    assert_eq!(after.disk_hits - before.disk_hits, 8, "{after:?}");
    assert_eq!(after.disk_misses, before.disk_misses, "{after:?}");
    assert_eq!(
        after.blocking_compiles, before.blocking_compiles,
        "{after:?}"
    );
    assert_eq!(after.ready - before.ready, 8);

    // A run-time request for the same pipeline shares the boot walk's handle.
    let manifest = std::fs::read_to_string(root.join("pso").join("pso_manifest.ron")).unwrap();
    let entry = euc_package::warmup::pso_entries(&manifest)
        .unwrap()
        .remove(0);
    let prewarmer = euc_materials::PsoPrewarmer::from_payload(&device, &root.join("pso")).unwrap();
    prewarmer.request_entry(&entry.text).unwrap();
    assert_eq!(device.pipeline_cache().stats().misses, after.misses);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn driver_change_reruns_warmup() {
    let dir = temp("driver");
    let cache = dir.join("cache").join("pipelines.mpso");
    let Some(device) = launch(&cache) else {
        return;
    };
    let root = packed(&dir);
    let record = dir.join("cache").join(PSO_WARMUP_RECORD);
    // The record says the payload is warm, but for another driver.
    let payload = PsoWarmup::checked_install(&root, &record).unwrap().unwrap();
    let old = DriverId {
        driver_version: "an older driver".into(),
        ..driver_id(&device)
    };
    let mut nothing = PrewarmFn::new(old, |_: &PsoEntry| Ok(()));
    let ran = payload
        .warmup
        .run(&mut nothing, &mut |_| ControlFlow::Continue(()))
        .unwrap();
    assert_eq!(ran.outcome, WarmupOutcome::Finished);

    let go = &mut |_: &WarmupProgress| ControlFlow::Continue(());
    let launch = launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap();
    assert_eq!(launch.report.outcome, WarmupOutcome::Finished);
    assert_eq!(launch.report.prewarmed, 8);
    assert!(launch.boot.is_none());
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains(&driver_id(&device).label()), "{text}");
    // Now warm for this driver: the next launch boots instead.
    let next = launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap();
    assert_eq!(next.report.outcome, WarmupOutcome::AlreadyDone);
    assert!(next.boot.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn progress_reports_monotonic() {
    let dir = temp("progress");
    let cache = dir.join("cache").join("pipelines.mpso");
    let Some(device) = launch(&cache) else {
        return;
    };
    let root = packed(&dir);
    let record = dir.join("cache").join(PSO_WARMUP_RECORD);
    let check = |seen: &[WarmupProgress]| {
        assert_eq!(seen.first().map(|p| p.done), Some(0), "{seen:?}");
        assert_eq!(
            seen.last().map(|p| (p.done, p.total)),
            Some((8, 8)),
            "{seen:?}"
        );
        for pair in seen.windows(2) {
            assert!(pair[1].done >= pair[0].done, "{seen:?}");
            assert!(pair[1].fraction() >= pair[0].fraction(), "{seen:?}");
        }
        assert!(seen.iter().all(|p| (0.0..=1.0).contains(&p.fraction())));
    };

    // The blocking walk, stopped half way and resumed: each run's reports go up, and the
    // resumed run starts where the first stopped.
    let mut seen = Vec::new();
    let stopped = warm_install_with(&root, &device, &record, &mut |p| {
        seen.push(*p);
        if p.done == 4 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .unwrap()
    .unwrap();
    assert_eq!(stopped.outcome, WarmupOutcome::Cancelled);
    let mut resumed = Vec::new();
    let finished = warm_install_with(&root, &device, &record, &mut |p| {
        resumed.push(*p);
        ControlFlow::Continue(())
    })
    .unwrap()
    .unwrap();
    assert_eq!(finished.outcome, WarmupOutcome::Finished);
    assert_eq!(resumed.first().map(|p| p.done), Some(4));
    seen.extend(resumed);
    check(&seen);
    drop(device);

    // The boot walk of the next launch, polled as a menu does.
    let device = launch(&cache).unwrap();
    let go = &mut |_: &WarmupProgress| ControlFlow::Continue(());
    let boot = launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap()
        .boot
        .unwrap();
    let mut polled = vec![WarmupProgress {
        done: 0,
        total: 8,
        failed: 0,
    }];
    let started = Instant::now();
    while !boot.is_finished() && started.elapsed() < WAIT {
        polled.push(boot.progress());
        std::thread::sleep(Duration::from_millis(1));
    }
    polled.push(boot.progress());
    check(&polled);
    let _ = std::fs::remove_dir_all(&dir);
}

/// PKG-19: the loading screen's bar, drawn between the first launch's pipelines on lavapipe,
/// grows with each report and is full when progress reaches `total`; on the next launch the
/// boot walk's progress, drawn over a frame, also reaches it.
#[test]
fn the_loading_screen_bar_reaches_total() {
    let dir = temp("bar");
    let cache = dir.join("cache").join("pipelines.mpso");
    let Some(device) = launch(&cache) else {
        return;
    };
    let root = packed(&dir);
    let record = dir.join("cache").join(PSO_WARMUP_RECORD);
    const SIZE: u32 = 200;
    let target = device
        .create_texture(&TextureDesc::d2(
            "bar",
            SIZE,
            SIZE,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    // The bar's row (clip y -0.6) and its pixels lit brighter than the track.
    let filled = |device: &Device| -> u32 {
        let rgba = device.read_texture_rgba8(target).unwrap();
        let row = (SIZE as f32 * 0.8) as usize;
        (0..SIZE as usize)
            .filter(|x| rgba[(row * SIZE as usize + x) * 4 + 1] > 128)
            .count() as u32
    };
    let mut bar = WarmupBar::new(&device, Format::Rgba8Unorm).unwrap();
    let mut drawn = Vec::new();
    let report = warm_install_with(&root, &device, &record, &mut |p| {
        bar.draw(&device, target, p).unwrap();
        drawn.push((*p, filled(&device)));
        ControlFlow::Continue(())
    })
    .unwrap()
    .unwrap();
    assert_eq!(report.outcome, WarmupOutcome::Finished);
    let (last, full) = *drawn.last().unwrap();
    assert_eq!((last.done, last.total), (8, 8), "{drawn:?}");
    // The track spans 60% of the width each side of the centre: 120 of 200 pixels.
    assert!((119..=121).contains(&full), "{drawn:?}");
    assert_eq!(drawn.first().map(|d| d.1), Some(0), "{drawn:?}");
    for pair in drawn.windows(2) {
        assert!(pair[1].1 >= pair[0].1, "{drawn:?}");
    }
    assert!(bar.due(&last), "the last report is always shown");
    drop(bar);
    device.destroy_texture(target);
    drop(device);

    // The next launch: the boot walk's progress, drawn over a frame until it is done.
    let device = launch(&cache).unwrap();
    let go = &mut |_: &WarmupProgress| ControlFlow::Continue(());
    let launch = launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap();
    let boot = launch.boot.as_ref().unwrap();
    boot.wait(WAIT);
    let progress = launch.progress();
    assert_eq!((progress.done, progress.total), (8, 8));
    let target = device
        .create_texture(&TextureDesc::d2(
            "bar",
            SIZE,
            SIZE,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let mut bar = WarmupBar::new(&device, Format::Rgba8Unorm).unwrap();
    let empty = WarmupProgress {
        done: 0,
        total: 8,
        failed: 0,
    };
    bar.draw(&device, target, &empty).unwrap();
    bar.overlay(&device, target, &progress).unwrap();
    let full = filled(&device);
    assert!((119..=121).contains(&full), "{full}");
    device.destroy_texture(target);
}

/// PKG-28: the boot walk's bar ([`LaunchWarmup::boot_bar`], as the client asks for it) makes
/// its atlas and vertex buffer once, and drawing it over many frames, at a changing fill,
/// creates no texture or buffer; the fill each frame is the progress it was given. With the
/// overlay off there is no bar, nothing is drawn, and the progress still reaches the total.
#[test]
fn the_boot_bar_keeps_its_buffers_and_can_be_left_off() {
    let dir = temp("bar_kept");
    let cache = dir.join("cache").join("pipelines.mpso");
    let Some(device) = launch(&cache) else {
        return;
    };
    let root = packed(&dir);
    let record = dir.join("cache").join(PSO_WARMUP_RECORD);
    let go = &mut |_: &WarmupProgress| ControlFlow::Continue(());
    // The first launch warms and records; the next one starts a boot walk.
    launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap();
    drop(device);

    const SIZE: u32 = 200;
    const FRAMES: u32 = 64;
    let lit = |device: &Device, target| -> u32 {
        let rgba = device.read_texture_rgba8(target).unwrap();
        let row = (SIZE as f32 * 0.8) as usize;
        (0..SIZE as usize)
            .filter(|x| rgba[(row * SIZE as usize + x) * 4 + 1] > 128)
            .count() as u32
    };
    let frame = |device: &Device| {
        device
            .create_texture(&TextureDesc::d2(
                "frame",
                SIZE,
                SIZE,
                Format::Rgba8Unorm,
                TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
            ))
            .unwrap()
    };

    // The overlay on: one atlas and one buffer for the bar's life.
    let device = launch(&cache).unwrap();
    let launched = launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap();
    assert!(launched.boot.is_some(), "a later launch starts a boot walk");
    let target = frame(&device);
    let made = |device: &Device| {
        let report = device.memory_report();
        (report.textures_created, report.buffers_created)
    };
    let before = made(&device);
    // A bar while the walk runs. A walk that already finished (a fast machine compiles eight
    // cached pipelines quickly) rightly gets none, and the frames below use a bar of their own.
    let mut bar = match launched
        .boot_bar(&device, Format::Rgba8Unorm, true)
        .unwrap()
    {
        Some(bar) => bar,
        None => {
            assert!(
                launched.boot.as_ref().unwrap().is_finished(),
                "a bar while it runs"
            );
            WarmupBar::new(&device, Format::Rgba8Unorm).unwrap()
        }
    };
    let after_new = made(&device);
    assert_eq!(
        after_new,
        (before.0 + 1, before.1 + 1),
        "the atlas and the buffer"
    );
    for i in 0..FRAMES {
        let progress = WarmupProgress {
            done: i % 9,
            total: 8,
            failed: 0,
        };
        bar.draw(&device, target, &progress).unwrap();
        // The fill drawn is this frame's, not one the buffer held before: 120 pixels is the
        // whole track, so `done` of 8 lights about `done` × 15 of them.
        let fill = lit(&device, target);
        let want = (progress.done.min(8) * 15) as i64;
        assert!(
            (fill as i64 - want).abs() <= 1,
            "frame {i}: {fill} lit, {want} expected"
        );
    }
    assert_eq!(made(&device), after_new, "{FRAMES} frames create nothing");
    // Through the launch, until the walk finishes and the bar goes.
    let mut bar = Some(bar);
    let started = Instant::now();
    while bar.is_some() && started.elapsed() < WAIT {
        launched.overlay(&mut bar, &device, target).unwrap();
    }
    assert!(bar.is_none(), "the bar goes when the walk finishes");
    assert_eq!(
        made(&device),
        after_new,
        "drawing over frames creates nothing"
    );
    let progress = launched.progress();
    assert_eq!((progress.done, progress.total), (8, 8));
    device.destroy_texture(target);
    drop(launched);
    drop(device);

    // The overlay off: no bar, nothing drawn over the frame, and the progress still finishes.
    let device = launch(&cache).unwrap();
    let launched = launch_install(&root, &device, &record, go)
        .unwrap()
        .unwrap();
    let target = frame(&device);
    let blank = device.read_texture_rgba8(target).unwrap();
    let before = made(&device);
    let mut off = launched
        .boot_bar(&device, Format::Rgba8Unorm, false)
        .unwrap();
    assert!(off.is_none(), "no bar with the overlay off");
    let started = Instant::now();
    let mut frames = 0;
    while (frames < FRAMES || launched.progress().done < 8) && started.elapsed() < WAIT {
        launched.overlay(&mut off, &device, target).unwrap();
        frames += 1;
    }
    assert_eq!(
        device.read_texture_rgba8(target).unwrap(),
        blank,
        "nothing drawn"
    );
    assert_eq!(made(&device), before, "nothing made");
    let progress = launched.progress();
    assert_eq!((progress.done, progress.total), (8, 8));
    device.destroy_texture(target);
    let _ = std::fs::remove_dir_all(&dir);
}
