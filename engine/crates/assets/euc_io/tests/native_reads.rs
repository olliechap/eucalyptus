//! Package reads on every read backend (`io.backend`, IO-07): the same bytes and the same
//! errors through the portable backend and io_uring, and a throughput bench. Where io_uring is
//! refused, the native half prints why and is skipped; the portable half always runs.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use euc_asset_db::AssetId;
use euc_io::{
    FileReads, Io, IoConfig, IoPriority, IoRequest, IoSettings, IoSource, LoadingScope,
    PackageAsset, PackageMount, PackageReader, PackageWriter, ReadBackendChoice, ReadBackendKind,
    ResidencyManager, StoredRead, VerifyMode, Vfs,
};
use euc_platform::native_available;
use euc_reflect::settings::Values;
use euc_verify_harness::scratch_dir;

/// Bytes that compress a little: runs of a small alphabet with noise.
fn content(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|i| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if (state >> 16).is_multiple_of(3) {
                (state >> 24) as u8
            } else {
                b"vertex index weight "[i % 20]
            }
        })
        .collect()
}

fn assets() -> Vec<PackageAsset> {
    let asset = |id: u128, path: &str, levels: Vec<Vec<u8>>| PackageAsset {
        id: AssetId(id),
        type_name: "euc.data".into(),
        path: Some(path.into()),
        locality: 0,
        levels,
    };
    vec![
        asset(1, "big.bin", vec![content(700_001, 1)]),
        asset(2, "levels.bin", vec![content(3000, 2), content(250_000, 3)]),
        asset(3, "empty.bin", vec![Vec::new()]),
        asset(4, "tiny.bin", vec![b"hello".to_vec()]),
    ]
}

fn write_package(path: &Path, zstd_level: u8) {
    let mut writer = PackageWriter::new(7, 1);
    writer.set_zstd_level(zstd_level).unwrap();
    for asset in assets() {
        writer.add(asset).unwrap();
    }
    writer.write_to(path).unwrap();
}

/// The backends to compare: portable always, native where this machine runs it.
fn backends(test: &str) -> Vec<Arc<FileReads>> {
    let mut out = vec![FileReads::shared(ReadBackendChoice::Portable).unwrap()];
    match native_available() {
        Ok(()) => {
            let native = FileReads::shared(ReadBackendChoice::Native).unwrap();
            assert_eq!(native.kind(), ReadBackendKind::IoUring);
            eprintln!("{test}: ran on portable and io_uring");
            out.push(native);
        }
        Err(why) => {
            eprintln!("{test}: skipped the native half: io_uring is not available here ({why})")
        }
    }
    out
}

/// Every read a game makes of the fixture, as `(what, result)`.
fn read_everything(reader: &Arc<PackageReader>) -> Vec<(String, Result<Vec<u8>, String>)> {
    let mut out = Vec::new();
    let mut push = |what: String, result: Result<Vec<u8>, euc_io::IoError>| {
        out.push((what, result.map_err(|err| err.to_string())));
    };
    for asset in assets() {
        for level in 0..asset.levels.len() as u8 {
            push(
                format!("{:?} level {level}", asset.id),
                reader.read_level(asset.id, level),
            );
            let stored = reader
                .read_level_stored(asset.id, level)
                .and_then(StoredRead::into_bytes);
            push(format!("{:?} level {level} stored", asset.id), stored);
        }
    }
    let len = 700_001u64;
    for (offset, n) in [
        (0, 1),
        (1, 65_535),
        (65_530, 70_000),
        (len - 9, 9),
        (len - 9, 10),
        (300_000, 0),
    ] {
        push(
            format!("range {offset}+{n}"),
            reader.read_range(AssetId(1), offset, n),
        );
        let stored = reader
            .read_range_stored(AssetId(1), offset, n)
            .and_then(StoredRead::into_bytes);
        push(format!("range {offset}+{n} stored"), stored);
    }
    push("missing asset".into(), reader.read_level(AssetId(99), 0));
    out
}

#[test]
#[cfg_attr(miri, ignore)]
fn every_backend_reads_a_package_the_same() {
    let dir = scratch_dir("io-native-parity");
    for zstd_level in [0u8, 9] {
        let path = dir.join(format!("p{zstd_level}.mpak"));
        write_package(&path, zstd_level);
        let memory = Arc::new(
            PackageReader::from_bytes("m", std::fs::read(&path).unwrap(), VerifyMode::Always)
                .unwrap(),
        );
        let want = read_everything(&memory);
        assert!(want.iter().filter(|(_, r)| r.is_ok()).count() > 15);
        for reads in backends("every_backend_reads_a_package_the_same") {
            let reader = Arc::new(
                PackageReader::open_with(&path, VerifyMode::Always, Arc::clone(&reads)).unwrap(),
            );
            assert_eq!(reader.read_backend(), Some(reads.kind()));
            let got = read_everything(&reader);
            for ((what, want), (_, got)) in want.iter().zip(&got) {
                assert_eq!(
                    got,
                    want,
                    "{what} on {} at zstd level {zstd_level}",
                    reads.kind().as_str()
                );
            }
            assert!(reader.verify_all().unwrap().ok());
        }
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn a_truncated_package_file_errors_on_every_backend() {
    let dir = scratch_dir("io-native-truncated");
    let path = dir.join("t.mpak");
    write_package(&path, 0);
    let readers: Vec<_> = backends("a_truncated_package_file_errors_on_every_backend")
        .into_iter()
        .map(|reads| {
            (
                reads.kind(),
                PackageReader::open_with(&path, VerifyMode::Never, reads).unwrap(),
            )
        })
        .collect();
    // Cut the file inside asset 1's data, after the readers have checked its tables.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(200_000)
        .unwrap();
    let mut errors = Vec::new();
    for (kind, reader) in &readers {
        let err = reader.read_level(AssetId(1), 0).unwrap_err();
        assert!(
            matches!(err, euc_io::IoError::Read { .. }),
            "{}: {err}",
            kind.as_str()
        );
        errors.push(err.to_string());
        // A range wholly inside what is left still reads.
        assert_eq!(reader.read_range(AssetId(1), 0, 10).unwrap().len(), 10);
    }
    errors.dedup();
    assert_eq!(
        errors.len(),
        1,
        "the same error on every backend: {errors:?}"
    );
}

#[test]
fn io_backend_setting_is_read() {
    for (value, choice) in [
        ("auto", ReadBackendChoice::Auto),
        ("portable", ReadBackendChoice::Portable),
        ("native", ReadBackendChoice::Native),
    ] {
        let values = Values::from_ron(&format!(r#"{{ "io.backend": "{value}" }}"#)).unwrap();
        assert_eq!(IoSettings::from_values(&values).backend, choice);
    }
    let portable = IoSettings {
        backend: ReadBackendChoice::Portable,
        ..IoSettings::default()
    };
    assert_eq!(
        portable.file_reads().unwrap().kind(),
        ReadBackendKind::Portable
    );
    let auto = IoSettings::default().file_reads().unwrap();
    let native = IoSettings {
        backend: ReadBackendChoice::Native,
        ..IoSettings::default()
    }
    .file_reads();
    match native_available() {
        Ok(()) => {
            assert_eq!(auto.kind(), ReadBackendKind::IoUring);
            assert_eq!(native.unwrap().kind(), ReadBackendKind::IoUring);
        }
        Err(_) => {
            assert_eq!(auto.kind(), ReadBackendKind::Portable);
            assert!(native.is_err(), "native where it is refused is an error");
        }
    }
}

/// A streaming-like workload: `threads` IO threads serving `requests` reads of 256 KiB at
/// scattered offsets of one 64 MiB raw asset, from the page cache. MiB/s, best of three.
fn throughput(path: &Path, reads: Option<Arc<FileReads>>, threads: usize) -> f64 {
    const RANGE: u64 = 256 * 1024;
    const REQUESTS: u64 = 1024;
    let mount = match reads {
        Some(reads) => PackageMount::open_with(path, VerifyMode::Never, reads),
        None => PackageMount::open(path, VerifyMode::Never),
    }
    .unwrap();
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(mount), 0);
    let io = Io::new(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig {
            threads,
            ..IoConfig::default()
        },
    );
    let scope = LoadingScope::begin("bench");
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let start = Instant::now();
        let handles: Vec<_> = (0..REQUESTS)
            .map(|i| {
                // Scattered, never adjacent, so coalescing does not merge them.
                let offset = (i * 7919 % 251) * RANGE;
                io.request(IoRequest {
                    source: IoSource::AssetRange {
                        id: AssetId(1),
                        offset,
                        len: RANGE,
                    },
                    ..IoRequest::asset(AssetId(1), 0, IoPriority::Visible)
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(handle.wait(&scope).unwrap().len() as u64, RANGE);
        }
        best = best.min(start.elapsed());
    }
    (REQUESTS * RANGE) as f64 / (1024.0 * 1024.0) / best.as_secs_f64()
}

#[test]
#[cfg_attr(miri, ignore)]
fn bench_package_reads() {
    let _bench = euc_verify_harness::bench::exclusive();
    let dir = scratch_dir("io-native-bench");
    let path = dir.join("bench.mpak");
    let mut writer = PackageWriter::new(7, 1);
    writer.set_zstd_level(0).unwrap();
    writer
        .add(PackageAsset {
            id: AssetId(1),
            type_name: "euc.data".into(),
            path: Some("stream.bin".into()),
            locality: 0,
            levels: vec![content(64 << 20, 5)],
        })
        .unwrap();
    writer.write_to(&path).unwrap();
    // Warm the page cache, so the bench measures the read path rather than the disk.
    let _ = std::fs::read(&path).unwrap();
    for threads in [1, 4] {
        let mut line = format!("bench_package_reads: {threads} IO threads:");
        for reads in backends("bench_package_reads") {
            let kind = reads.kind().as_str();
            line += &format!(
                " {kind} {:.0} MiB/s;",
                throughput(&path, Some(reads), threads)
            );
        }
        eprintln!("{line}");
    }
}
