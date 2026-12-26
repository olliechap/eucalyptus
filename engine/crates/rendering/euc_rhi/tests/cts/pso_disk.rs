//! The on-disk pipeline cache (`.mpso`, format version 1 in the module spec) in temporary
//! directories: what a run writes, the header and checksum, keys kept across runs, damaged,
//! other-version and other-driver files, unreadable paths, and the cache-path setting.

use std::path::Path;

use euc_reflect::settings::SettingValue;
use euc_rhi::settings::{pso_cache_file, PSO_CACHE_FILE, PSO_CACHE_PATH};
use euc_rhi::*;

use crate::util::*;

const HEADER: usize = 32;

fn cached(path: &Path) -> Option<Device> {
    device_with(&DeviceDesc {
        pso_cache: Some(path.to_path_buf()),
        ..DeviceDesc::for_test()
    })
}

fn descs(library: &ShaderLibrary, sizes: &[u32]) -> Vec<PipelineDesc> {
    sizes
        .iter()
        .map(|n| {
            PipelineDesc::Compute(ComputePipelineDesc {
                label: format!("cts.cached {n}"),
                shader: library.stage(
                    &format!("@compute @workgroup_size({n}, 3) fn main() {{}}"),
                    "main",
                ),
                layouts: Vec::new(),
                push_constant_bytes: 0,
            })
        })
        .collect()
}

/// Runs one device on `path` that compiles `sizes`, and drops it so the file is saved.
fn run(path: &Path, library: &ShaderLibrary, sizes: &[u32]) -> Option<()> {
    let device = cached(path)?;
    let list = descs(library, sizes);
    assert_eq!(device.pipeline_cache().prewarm(&list, library), list.len());
    Some(())
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

/// Rewrites the trailing checksum after an edit, so only the edit itself is wrong.
fn reseal(bytes: &mut [u8]) {
    let body = bytes.len() - 8;
    let sum = fnv1a(&bytes[..body]);
    bytes[body..].copy_from_slice(&sum.to_le_bytes());
}

#[test]
fn a_new_path_reports_an_empty_load() {
    let dir = TempDir::new("pso_new");
    let Some(device) = cached(&dir.cache_file()) else {
        return;
    };
    let report = device.pipeline_cache().disk_report().unwrap();
    assert_eq!(report.path, dir.cache_file());
    assert_eq!(
        (report.loaded_keys, report.blob_bytes, report.dropped),
        (0, 0, None)
    );
}

#[test]
fn save_returns_the_bytes_written() {
    let dir = TempDir::new("pso_save");
    let Some(device) = cached(&dir.cache_file()) else {
        return;
    };
    let library = ShaderLibrary::new();
    device
        .pipeline_cache()
        .prewarm(&descs(&library, &[1, 2, 3]), &library);
    let written = device.pipeline_cache().save_to_disk().unwrap();
    assert_eq!(
        written as u64,
        std::fs::metadata(dir.cache_file()).unwrap().len()
    );
}

#[test]
fn the_file_follows_the_version_1_layout() {
    let dir = TempDir::new("pso_layout");
    let library = ShaderLibrary::new();
    let list = descs(&library, &[4, 5, 6]);
    let info = {
        let Some(device) = cached(&dir.cache_file()) else {
            return;
        };
        device.pipeline_cache().prewarm(&list, &library);
        device.info().clone()
    };
    let bytes = std::fs::read(dir.cache_file()).unwrap();
    assert_eq!(&bytes[..4], b"MPSO");
    assert_eq!(u16_at(&bytes, 4), 1);
    assert_eq!(u32_at(&bytes, 8), info.vendor_id);
    assert_eq!(u32_at(&bytes, 12), info.device_id);
    let keys = u32_at(&bytes, 24) as usize;
    let blob = u32_at(&bytes, 28) as usize;
    assert_eq!(keys, 3);
    assert_eq!(bytes.len(), HEADER + 8 * keys + blob + 8);
    let stored: Vec<u64> = (0..keys).map(|k| u64_at(&bytes, HEADER + 8 * k)).collect();
    let mut want: Vec<u64> = list.iter().map(|d| d.key().0).collect();
    want.sort_unstable();
    assert_eq!(stored, want, "sorted keys");
    let body = bytes.len() - 8;
    assert_eq!(
        u64_at(&bytes, body),
        fnv1a(&bytes[..body]),
        "FNV-1a 64 checksum"
    );
}

/// RHI-53: new pipelines reach the file while the game runs, not only at a clean close, but
/// not before a frame has drawn.
#[test]
fn new_pipelines_are_saved_soon_after_the_first_frame() {
    let dir = TempDir::new("pso_early");
    let Some(device) = cached(&dir.cache_file()) else {
        return;
    };
    let library = ShaderLibrary::new();
    let cache = device.pipeline_cache();
    cache.prewarm(&descs(&library, &[1, 2]), &library);
    let mut frame = 0;
    let mut play = |until: std::time::Duration, keys: u32| {
        let end = std::time::Instant::now() + until;
        while std::time::Instant::now() < end {
            device.end_frame(frame);
            frame += 1;
            std::thread::sleep(std::time::Duration::from_millis(10));
            if std::fs::read(dir.cache_file()).is_ok_and(|b| u32_at(&b, 24) == keys) {
                return true;
            }
        }
        false
    };
    let long = std::time::Duration::from_secs(20);
    assert!(!play(std::time::Duration::from_millis(1_300), 2));
    cache.mark_first_frame();
    assert!(play(long, 2), "saved while the device is open");
    // Later ones are saved too.
    cache.prewarm(&descs(&library, &[3]), &library);
    assert!(play(long, 3));
}

#[test]
fn a_device_that_compiles_nothing_writes_nothing() {
    let dir = TempDir::new("pso_nothing");
    {
        let Some(_device) = cached(&dir.cache_file()) else {
            return;
        };
    }
    assert!(!dir.cache_file().exists());
}

#[test]
fn saving_leaves_no_temporary_files() {
    let dir = TempDir::new("pso_atomic");
    let library = ShaderLibrary::new();
    if run(&dir.cache_file(), &library, &[7]).is_none() {
        return;
    }
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, [PSO_CACHE_FILE]);
}

#[test]
fn failed_pipelines_are_not_kept() {
    let dir = TempDir::new("pso_failed");
    let library = ShaderLibrary::new();
    {
        let Some(device) = cached(&dir.cache_file()) else {
            return;
        };
        let mut list = descs(&library, &[8]);
        list.push(PipelineDesc::Compute(ComputePipelineDesc {
            label: "cts.broken".into(),
            shader: library.stage("@compute fn main( {", "main"),
            layouts: Vec::new(),
            push_constant_bytes: 0,
        }));
        assert_eq!(device.pipeline_cache().prewarm(&list, &library), 1);
    }
    let device = cached(&dir.cache_file()).unwrap();
    assert_eq!(
        device.pipeline_cache().disk_report().unwrap().loaded_keys,
        1
    );
}

#[test]
fn keys_accumulate_across_runs() {
    let dir = TempDir::new("pso_union");
    let library = ShaderLibrary::new();
    if run(&dir.cache_file(), &library, &[9, 10]).is_none() {
        return;
    }
    run(&dir.cache_file(), &library, &[11]);
    let device = cached(&dir.cache_file()).unwrap();
    assert_eq!(
        device.pipeline_cache().disk_report().unwrap().loaded_keys,
        3
    );
}

#[test]
fn known_and_new_keys_count_as_disk_hits_and_misses() {
    let dir = TempDir::new("pso_hits");
    let library = ShaderLibrary::new();
    if run(&dir.cache_file(), &library, &[12]).is_none() {
        return;
    }
    let device = cached(&dir.cache_file()).unwrap();
    let list = descs(&library, &[12, 13]);
    assert_eq!(device.pipeline_cache().prewarm(&list, &library), 2);
    let stats = device.pipeline_cache().stats();
    assert_eq!((stats.disk_hits, stats.disk_misses), (1, 1));
}

#[test]
fn the_driver_blob_is_vulkan_only() {
    let dir = TempDir::new("pso_blob");
    let library = ShaderLibrary::new();
    if run(&dir.cache_file(), &library, &[14]).is_none() {
        return;
    }
    let device = cached(&dir.cache_file()).unwrap();
    let report = device.pipeline_cache().disk_report().unwrap();
    if device.info().backend != BackendKind::Vulkan {
        assert!(!report.driver_cache);
        assert_eq!(report.blob_bytes, 0);
    }
    if report.blob_bytes > 0 {
        assert!(report.driver_cache);
    }
}

/// Writes a good file, damages it with `edit`, and hands what the next device found to `check`.
fn damaged(
    name: &str,
    edit: impl FnOnce(&mut Vec<u8>),
    check: impl FnOnce(PsoDiskReport, &Device),
) {
    let dir = TempDir::new(name);
    let library = ShaderLibrary::new();
    if run(&dir.cache_file(), &library, &[15, 16]).is_none() {
        return;
    }
    let mut bytes = std::fs::read(dir.cache_file()).unwrap();
    edit(&mut bytes);
    std::fs::write(dir.cache_file(), &bytes).unwrap();
    let device = cached(&dir.cache_file()).unwrap();
    let report = device.pipeline_cache().disk_report().unwrap();
    check(report, &device);
    // The device works whatever the file held.
    assert_eq!(
        device
            .pipeline_cache()
            .prewarm(&descs(&library, &[17]), &library),
        1
    );
    drop(device);
}

#[test]
fn a_bad_magic_drops_the_file() {
    damaged(
        "pso_magic",
        |b| {
            b[0] = b'X';
            reseal(b);
        },
        |report, _device| {
            assert_eq!(report.dropped, Some(PsoCacheDrop::Malformed));
            assert_eq!((report.loaded_keys, report.blob_bytes), (0, 0));
        },
    );
}

#[test]
fn a_short_file_drops_as_malformed() {
    damaged(
        "pso_short",
        |b| b.truncate(HEADER - 4),
        |report, _device| {
            assert_eq!(report.dropped, Some(PsoCacheDrop::Malformed));
            assert_eq!(report.loaded_keys, 0);
        },
    );
}

#[test]
fn an_empty_file_drops_as_malformed() {
    damaged(
        "pso_empty",
        |b| b.clear(),
        |report, _device| {
            assert_eq!(report.dropped, Some(PsoCacheDrop::Malformed));
        },
    );
}

#[test]
fn another_version_drops_the_file() {
    damaged(
        "pso_version",
        |b| {
            b[4..6].copy_from_slice(&7u16.to_le_bytes());
            reseal(b);
        },
        |report, _device| {
            assert_eq!(report.dropped, Some(PsoCacheDrop::Version(7)));
            assert_eq!(report.loaded_keys, 0);
        },
    );
}

#[test]
fn a_wrong_length_drops_the_file() {
    damaged(
        "pso_length",
        |b| {
            let at = b.len() - 8;
            b.splice(at..at, [0u8; 8]);
            reseal(b);
        },
        |report, _device| {
            assert!(report.dropped.is_some(), "{report:?}");
            assert_eq!(report.loaded_keys, 0);
        },
    );
}

#[test]
fn a_flipped_key_fails_the_checksum() {
    damaged(
        "pso_checksum",
        |b| b[HEADER] ^= 1,
        |report, _device| {
            assert_eq!(report.dropped, Some(PsoCacheDrop::Checksum));
            assert_eq!(report.loaded_keys, 0);
        },
    );
}

#[test]
fn another_driver_keeps_the_keys_and_drops_the_blob() {
    damaged(
        "pso_driver",
        |b| {
            b[16] ^= 0xff;
            reseal(b);
        },
        |report, device| {
            assert_eq!(report.dropped, Some(PsoCacheDrop::DriverChanged));
            assert_eq!(report.loaded_keys, 2);
            assert_eq!(report.blob_bytes, 0);
            let library = ShaderLibrary::new();
            device
                .pipeline_cache()
                .prewarm(&descs(&library, &[15, 16]), &library);
            assert_eq!(device.pipeline_cache().stats().disk_hits, 2);
        },
    );
}

#[test]
fn another_adapter_keeps_the_keys_and_drops_the_blob() {
    damaged(
        "pso_adapter",
        |b| {
            b[12] ^= 0x01;
            reseal(b);
        },
        |report, _device| {
            assert_eq!(report.dropped, Some(PsoCacheDrop::DriverChanged));
            assert_eq!((report.loaded_keys, report.blob_bytes), (2, 0));
        },
    );
}

#[test]
fn random_bytes_never_panic() {
    let dir = TempDir::new("pso_random");
    let mut rng = Rng(77);
    for round in 0..4 {
        let len = [0usize, 7, 40, 300][round];
        let mut bytes = rng.bytes(len);
        if round == 3 {
            bytes[..4].copy_from_slice(b"MPSO");
        }
        std::fs::write(dir.cache_file(), &bytes).unwrap();
        let Some(device) = cached(&dir.cache_file()) else {
            return;
        };
        let report = device.pipeline_cache().disk_report().unwrap();
        assert!(report.dropped.is_some(), "{report:?}");
        assert_eq!(report.loaded_keys, 0);
    }
}

#[test]
fn an_unreadable_path_is_reported_and_harmless() {
    let dir = TempDir::new("pso_unreadable");
    // A directory where the file should be.
    std::fs::create_dir_all(dir.cache_file()).unwrap();
    let Some(device) = cached(&dir.cache_file()) else {
        return;
    };
    let report = device.pipeline_cache().disk_report().unwrap();
    assert!(
        matches!(report.dropped, Some(PsoCacheDrop::Unreadable(_))),
        "{report:?}"
    );
    let library = ShaderLibrary::new();
    assert_eq!(
        device
            .pipeline_cache()
            .prewarm(&descs(&library, &[18]), &library),
        1
    );
    assert!(device.pipeline_cache().save_to_disk().is_err());
}

#[test]
fn the_cache_path_setting_names_a_file_in_its_folder() {
    let dir = TempDir::new("pso_setting");
    let folder = dir.path().to_string_lossy().into_owned();
    let lookup =
        move |key: &str| (key == PSO_CACHE_PATH).then(|| SettingValue::Text(folder.clone()));
    let file = pso_cache_file(&lookup, "cts_app").unwrap();
    assert!(file.starts_with(dir.path()), "{file:?}");
    assert_eq!(file.file_name().unwrap(), PSO_CACHE_FILE);
}

#[test]
fn an_empty_cache_path_uses_the_applications_cache_folder() {
    let lookup = |key: &str| (key == PSO_CACHE_PATH).then(|| SettingValue::Text(String::new()));
    if let Some(file) = pso_cache_file(&lookup, "cts_app_name") {
        assert_eq!(file.file_name().unwrap(), PSO_CACHE_FILE);
        assert!(file.to_string_lossy().contains("cts_app_name"), "{file:?}");
        assert!(file.is_absolute(), "{file:?}");
    }
}
