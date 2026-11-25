//! The accepted-manifest read at a dedicated server's launch fails closed (PKG-13).

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use euc_anticheat::integrity::{AcceptedError, BuildDigest, BuildManifest};
use euc_anticheat_server::{
    accepted_from, read_accepted_dir, IntegrityPolicy, LaunchError, ACCEPTED_MANIFESTS_ENV,
};

fn dir(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "euc-anticheat-server-{test}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn manifest(build: &str) -> String {
    BuildManifest::new(
        build,
        ("game".to_owned(), BuildDigest::of(build.as_bytes())),
        Vec::new(),
    )
    .unwrap()
    .to_ron()
    .unwrap()
}

fn required() -> IntegrityPolicy {
    let mut policy = IntegrityPolicy::default();
    policy.required = true;
    policy
}

#[test]
fn required_with_the_variable_unset_or_empty_fails() {
    for value in [None, Some(OsString::new())] {
        let err = accepted_from(&required(), value).unwrap_err();
        assert!(matches!(err, LaunchError::Unset), "{err}");
        assert!(err.to_string().contains(ACCEPTED_MANIFESTS_ENV), "{err}");
    }
}

#[test]
fn a_relative_path_fails() {
    let err = accepted_from(&required(), Some("server/integrity".into())).unwrap_err();
    assert!(matches!(err, LaunchError::NotAbsolute(_)), "{err}");
}

#[test]
fn a_missing_or_empty_folder_fails() {
    let empty = dir("empty");
    let err = accepted_from(&required(), Some(empty.clone().into())).unwrap_err();
    assert!(
        matches!(
            err,
            LaunchError::Accepted {
                source: AcceptedError::Empty,
                ..
            }
        ),
        "{err}"
    );
    let err = read_accepted_dir(&empty.join("absent")).unwrap_err();
    assert!(matches!(err, LaunchError::Unreadable { .. }), "{err}");
}

#[test]
fn a_malformed_duplicate_or_stray_file_fails_and_is_named() {
    let bad = dir("malformed");
    fs::write(bad.join("a.ron"), manifest("1")).unwrap();
    fs::write(bad.join("b.ron"), "(version: 1,").unwrap();
    let err = read_accepted_dir(&bad).unwrap_err().to_string();
    assert!(err.contains("b.ron"), "{err}");

    let twice = dir("duplicate");
    fs::write(twice.join("a.ron"), manifest("1")).unwrap();
    fs::write(twice.join("b.ron"), manifest("1")).unwrap();
    let err = read_accepted_dir(&twice).unwrap_err().to_string();
    assert!(err.contains("b.ron") && err.contains("a.ron"), "{err}");

    let stray = dir("stray");
    fs::write(stray.join("a.ron"), manifest("1")).unwrap();
    fs::write(stray.join("notes.txt"), "hello").unwrap();
    let err = read_accepted_dir(&stray).unwrap_err();
    assert!(
        matches!(&err, LaunchError::Stray(path) if path.ends_with("notes.txt")),
        "{err}"
    );

    let folder = dir("folder");
    fs::write(folder.join("a.ron"), manifest("1")).unwrap();
    fs::create_dir(folder.join("old.ron")).unwrap();
    assert!(matches!(
        read_accepted_dir(&folder),
        Err(LaunchError::Stray(_))
    ));
}

#[test]
fn with_integrity_off_nothing_is_read() {
    // A variable naming a folder that does not exist is not even looked at.
    let off = IntegrityPolicy::default();
    assert!(!off.required);
    let set = accepted_from(&off, Some("/no/such/folder".into())).unwrap();
    assert!(set.is_empty());
    let set = accepted_from(&off, Some("relative".into())).unwrap();
    assert!(set.is_empty());
}

#[test]
fn valid_manifests_load() {
    let good = dir("good");
    fs::write(good.join("old.ron"), manifest("old")).unwrap();
    fs::write(good.join("new.ron"), manifest("new")).unwrap();
    let set = accepted_from(&required(), Some(good.into())).unwrap();
    assert_eq!(set.len(), 2);
}
