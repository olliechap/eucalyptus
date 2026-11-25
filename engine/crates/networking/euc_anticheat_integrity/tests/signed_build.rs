//! `SignedBuild` and `DevNull` against a server's `IntegrityMonitor` (ACHT-06).

use std::fs;
use std::path::{Path, PathBuf};

use euc_anticheat::integrity::{
    AcceptedManifests, Attestation, BuildDigest, BuildManifest, IntegrityMonitor, IntegrityOutcome,
    IntegrityPolicy, IntegrityStamp, EXECUTABLE, MODULES,
};
use euc_anticheat::SubjectId;
use euc_anticheat_integrity::{
    manifest_from_files, DevNull, IntegrityError, IntegrityProvider, SignedBuild,
};

const A: SubjectId = SubjectId::Connection(1);

/// A fresh package root with an executable and two modules, one in a subfolder.
fn package(test: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "euc-anticheat-integrity-{test}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::write(root.join("game.exe"), b"the game executable").unwrap();
    fs::write(root.join("bin/audio.dll"), b"audio module").unwrap();
    fs::write(root.join("render.dll"), b"render module\r\n").unwrap();
    root
}

fn manifest(root: &Path) -> BuildManifest {
    // Modules given out of order are sorted by the helper.
    manifest_from_files(
        root,
        "game.exe",
        &["render.dll", "bin/audio.dll"],
        "build-7",
    )
    .unwrap()
}

fn judge(manifest: &BuildManifest, attestation: &Attestation) -> IntegrityOutcome {
    let mut policy = IntegrityPolicy::default();
    policy.required = true;
    let accepted = AcceptedManifests::from_manifests([manifest]).unwrap();
    let mut monitor = IntegrityMonitor::new(policy, accepted);
    monitor.connect(A, 0);
    monitor.attest(A, attestation, 1, 0).unwrap().outcome
}

#[test]
fn the_helper_hashes_raw_bytes_by_package_path() {
    let root = package("helper");
    let m = manifest(&root);
    assert_eq!(m.build_id, "build-7");
    assert_eq!(
        m.executable,
        (
            "game.exe".to_owned(),
            BuildDigest::of(b"the game executable")
        )
    );
    assert_eq!(
        m.modules,
        vec![
            ("bin/audio.dll".to_owned(), BuildDigest::of(b"audio module")),
            // Raw bytes, never text mode: the CRLF is hashed as written.
            (
                "render.dll".to_owned(),
                BuildDigest::of(b"render module\r\n")
            ),
        ]
    );
    let missing = manifest_from_files(&root, "game.exe", &["nope.dll"], "b");
    assert!(matches!(missing, Err(IntegrityError::File { .. })));
    let bad = manifest_from_files(&root, "game.exe", &["../x"], "b");
    assert!(matches!(
        bad,
        Err(IntegrityError::File { .. }) | Err(IntegrityError::Manifest(_))
    ));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_intact_install_attests_ok() {
    let root = package("intact");
    let m = manifest(&root);
    let build = SignedBuild::from_files(&root.join("game.exe"), &root, &m).unwrap();
    let a = build.attest();
    assert_eq!(a.stamp, IntegrityStamp::Signed);
    assert_eq!(a.manifest, m.manifest_digest());
    assert_eq!(build.module_digest(), m.module_digest());
    assert!(build.missing_modules().is_empty());
    assert_eq!(build.name(), "signed_build");
    assert_eq!(judge(&m, &a), IntegrityOutcome::Ok);
    // The bytes on the wire are the stamp and three digests: no path.
    assert_eq!(Attestation::decode(&a.encode()), Ok(a));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_patched_executable_mismatches() {
    let root = package("patched");
    let m = manifest(&root);
    fs::write(root.join("game.exe"), b"the game executable, patched").unwrap();
    let build = SignedBuild::from_files(&root.join("game.exe"), &root, &m).unwrap();
    assert_eq!(
        judge(&m, &build.attest()),
        IntegrityOutcome::Mismatch(EXECUTABLE)
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_running_executable_is_hashed_not_the_manifests_copy() {
    let root = package("elsewhere");
    let m = manifest(&root);
    // A patched binary run from outside the package, beside an intact install.
    let other = root.join("bin/patched.exe");
    fs::write(&other, b"a patched copy").unwrap();
    let build = SignedBuild::from_files(&other, &root, &m).unwrap();
    assert_eq!(
        judge(&m, &build.attest()),
        IntegrityOutcome::Mismatch(EXECUTABLE)
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_replaced_module_mismatches() {
    let root = package("replaced");
    let m = manifest(&root);
    fs::write(root.join("bin/audio.dll"), b"another audio module").unwrap();
    let build = SignedBuild::from_files(&root.join("game.exe"), &root, &m).unwrap();
    assert!(build.missing_modules().is_empty());
    assert_eq!(
        judge(&m, &build.attest()),
        IntegrityOutcome::Mismatch(MODULES)
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_missing_module_mismatches_and_does_not_fail() {
    let root = package("missing");
    let m = manifest(&root);
    fs::remove_file(root.join("render.dll")).unwrap();
    let build = SignedBuild::from_files(&root.join("game.exe"), &root, &m).unwrap();
    assert_eq!(build.missing_modules(), ["render.dll".to_owned()]);
    assert_eq!(
        judge(&m, &build.attest()),
        IntegrityOutcome::Mismatch(MODULES)
    );
    // A directory where a module should be is unreadable, so it counts as missing.
    fs::create_dir(root.join("render.dll")).unwrap();
    let build = SignedBuild::from_files(&root.join("game.exe"), &root, &m).unwrap();
    assert_eq!(build.missing_modules(), ["render.dll".to_owned()]);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_unreadable_executable_is_the_only_error() {
    let root = package("noexe");
    let m = manifest(&root);
    let err = SignedBuild::from_files(&root.join("gone.exe"), &root, &m).unwrap_err();
    assert!(matches!(err, IntegrityError::Executable { .. }));
    // The path is for the local log only.
    assert!(err.to_string().contains("gone.exe"));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn from_current_exe_hashes_this_test_binary() {
    let root = package("current");
    let m = manifest(&root);
    let build = SignedBuild::from_current_exe(&root, &m).unwrap();
    // This binary is not the manifest's executable.
    assert_eq!(
        judge(&m, &build.attest()),
        IntegrityOutcome::Mismatch(EXECUTABLE)
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn heartbeats_count_from_one() {
    let root = package("beats");
    let m = manifest(&root);
    let build = SignedBuild::from_files(&root.join("game.exe"), &root, &m).unwrap();
    let seqs: Vec<u32> = (0..3).map(|_| build.heartbeat().seq).collect();
    assert_eq!(seqs, [1, 2, 3]);
    // Attesting again changes nothing: the digests were hashed once.
    assert_eq!(build.attest(), build.attest());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn dev_null_attests_dev_with_zero_digests() {
    let dev = DevNull::new();
    assert_eq!(dev.name(), "dev_null");
    let a = dev.attest();
    assert_eq!(a.stamp, IntegrityStamp::Dev);
    assert_eq!(a.executable, BuildDigest::MISSING);
    assert_eq!(dev.module_digest(), BuildDigest::MISSING);
    assert_eq!(dev.heartbeat().seq, 1);
    assert_eq!(dev.heartbeat().seq, 2);
    // A server without `tools` refuses it.
    let root = package("dev");
    let m = manifest(&root);
    assert_eq!(judge(&m, &a), IntegrityOutcome::DevRefused);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn providers_are_objects_the_owner_holds() {
    let providers: Vec<Box<dyn IntegrityProvider>> = vec![Box::new(DevNull::new())];
    assert_eq!(providers[0].heartbeat().seq, 1);
}

/// ACHT-10's measurement, not a gate: how long `SignedBuild::from_files` takes over a package
/// the size of the largest one expected (a 256 MiB executable and four 64 MiB modules, 512 MiB
/// hashed). The client plugin starts this on a background job when the app is built, so it has
/// from app start to the first connect. Run in release:
/// `cargo test --release -p euc_anticheat_integrity --test signed_build -- --ignored --nocapture`.
#[test]
#[ignore = "measurement: writes and hashes 512 MiB"]
fn hash_time_of_a_large_package() {
    const MIB: usize = 1 << 20;
    let root = package("large");
    let mut block = vec![0u8; MIB];
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut write = |name: &str, mib: usize| {
        use std::io::Write;
        let mut file = fs::File::create(root.join(name)).unwrap();
        for _ in 0..mib {
            for chunk in block.as_chunks_mut::<8>().0 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                *chunk = state.to_le_bytes();
            }
            file.write_all(&block).unwrap();
        }
    };
    write("game.exe", 256);
    let modules = ["m0.dll", "m1.dll", "m2.dll", "m3.dll"];
    for name in modules {
        write(name, 64);
    }
    let manifest = manifest_from_files(&root, "game.exe", &modules, "large").unwrap();
    let mut times = Vec::new();
    for _ in 0..5 {
        // A wall-clock measurement of file IO, not sim code.
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        let build = SignedBuild::from_files(&root.join("game.exe"), &root, &manifest).unwrap();
        // The same file-IO measurement.
        #[allow(clippy::disallowed_methods)]
        times.push(start.elapsed());
        assert!(build.missing_modules().is_empty());
    }
    times.sort();
    println!(
        "hash_time_of_a_large_package: 512 MiB, median {:?}, min {:?}, max {:?}",
        times[2], times[0], times[4]
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_package_manifest_is_read_from_the_package_root() {
    use euc_anticheat::integrity::INTEGRITY_FILE;
    use euc_anticheat_integrity::read_package_manifest;
    let root = package("sidecar");
    let m = manifest(&root);
    fs::write(root.join(INTEGRITY_FILE), m.to_ron().unwrap()).unwrap();
    assert_eq!(read_package_manifest(&root).unwrap(), m);
    fs::write(root.join(INTEGRITY_FILE), "(version: 9)").unwrap();
    assert!(matches!(
        read_package_manifest(&root),
        Err(IntegrityError::Manifest(_))
    ));
    fs::remove_file(root.join(INTEGRITY_FILE)).unwrap();
    assert!(matches!(
        read_package_manifest(&root),
        Err(IntegrityError::File { .. })
    ));
}
