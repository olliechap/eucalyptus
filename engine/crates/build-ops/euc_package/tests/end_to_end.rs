//! Packs a fixture game twice and checks the archive end to end: identical bytes, the entries
//! and their attributes, signature and tamper checks, unpacking into a verified install, and
//! the PSO warm-up from that install.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use euc_package::archive::{extract_archive, verify_archive, write_archive};
use euc_package::codesign::{CodeSignConfig, CodeSignOutcome};
use euc_package::notices::{ContentNotice, CrateNotice, Notices};
use euc_package::pack::{PackRequest, Packager, PackedImage};
use euc_package::settings::PackageSettings;
use euc_package::sign::SigningKey;
use euc_package::warmup::{
    DriverId, PrewarmFn, PsoWarmup, WarmupOutcome, WarmupReason, WarmupStatus,
};
use euc_package::{
    verify_install, Arch, Digest, KeyKind, PackageError, PcOs, PcStore, PlatformTarget,
    VerifyPolicy,
};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-package-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Deterministic pseudo-random bytes.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

/// A real `.mpak` with one asset of noise, so packing can sign it.
fn mpak(len: usize, seed: u64) -> Vec<u8> {
    let mut writer = euc_io::PackageWriter::new(seed.into(), 0);
    // As a release cook writes it: signing needs the block hash table (IO-25).
    writer.set_block_leaves(true);
    writer
        .add(euc_io::PackageAsset {
            id: euc_asset_db::AssetId::from_path("fixture/noise.bin"),
            type_name: "file".into(),
            path: Some("fixture/noise.bin".into()),
            locality: 0,
            levels: vec![noise(len, seed)],
        })
        .unwrap();
    writer.finish().unwrap()
}

/// A key made for this test from a label. Test keys are never written into the repo.
fn key(kind: KeyKind, label: &str) -> SigningKey {
    SigningKey::from_seed(kind, Digest::of(label.as_bytes()).0)
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn inputs(dir: &Path) -> PackRequest {
    let mut binary = b"\x7fELF stand-in game binary\n".to_vec();
    binary.extend(noise(150_000, 11));
    write(&dir.join("bin/game"), &binary);
    write(&dir.join("runtime/libhelper.so"), &noise(20_000, 12));
    write(&dir.join("content/base.mpak"), &mpak(600_000, 13));
    write(&dir.join("content/dlc_one.mpak"), &mpak(90_000, 14));
    write(&dir.join("content/game.mreg"), b"cooked registry");
    write(
        &dir.join("pso/pso_manifest.ron"),
        b"// cooked PSO list\n[\n    (vs: \"a\", fs: \"b\"),\n    (vs: \"a\", fs: \"c\"),\n    (vs: \"[x]\", fs: \"d\"),\n    (vs: \"e\", fs: \"f\"),\n]\n",
    );
    write(&dir.join("pso/blobs/0001.mpso"), &noise(3_000, 15));
    let notices = Notices::new(
        "game",
        vec![
            CrateNotice {
                name: "game".into(),
                version: "1.0.0".into(),
                licence: "MIT OR Apache-2.0".into(),
                first_party: true,
                authors: Vec::new(),
                text: None,
            },
            CrateNotice {
                name: "helper".into(),
                version: "2.0.0".into(),
                licence: "BSD-3-Clause".into(),
                first_party: false,
                authors: Vec::new(),
                text: Some("BSD 3-Clause License\n\nRedistribution is permitted.\n".into()),
            },
        ],
        vec![ContentNotice {
            asset: "audio/wind".into(),
            licence: "CC-BY-4.0".into(),
            attribution: "Wind loop by A. Recordist".into(),
        }],
    )
    .unwrap();
    PackRequest {
        product: "game".into(),
        version: "1.0.0".into(),
        target: PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload),
        profile: "release".into(),
        shipping: false,
        build_id: None,
        executable: dir.join("bin/game"),
        runtime_dir: Some(dir.join("runtime")),
        content_dir: Some(dir.join("content")),
        pso_dir: Some(dir.join("pso")),
        notices,
        bundle_id: None,
        microphone_use: None,
        symbols: Default::default(),
    }
}

fn pack(dir: &Path, signer: &SigningKey) -> PackedImage {
    let request = inputs(&dir.join("inputs"));
    let packer = Packager::new(&PackageSettings {
        jobs: 3,
        chunk_avg_kib: 32,
        ..PackageSettings::default()
    })
    .unwrap();
    packer
        .pack(
            &request,
            &dir.join("image"),
            signer,
            &CodeSignConfig::default(),
        )
        .unwrap()
}

/// Changes, drops (`None`) or keeps one archive entry, given its name and bytes.
type EntryEdit<'a> = &'a mut dyn FnMut(&str, Vec<u8>) -> Option<Vec<u8>>;

/// Copies every entry of `from` into `to`, letting `edit` change, drop (None) or keep each.
fn rewrite_zip(from: &Path, to: &Path, mut edit: impl FnMut(&str, Vec<u8>) -> Option<Vec<u8>>) {
    let mut source = zip::ZipArchive::new(std::fs::File::open(from).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(to).unwrap());
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        // Permission bits only: the full mode carries the file-type bits too.
        let mode = entry.unix_mode().unwrap_or(0o644) & 0o777;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if let Some(bytes) = edit(&name, bytes) {
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .unix_permissions(mode)
                // Mark it Unix, as the packager does, or Windows writes no mode.
                .system(zip::System::Unix);
            out.start_file(name, options).unwrap();
            out.write_all(&bytes).unwrap();
        }
    }
    out.finish().unwrap();
}

#[test]
fn packing_twice_gives_the_same_bytes_and_the_archive_checks_out() {
    let dir = temp_dir("pack");
    let signer = key(KeyKind::Dev, "e2e");
    let first = pack(&dir.join("one"), &signer);
    let second = pack(&dir.join("two"), &signer);
    assert_eq!(first.manifest_bytes, second.manifest_bytes);
    assert_eq!(first.signature, second.signature);
    assert!(matches!(
        first.codesign.as_slice(),
        [CodeSignOutcome::Skipped { .. }]
    ));

    let zip_one = dir.join("one.zip");
    let zip_two = dir.join("two.zip");
    let summary = write_archive(&first.dir, &first.manifest, &zip_one).unwrap();
    write_archive(&second.dir, &second.manifest, &zip_two).unwrap();
    assert_eq!(
        std::fs::read(&zip_one).unwrap(),
        std::fs::read(&zip_two).unwrap()
    );
    assert_eq!(summary.hash, Digest::of(&std::fs::read(&zip_one).unwrap()));

    // The entries: one root folder, path order, fixed time, Unix modes, .mpak stored.
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_one).unwrap()).unwrap();
    let mut listed = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let stored = entry.compression() == zip::CompressionMethod::Stored;
        let mode = entry.unix_mode().unwrap() & 0o777;
        let time = entry.last_modified().unwrap();
        assert_eq!((time.year(), time.month(), time.day()), (1980, 1, 1));
        assert!(entry.extra_data().is_none_or(|extra| extra.is_empty()));
        listed.push((name, mode, stored));
    }
    let root = "game-1.0.0-linux-x86_64/";
    let expected: Vec<(String, u32, bool)> = [
        ("NOTICES.txt", 0o644, false),
        ("content/base.mpak", 0o644, true),
        ("content/dlc_one.mpak", 0o644, true),
        ("content/game.mreg", 0o644, false),
        ("game", 0o755, false),
        // The anti-cheat build manifest, unlisted (PKG-13).
        ("integrity.ron", 0o644, false),
        ("libhelper.so", 0o644, false),
        ("manifest.mpman", 0o644, false),
        ("manifest.sig", 0o644, false),
        ("notices.json", 0o644, false),
        ("pso/blobs/0001.mpso", 0o644, false),
        ("pso/pso_manifest.ron", 0o644, false),
    ]
    .into_iter()
    .map(|(name, mode, stored)| (format!("{root}{name}"), mode, stored))
    .collect();
    assert_eq!(listed, expected);

    let trusted = [signer.public_key()];
    let verified = verify_archive(&zip_one, &trusted, VerifyPolicy::DEV).unwrap();
    assert_eq!(verified.manifest, first.manifest);
    assert_eq!(verified.manifest.mpaks.len(), 2);
    let notices = std::fs::read_to_string(first.dir.join("NOTICES.txt")).unwrap();
    assert!(notices.contains("helper 2.0.0"));
    assert!(notices.contains("audio/wind"));
    assert!(notices.contains("BSD 3-Clause License"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tampered_archives_and_untrusted_keys_fail() {
    let dir = temp_dir("tamper");
    let signer = key(KeyKind::Dev, "e2e-tamper");
    let image = pack(&dir.join("pack"), &signer);
    let good = dir.join("good.zip");
    write_archive(&image.dir, &image.manifest, &good).unwrap();
    let trusted = [signer.public_key()];
    verify_archive(&good, &trusted, VerifyPolicy::DEV).unwrap();

    // A dev-signed package fails the release-only policy, and another key is not trusted.
    assert!(matches!(
        verify_archive(&good, &trusted, VerifyPolicy::STRICT),
        Err(PackageError::BadSignature(message)) if message.contains("dev key")
    ));
    let stranger = key(KeyKind::Release, "stranger");
    assert!(matches!(
        verify_archive(&good, &[stranger.public_key()], VerifyPolicy::STRICT),
        Err(PackageError::BadSignature(_))
    ));

    let case = |name: &str, edit: EntryEdit| {
        let path = dir.join(format!("{name}.zip"));
        rewrite_zip(&good, &path, edit);
        verify_archive(&path, &trusted, VerifyPolicy::DEV)
    };
    // The rewrite itself keeps a valid archive.
    case("copy", &mut |_, bytes| Some(bytes)).unwrap();
    let flipped = case("content", &mut |name, mut bytes| {
        if name.ends_with("content/base.mpak") {
            bytes[1234] ^= 0x40;
        }
        Some(bytes)
    });
    assert!(
        matches!(flipped, Err(PackageError::FileMismatch(path)) if path == "content/base.mpak")
    );
    let manifest = case("manifest", &mut |name, bytes| {
        if name.ends_with("manifest.mpman") {
            let text = String::from_utf8(bytes).unwrap();
            Some(text.replacen("1.0.0", "1.0.1", 1).into_bytes())
        } else {
            Some(bytes)
        }
    });
    assert!(matches!(manifest, Err(PackageError::BadSignature(_))));
    let missing = case("missing", &mut |name, bytes| {
        (!name.ends_with("libhelper.so")).then_some(bytes)
    });
    assert!(matches!(missing, Err(PackageError::MissingFile(path)) if path == "libhelper.so"));
    let with_extra = dir.join("with-extra.zip");
    std::fs::copy(&good, &with_extra).unwrap();
    {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&with_extra)
            .unwrap();
        let mut zip = zip::ZipWriter::new_append(file).unwrap();
        zip.start_file(
            "game-1.0.0-linux-x86_64/content/cheat.mpak",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"not in the manifest").unwrap();
        zip.finish().unwrap();
    }
    assert!(matches!(
        verify_archive(&with_extra, &trusted, VerifyPolicy::DEV),
        Err(PackageError::UnexpectedFile(path)) if path == "content/cheat.mpak"
    ));
    let escape = case("escape", &mut |name, bytes| {
        if name.ends_with("notices.json") {
            Some(b"x".to_vec())
        } else {
            Some(bytes)
        }
    });
    assert!(escape.is_err());
    let traversal = dir.join("traversal.zip");
    std::fs::copy(&good, &traversal).unwrap();
    {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&traversal)
            .unwrap();
        let mut zip = zip::ZipWriter::new_append(file).unwrap();
        zip.start_file(
            "game-1.0.0-linux-x86_64/../outside.txt",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"escapes the install").unwrap();
        zip.finish().unwrap();
    }
    assert!(matches!(
        verify_archive(&traversal, &trusted, VerifyPolicy::DEV),
        Err(PackageError::BadPath(_))
    ));
    let unpacked = dir.join("unpacked");
    assert!(extract_archive(&traversal, &unpacked, &trusted, VerifyPolicy::DEV).is_err());
    assert!(!unpacked.exists() && !dir.join("outside.txt").exists());
    let not_executable = dir.join("not-executable.zip");
    {
        let mut source = zip::ZipArchive::new(std::fs::File::open(&good).unwrap()).unwrap();
        let mut out = zip::ZipWriter::new(std::fs::File::create(&not_executable).unwrap());
        for index in 0..source.len() {
            let mut entry = source.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            let options = zip::write::SimpleFileOptions::default().unix_permissions(0o644);
            out.start_file(name, options).unwrap();
            out.write_all(&bytes).unwrap();
        }
        out.finish().unwrap();
    }
    assert!(matches!(
        verify_archive(&not_executable, &trusted, VerifyPolicy::DEV),
        Err(PackageError::FileMismatch(path)) if path == "game"
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unpacked_install_verifies_and_warms_up_once_per_driver() {
    let dir = temp_dir("install");
    let signer = key(KeyKind::Dev, "e2e-install");
    let image = pack(&dir.join("pack"), &signer);
    let archive = dir.join("game.zip");
    write_archive(&image.dir, &image.manifest, &archive).unwrap();
    let trusted = [signer.public_key()];
    let install = dir.join("install");
    extract_archive(&archive, &install, &trusted, VerifyPolicy::DEV).unwrap();
    assert!(extract_archive(&archive, &install, &trusted, VerifyPolicy::DEV).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(install.join("game"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111);
    }
    let verified = verify_install(&install, &trusted, VerifyPolicy::DEV).unwrap();
    assert_eq!(
        euc_package::install_root(&install.join("game")).as_deref(),
        Some(install.as_path())
    );
    // The running game's release id is the manifest's, the one packaging and the symbol
    // store name the release by (PKG-14); outside an install there is none.
    assert_eq!(
        euc_package::installed_release(&install.join("game")).unwrap(),
        Some(verified.manifest.build_id)
    );
    assert_eq!(
        euc_package::installed_release(&dir.join("elsewhere/game")).unwrap(),
        None
    );
    let manifest = install.join(euc_package::MANIFEST_FILE);
    let good = std::fs::read(&manifest).unwrap();
    let damaged = String::from_utf8(good.clone())
        .unwrap()
        .replacen("build_id", "build_id ", 1);
    std::fs::write(&manifest, damaged).unwrap();
    assert!(euc_package::installed_release(&install.join("game")).is_err());
    std::fs::write(&manifest, good).unwrap();

    let cache = dir.join("cache/pso_warmup.ron");
    let warmup = PsoWarmup::from_install(&install, &verified.manifest, &cache)
        .unwrap()
        .unwrap();
    assert_eq!(warmup.entries().len(), 4);
    assert_eq!(warmup.entries()[2].text, "(vs: \"[x]\", fs: \"d\")");
    let nvidia = DriverId {
        backend: "vulkan".into(),
        vendor: 0x10de,
        device: 0x2684,
        driver_version: "550.1".into(),
    };
    assert_eq!(
        warmup.status(&nvidia),
        WarmupStatus::Needed(WarmupReason::FirstRun)
    );
    let seen = RefCell::new(Vec::new());
    let mut prewarm = PrewarmFn::new(nvidia.clone(), |entry| {
        seen.borrow_mut().push(entry.index);
        Ok(())
    });
    let mut fractions = Vec::new();
    let report = warmup
        .run(&mut prewarm, &mut |progress| {
            fractions.push(progress.fraction());
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(report.outcome, WarmupOutcome::Finished);
    assert_eq!((report.prewarmed, report.done, report.total), (4, 4, 4));
    assert_eq!(*seen.borrow(), [0, 1, 2, 3]);
    assert_eq!(fractions, [0.0, 0.25, 0.5, 0.75, 1.0]);
    assert_eq!(warmup.status(&nvidia), WarmupStatus::Done);
    let again = warmup
        .run(&mut prewarm, &mut |_| ControlFlow::Continue(()))
        .unwrap();
    assert_eq!(again.outcome, WarmupOutcome::AlreadyDone);
    assert_eq!(seen.borrow().len(), 4);
    let record = std::fs::read_to_string(&cache).unwrap();
    assert!(record.contains("vulkan 10de:2684 550.1"));
    let updated = DriverId {
        driver_version: "555.2".into(),
        ..nvidia
    };
    assert_eq!(
        warmup.status(&updated),
        WarmupStatus::Needed(WarmupReason::DriverChanged)
    );

    // A changed file, or a stray one, fails the install check.
    std::fs::write(install.join("stray.txt"), b"left behind").unwrap();
    assert!(matches!(
        verify_install(&install, &trusted, VerifyPolicy::DEV),
        Err(PackageError::UnexpectedFile(_))
    ));
    let relaxed = VerifyPolicy {
        allow_extra_files: true,
        ..VerifyPolicy::DEV
    };
    verify_install(&install, &trusted, relaxed).unwrap();
    std::fs::write(install.join("content/game.mreg"), b"edited registry").unwrap();
    assert!(matches!(
        verify_install(&install, &trusted, relaxed),
        Err(PackageError::FileMismatch(path)) if path == "content/game.mreg"
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_first_launch_check_reads_only_a_payload_that_matches_the_manifest() {
    let dir = temp_dir("checked");
    let signer = key(KeyKind::Dev, "e2e-checked");
    let image = pack(&dir.join("pack"), &signer);
    let cache = dir.join("cache/pso_warmup.ron");
    let payload = PsoWarmup::checked_install(&image.dir, &cache)
        .unwrap()
        .unwrap();
    assert_eq!(payload.warmup.entries().len(), 4);
    assert_eq!(payload.dir, image.dir.join("pso"));

    // A changed manifest is not trusted, and a changed blob is not read.
    let manifest = image.dir.join(euc_package::MANIFEST_FILE);
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, text.replacen("1.0.0", "1.0.1", 1)).unwrap();
    assert!(matches!(
        PsoWarmup::checked_install(&image.dir, &cache),
        Err(PackageError::HashMismatch)
    ));
    std::fs::write(&manifest, &text).unwrap();
    std::fs::write(image.dir.join("pso/blobs/0001.mpso"), b"changed").unwrap();
    let err = PsoWarmup::checked_install(&image.dir, &cache).unwrap_err();
    assert!(
        err.to_string()
            .contains("pso/blobs/0001.mpso differs from the package manifest"),
        "{err}"
    );
    // A folder that is not a package has no manifest to read.
    assert!(PsoWarmup::checked_install(&dir, &cache).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn manifest_records_mpak_root() {
    let dir = temp_dir("roots");
    let signer = key(KeyKind::Dev, "e2e-roots");
    let image = pack(&dir.join("pack"), &signer);
    let roots = &image.manifest.mpak_roots;
    let paths: Vec<&str> = roots.iter().map(|r| r.path.as_str()).collect();
    let mpaks: Vec<&str> = image
        .manifest
        .mpaks
        .iter()
        .map(|m| m.path.as_str())
        .collect();
    assert_eq!(paths, mpaks, "one root per mpak, in the same order");
    for root in roots {
        let reader =
            euc_io::PackageReader::open(&image.dir.join(&root.path), euc_io::VerifyMode::Never)
                .unwrap();
        assert_eq!(root.root.0, reader.header().merkle_root);
        assert!(root.signed, "packing signs every staged mpak");
    }
    assert_eq!(image.manifest.format, euc_package::MANIFEST_FORMAT);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tampered_mpak_block_fails_verify_install() {
    let dir = temp_dir("tamper-mpak");
    let signer = key(KeyKind::Dev, "e2e-tamper-mpak");
    let image = pack(&dir.join("pack"), &signer);
    let trusted = [signer.public_key()];
    verify_install(&image.dir, &trusted, VerifyPolicy::DEV).unwrap();
    let path = image.dir.join("content/base.mpak");
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 0x40;
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(
        verify_install(&image.dir, &trusted, VerifyPolicy::DEV),
        Err(PackageError::FileMismatch(path)) if path == "content/base.mpak"
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

/// IO-37 C6: in a game's own repository, which has no engine in it, the commands that read or
/// write a secret key still refuse one inside it.
#[test]
fn a_games_repository_keeps_its_secret_keys_out() {
    let dir = temp_dir("game-repository");
    let game = dir.join("game");
    std::fs::create_dir_all(game.join(".git")).unwrap();
    std::fs::create_dir_all(game.join("src")).unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_euc-package"))
            .current_dir(game.join("src"))
            .args(args)
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8(out.stdout).unwrap())
    };
    assert!(!run(&["keygen", "--out", "../dev.key"]).0);
    assert!(!game.join("dev.key").exists());
    assert!(run(&["keygen", "--out", "../../dev.key"]).0);
    // An engine folder that is not there names no project, so it clears no key.
    let typo = ["keygen", "--out", "../dev.key", "--engine", "../engnie"];
    assert!(!run(&typo).0 && !game.join("dev.key").exists());
    std::fs::copy(dir.join("dev.key"), game.join("dev.key")).unwrap();
    let (ok, out) = run(&["content-key", "--key", "../dev.key"]);
    assert!(!ok && out.is_empty(), "{out}");
    let (ok, out) = run(&["content-key", "--key", "../../dev.key"]);
    assert!(
        ok && out.starts_with(euc_package::CONTENT_KEY_PREFIX),
        "{out}"
    );
    // The public half may lie in the repository.
    std::fs::copy(dir.join("dev.key.pub"), game.join("dev.key.pub")).unwrap();
    assert_eq!(run(&["content-key", "--key", "../dev.key.pub"]).1, out);
    let _ = std::fs::remove_dir_all(&dir);
}
