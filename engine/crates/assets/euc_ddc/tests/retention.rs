//! Folder-share retention (APIPE-42): dry runs, the age and size caps, entries used after the
//! scan, readers while a prune runs, the read refresh and the sweep.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use euc_ddc::{
    prune, CacheKey, DerivedDataCache, FolderShare, PrunableCache, Removed, RetentionPolicy,
    SharedCache,
};
use euc_verify_harness::scratch_dir;

const DAY: Duration = Duration::from_secs(86_400);

fn key(n: u32) -> CacheKey {
    CacheKey::builder("retention-test", 1)
        .input("n", &n.to_le_bytes())
        .finish()
}

fn entry_file(root: &Path, key: &CacheKey) -> PathBuf {
    let hex = key.to_hex();
    root.join("v1/entries").join(&hex[..2]).join(hex)
}

/// Sets a file's modified and accessed times to `days` days before `now`.
fn age(path: &Path, now: SystemTime, days: u64) {
    let when = now - DAY * days as u32;
    let file = std::fs::File::options().append(true).open(path).unwrap();
    file.set_times(
        std::fs::FileTimes::new()
            .set_modified(when)
            .set_accessed(when),
    )
    .unwrap();
}

/// The wall clock, as the command reads it.
fn now() -> SystemTime {
    #[allow(clippy::disallowed_methods)]
    SystemTime::now()
}

/// A share with entries 0..ages.len(), entry `i` 100 bytes and `ages[i]` days unused.
fn share_with(root: &Path, ages: &[u64], now: SystemTime) -> FolderShare {
    let share = FolderShare::open(root, true).unwrap();
    for (i, days) in ages.iter().enumerate() {
        let k = key(i as u32);
        share.put(&k, &[i as u8; 100]).unwrap();
        age(&entry_file(root, &k), now, *days);
    }
    share
}

fn present(root: &Path, n: usize) -> Vec<bool> {
    (0..n)
        .map(|i| entry_file(root, &key(i as u32)).is_file())
        .collect()
}

#[test]
fn a_dry_run_reports_and_removes_nothing() {
    let dir = scratch_dir("ddc-prune-dry");
    let now = now();
    let share = share_with(dir.path(), &[40, 31, 3, 0], now);
    let policy = RetentionPolicy::from_settings(30, 0);
    let report = prune(&share, &policy, now, false).unwrap();
    assert!(!report.applied);
    assert_eq!((report.entries, report.bytes), (4, 400));
    assert_eq!(report.by_age, (2, 200));
    assert_eq!(report.removed, (0, 0));
    assert_eq!(report.oldest, Some(now - DAY * 40));
    let lines = report.lines().join("\n");
    assert!(
        lines.contains("would remove 2 entries, 200 bytes"),
        "{lines}"
    );
    assert!(lines.contains("oldest used 40 days ago"), "{lines}");
    assert!(lines.contains("dry run"), "{lines}");
    assert_eq!(present(dir.path(), 4), [true; 4]);
}

#[test]
fn the_age_cap_removes_what_went_unused() {
    let dir = scratch_dir("ddc-prune-age");
    let now = now();
    let share = share_with(dir.path(), &[40, 31, 3, 0], now);
    let report = prune(&share, &RetentionPolicy::from_settings(30, 0), now, true).unwrap();
    assert_eq!(report.removed, (2, 200));
    assert_eq!((report.kept, report.failed), (0, 0));
    assert_eq!(present(dir.path(), 4), [false, false, true, true]);
    // Nothing is left in the trash, and a second prune has nothing to do.
    let again = prune(&share, &RetentionPolicy::from_settings(30, 0), now, true).unwrap();
    assert_eq!((again.entries, again.removed.0, again.debris.0), (2, 0, 0));
    // The cache a cook holds reads what is left and misses what went.
    assert!(share.get(&key(0)).unwrap().is_none());
    assert!(share.get(&key(2)).unwrap().is_some());
}

#[test]
fn the_size_cap_removes_the_least_recently_used_first() {
    let dir = scratch_dir("ddc-prune-size");
    let now = now();
    let share = share_with(dir.path(), &[5, 9, 1, 7, 3], now);
    let policy = RetentionPolicy {
        max_age: DAY * 30,
        max_bytes: Some(250),
    };
    let report = prune(&share, &policy, now, true).unwrap();
    assert_eq!((report.by_age, report.by_size), ((0, 0), (3, 300)));
    // Days unused 9, 7 and 5 go; 3 and 1 stay.
    assert_eq!(present(dir.path(), 5), [false, false, true, false, true]);
}

#[test]
fn an_entry_used_after_the_scan_is_kept() {
    let dir = scratch_dir("ddc-prune-used");
    let now = now();
    let share = share_with(dir.path(), &[40], now);
    let scanned = share.scan().unwrap();
    assert_eq!(scanned.len(), 1);
    // Another machine reads it between the scan and the removal.
    age(&entry_file(dir.path(), &key(0)), now, 0);
    assert_eq!(share.remove(&scanned[0]).unwrap(), Removed::Kept);
    assert!(entry_file(dir.path(), &key(0)).is_file());
    // Unchanged since the scan, it goes; gone already is gone.
    let scanned = share.scan().unwrap();
    assert_eq!(share.remove(&scanned[0]).unwrap(), Removed::Gone);
    assert_eq!(share.remove(&scanned[0]).unwrap(), Removed::Gone);
}

#[test]
fn a_reader_holding_an_entry_reads_all_of_it_while_it_is_pruned() {
    let dir = scratch_dir("ddc-prune-open");
    let now = now();
    let share = FolderShare::open(dir.path(), true).unwrap();
    let big: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
    share.put(&key(0), &big).unwrap();
    let path = entry_file(dir.path(), &key(0));
    let mut file = std::fs::File::open(&path).unwrap();
    let mut head = vec![0u8; 1000];
    file.read_exact(&mut head).unwrap();
    // Aged after the read, which may have set the accessed time.
    age(&path, now, 40);
    let report = prune(&share, &RetentionPolicy::from_settings(30, 0), now, true).unwrap();
    assert_eq!(report.removed.0, 1);
    assert!(!path.exists());
    let mut rest = Vec::new();
    file.read_to_end(&mut rest).unwrap();
    head.extend(rest);
    assert_eq!(head, big);
}

#[test]
fn readers_see_whole_entries_or_misses_while_a_prune_runs() {
    let dir = scratch_dir("ddc-prune-readers");
    let now = now();
    let root = dir.path().to_path_buf();
    // A writer's cache frames what it stores, so a reader can check every entry it reads.
    let local = scratch_dir("ddc-prune-readers-local");
    let writer = DerivedDataCache::open(local.path(), u64::MAX)
        .unwrap()
        .with_shared(Arc::new(FolderShare::open(&root, true).unwrap()), true);
    let n = 200u32;
    for i in 0..n {
        writer.put(&key(i), &vec![i as u8; 4096]).unwrap();
        age(&entry_file(&root, &key(i)), now, 40);
    }
    drop(writer);
    let stop = Arc::new(AtomicBool::new(false));
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let (root, stop) = (root.clone(), Arc::clone(&stop));
            std::thread::spawn(move || {
                let share = FolderShare::open(&root, false).unwrap();
                let (mut whole, mut misses) = (0u64, 0u64);
                while !stop.load(Ordering::Relaxed) {
                    for i in 0..n {
                        match share.get(&key(i)).unwrap() {
                            Some(entry) => {
                                // The frame: magic, hash, length, payload.
                                assert_eq!(&entry[..4], b"MDDC");
                                assert_eq!(entry.len(), 44 + 4096);
                                assert!(entry[44..].iter().all(|&b| b == i as u8));
                                whole += 1;
                            }
                            None => misses += 1,
                        }
                    }
                }
                (whole, misses)
            })
        })
        .collect();
    // The readers mark what they read as used, so the prune keeps some and removes the rest.
    let share = FolderShare::open(&root, false).unwrap();
    let policy = RetentionPolicy::from_settings(30, 0);
    let report = prune(&share, &policy, now, true).unwrap();
    assert_eq!(report.failed, 0, "{:?}", report.first_error);
    // Readers may have marked some before the scan; each chosen one is removed or kept.
    assert_eq!(report.removed.0 + report.kept, report.chosen().0);
    stop.store(true, Ordering::Relaxed);
    let mut seen = 0;
    for reader in readers {
        let (whole, misses) = reader.join().unwrap();
        seen += whole + misses;
    }
    assert!(seen > 0);
    // With the readers gone, aged again, everything goes and nothing is left in the trash.
    for i in 0..n {
        let path = entry_file(&root, &key(i));
        if path.exists() {
            age(&path, now, 40);
        }
    }
    let report = prune(&share, &policy, now, true).unwrap();
    assert_eq!(report.removed.0 + report.kept, report.entries);
    assert_eq!(report.kept, 0);
    assert!(share.scan().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(root.join("v1/trash")).unwrap().count(), 0);
}

#[test]
fn a_read_refreshes_a_stale_entry() {
    let dir = scratch_dir("ddc-prune-refresh");
    let now = now();
    let share = share_with(dir.path(), &[40, 40], now);
    assert!(share.get(&key(0)).unwrap().is_some());
    let report = prune(&share, &RetentionPolicy::from_settings(30, 0), now, true).unwrap();
    assert_eq!(report.removed.0, 1);
    assert_eq!(present(dir.path(), 2), [true, false]);
}

#[test]
fn the_sweep_takes_the_trash_and_stale_temporary_files_only() {
    let dir = scratch_dir("ddc-prune-sweep");
    let now = now();
    let share = share_with(dir.path(), &[1], now);
    let shard = entry_file(dir.path(), &key(0));
    let shard = shard.parent().unwrap();
    let hex = key(0).to_hex();
    let stale = shard.join(format!("{hex}.tmp1-2-abcd"));
    let fresh = shard.join(format!("{hex}.tmp3-4-abcd"));
    let foreign = shard.join("notes.txt");
    let short = shard.join("abcdef");
    for path in [&stale, &fresh, &foreign, &short] {
        std::fs::write(path, b"12345").unwrap();
    }
    age(&stale, now, 2);
    age(&foreign, now, 400);
    age(&short, now, 400);
    let trash = dir.path().join("v1/trash");
    std::fs::create_dir_all(&trash).unwrap();
    std::fs::write(trash.join(format!("{hex}.1-0")), b"1234567").unwrap();

    let policy = RetentionPolicy::from_settings(30, 0);
    let dry = prune(&share, &policy, now, false).unwrap();
    assert_eq!(dry.debris, (2, 12));
    assert!(stale.exists());
    let report = prune(&share, &policy, now, true).unwrap();
    assert_eq!((report.entries, report.removed.0), (1, 0));
    assert_eq!(report.debris, (2, 12));
    assert!(!stale.exists());
    assert!(fresh.exists() && foreign.exists() && short.exists());
    assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 0);
    assert!(entry_file(dir.path(), &key(0)).is_file());
}

#[test]
fn a_missing_share_fails_the_scan_and_an_empty_one_is_empty() {
    let dir = scratch_dir("ddc-prune-missing");
    let share = FolderShare::open(dir.path(), false).unwrap();
    let report = prune(&share, &RetentionPolicy::from_settings(30, 0), now(), true).unwrap();
    assert_eq!((report.entries, report.oldest), (0, None));
    let gone = dir.path().join("gone");
    std::fs::create_dir(&gone).unwrap();
    let share = FolderShare::open(&gone, false).unwrap();
    std::fs::remove_dir(&gone).unwrap();
    assert!(prune(&share, &RetentionPolicy::from_settings(30, 0), now(), false).is_err());
}
