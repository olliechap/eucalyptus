//! `scratch_dir` gives every call a folder of its own (VER-35).

use std::collections::BTreeSet;
use std::path::PathBuf;

use euc_verify_harness::{scratch_dir, scratch_dir_in};

#[test]
fn calls_on_many_threads_never_share_a_folder() {
    let threads: Vec<_> = (0..32)
        .map(|_| {
            std::thread::spawn(|| {
                (0..16)
                    .map(|_| {
                        let dir = scratch_dir("same_name");
                        assert!(dir.is_dir());
                        assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0, "fresh");
                        std::fs::write(dir.join("mine"), b"x").unwrap();
                        dir.keep()
                    })
                    .collect::<Vec<PathBuf>>()
            })
        })
        .collect();
    let mut all = BTreeSet::new();
    for thread in threads {
        for path in thread.join().unwrap() {
            assert!(all.insert(path.clone()), "{} given twice", path.display());
            std::fs::remove_dir_all(&path).unwrap();
        }
    }
    assert_eq!(all.len(), 32 * 16);
}

#[test]
fn a_scratch_folder_and_its_files_go_when_it_drops() {
    let dir = scratch_dir("dropped");
    std::fs::create_dir_all(dir.join("a/b")).unwrap();
    std::fs::write(dir.join("a/b/c.txt"), b"x").unwrap();
    let path = dir.path().to_path_buf();
    drop(dir);
    assert!(!path.exists());
}

#[test]
fn a_kept_folder_stays() {
    let path = scratch_dir("kept").keep();
    assert!(path.is_dir());
    std::fs::remove_dir_all(&path).unwrap();
}

#[test]
fn a_folder_left_by_an_earlier_process_is_never_reused() {
    let parent = scratch_dir("parent");
    let probe = scratch_dir_in(&parent, "left").keep();
    let name = probe.file_name().unwrap().to_str().unwrap().to_string();
    let (stem, n) = name.rsplit_once('-').unwrap();
    let n: u64 = n.parse().unwrap();
    // A crashed run with this process id left the next numbers behind, each with a file in it.
    let left: BTreeSet<PathBuf> = (n + 1..n + 200)
        .map(|k| {
            let path = parent.join(format!("{stem}-{k}"));
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("old"), b"old").unwrap();
            path
        })
        .collect();
    let dir = scratch_dir_in(&parent, "left");
    assert!(!left.contains(dir.path()), "reused {}", dir.display());
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0);
    for path in &left {
        assert_eq!(
            std::fs::read(path.join("old")).unwrap(),
            b"old",
            "untouched"
        );
    }
}

#[test]
fn a_name_with_separators_stays_one_folder_under_the_parent() {
    let parent = scratch_dir("parent_sep");
    let dir = scratch_dir_in(&parent, "../escape/mod::test");
    assert_eq!(dir.parent(), Some(parent.path()));
}
