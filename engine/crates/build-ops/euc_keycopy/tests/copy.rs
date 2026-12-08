//! PKG-16: the key copier writes a new 0600 file, refuses an existing target and a link at it,
//! follows a Secret volume's `..data` links but no link out of the source's folder, and refuses
//! what is not a regular file or is too large.

#![cfg(unix)]

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use euc_keycopy::{copy_all, copy_key, pairs, CopyError, KEY_MODE, MAX_KEY_BYTES};

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir()
        .join("euc_keycopy")
        .join(format!("{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("secret")).unwrap();
    std::fs::create_dir_all(dir.join("keys")).unwrap();
    dir
}

/// A Secret volume as the kubelet writes it: the file is a link to `..data/<name>`, and
/// `..data` a link to a timestamped folder.
fn secret_volume(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let secret = dir.join("secret");
    let stamped = secret.join("..2026_12_08_00_00_00.000000001");
    std::fs::create_dir_all(&stamped).unwrap();
    std::fs::write(stamped.join(name), bytes).unwrap();
    symlink("..2026_12_08_00_00_00.000000001", secret.join("..data")).unwrap();
    symlink(format!("..data/{name}"), secret.join(name)).unwrap();
    secret.join(name)
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_secret_volume_s_key_is_copied_to_a_0600_file() {
    let dir = scratch("secret");
    let source = secret_volume(&dir, "token-key", &[7u8; 32]);
    let target = dir.join("keys/token-key");
    copy_key(&source, &target).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), [7u8; 32]);
    assert_eq!(mode(&target), KEY_MODE);
    assert!(!std::fs::symlink_metadata(&target)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn a_plain_source_is_copied() {
    let dir = scratch("plain");
    let source = dir.join("secret/join-key");
    std::fs::write(&source, b"join").unwrap();
    std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o644)).unwrap();
    let target = dir.join("keys/join-key");
    copy_key(&source, &target).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"join");
    assert_eq!(mode(&target), KEY_MODE);
}

#[test]
fn an_existing_target_is_refused_and_kept() {
    let dir = scratch("exists");
    let source = secret_volume(&dir, "token-key", b"new");
    let target = dir.join("keys/token-key");
    std::fs::write(&target, b"old").unwrap();
    assert!(matches!(
        copy_key(&source, &target),
        Err(CopyError::TargetExists(_))
    ));
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    // A folder at the target too.
    std::fs::create_dir(dir.join("keys/folder")).unwrap();
    assert!(matches!(
        copy_key(&source, &dir.join("keys/folder")),
        Err(CopyError::TargetExists(_))
    ));
}

#[test]
fn a_link_at_the_target_is_refused_and_not_written_through() {
    let dir = scratch("target-link");
    let source = secret_volume(&dir, "token-key", b"secret bytes");
    let elsewhere = dir.join("elsewhere");
    let link = dir.join("keys/token-key");
    symlink(&elsewhere, &link).unwrap();
    assert!(matches!(
        copy_key(&source, &link),
        Err(CopyError::TargetExists(_))
    ));
    assert!(
        !elsewhere.exists(),
        "nothing was created through the dangling link"
    );
    std::fs::write(&elsewhere, b"theirs").unwrap();
    assert!(matches!(
        copy_key(&source, &link),
        Err(CopyError::TargetExists(_))
    ));
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"theirs");
}

#[test]
fn a_source_link_out_of_its_folder_is_refused() {
    let dir = scratch("source-link");
    let outside = dir.join("outside-key");
    std::fs::write(&outside, b"not this").unwrap();
    let source = dir.join("secret/token-key");
    symlink(&outside, &source).unwrap();
    let target = dir.join("keys/token-key");
    assert!(matches!(
        copy_key(&source, &target),
        Err(CopyError::SourceLeavesFolder(_))
    ));
    assert!(!target.exists());
    // Through `..` as well.
    symlink("../outside-key", dir.join("secret/dotdot")).unwrap();
    assert!(matches!(
        copy_key(&dir.join("secret/dotdot"), &target),
        Err(CopyError::SourceLeavesFolder(_))
    ));
}

#[test]
fn a_source_that_is_not_a_regular_file_is_refused() {
    let dir = scratch("not-regular");
    let target = dir.join("keys/k");
    std::fs::create_dir(dir.join("secret/folder")).unwrap();
    assert!(matches!(
        copy_key(&dir.join("secret/folder"), &target),
        Err(CopyError::SourceNotRegular(_))
    ));
    let fifo = dir.join("secret/fifo");
    let made = Command::new("mkfifo").arg(&fifo).status();
    if made.is_ok_and(|s| s.success()) {
        // O_NONBLOCK: the open returns at once and the handle check refuses it.
        assert!(matches!(
            copy_key(&fifo, &target),
            Err(CopyError::SourceNotRegular(_))
        ));
    }
    assert!(!target.exists());
}

#[test]
fn a_large_source_is_refused() {
    let dir = scratch("large");
    let source = dir.join("secret/big");
    std::fs::write(&source, vec![0u8; MAX_KEY_BYTES as usize + 1]).unwrap();
    let target = dir.join("keys/big");
    assert!(matches!(
        copy_key(&source, &target),
        Err(CopyError::SourceTooLarge(_, _))
    ));
    assert!(!target.exists());
}

#[test]
fn pairs_are_copied_in_order_and_the_arguments_are_checked() {
    let dir = scratch("pairs");
    let token = secret_volume(&dir, "token-key", b"t");
    let join = dir.join("secret/join-key");
    std::fs::write(&join, b"j").unwrap();
    let args: Vec<String> = [
        token.display().to_string(),
        dir.join("keys/token-key").display().to_string(),
        join.display().to_string(),
        dir.join("keys/join-key").display().to_string(),
    ]
    .into();
    copy_all(&pairs(&args).unwrap()).unwrap();
    assert_eq!(std::fs::read(dir.join("keys/token-key")).unwrap(), b"t");
    assert_eq!(std::fs::read(dir.join("keys/join-key")).unwrap(), b"j");
    assert!(pairs(&[]).is_err());
    assert!(pairs(&args[..3]).is_err());
}

#[test]
fn the_binary_copies_and_reports_a_refusal() {
    let dir = scratch("binary");
    let source = secret_volume(&dir, "token-key", b"k");
    let target = dir.join("keys/token-key");
    let bin = env!("CARGO_BIN_EXE_euc-keycopy");
    let ok = Command::new(bin)
        .arg(&source)
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(mode(&target), KEY_MODE);
    let again = Command::new(bin)
        .arg(&source)
        .arg(&target)
        .output()
        .unwrap();
    assert_eq!(again.status.code(), Some(1));
    let err = String::from_utf8_lossy(&again.stderr);
    assert!(err.contains("the target exists"), "{err}");
    let usage = Command::new(bin).arg(&source).output().unwrap();
    assert_eq!(usage.status.code(), Some(2));
}

/// No key byte reaches the binary's output: stdout stays empty and stderr holds paths and
/// reasons only, on success, on a refusal (the target exists) and on an I/O failure (the
/// target's folder is missing). PKG-16's layers review, C2.
#[test]
fn no_key_byte_reaches_the_output() {
    let dir = scratch("quiet");
    let key = b"KEYCOPY-SECRET-5f3a9c0e7b21d4";
    let source = secret_volume(&dir, "token-key", key);
    let target = dir.join("keys/token-key");
    let bin = env!("CARGO_BIN_EXE_euc-keycopy");
    let run = |target: &Path| Command::new(bin).arg(&source).arg(target).output().unwrap();
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    let quiet = |out: &std::process::Output| {
        assert!(out.stdout.is_empty(), "stdout: {:?}", out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.stderr.windows(key.len()).any(|w| w == key),
            "the key's bytes are in stderr: {err}"
        );
        assert!(
            !err.to_ascii_lowercase().contains(&hex),
            "the key's hex is in stderr: {err}"
        );
    };
    let ok = run(&target);
    assert!(ok.status.success());
    assert!(ok.stderr.is_empty());
    quiet(&ok);
    let exists = run(&target);
    assert_eq!(exists.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&exists.stderr).contains("the target exists"));
    quiet(&exists);
    let missing = run(&dir.join("no-such-folder/token-key"));
    assert_eq!(missing.status.code(), Some(1));
    quiet(&missing);
    assert_eq!(std::fs::read(&target).unwrap(), key);
}
