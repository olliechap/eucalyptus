//! PKG-13: a packed client carries its anti-cheat build manifest, a server image accepts it only
//! from a signed package, and the client attests `Ok` against the set the image carries.

use std::path::{Path, PathBuf};

use euc_anticheat::integrity::{
    AcceptedManifests, BuildManifest, IntegrityMonitor, IntegrityOutcome, IntegrityPolicy,
    ACCEPTED_MANIFESTS_DIR, ACCEPTED_MANIFESTS_ENV,
};
use euc_anticheat::SubjectId;
use euc_anticheat_integrity::{read_package_manifest, IntegrityProvider, SignedBuild};
use euc_package::archive::{extract_archive, write_archive};
use euc_package::codesign::CodeSignConfig;
use euc_package::integrity::{accepted_from_package, accepted_unsigned};
use euc_package::notices::{CrateNotice, Notices};
use euc_package::pack::{PackRequest, Packager, PackedImage};
use euc_package::server_image::{
    build_server_image, LinkedCrate, ServerImage, ServerImageInput, DESCRIPTOR_FILE,
};
use euc_package::settings::PackageSettings;
use euc_package::sign::SigningKey;
use euc_package::{
    verify_install, Arch, BuildId, Digest, KeyKind, PackageError, PcOs, PcStore, PlatformTarget,
    VerifyPolicy, INTEGRITY_FILE,
};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "euc-package-integrity-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn key(kind: KeyKind, label: &str) -> SigningKey {
    SigningKey::from_seed(kind, Digest::of(label.as_bytes()).0)
}

/// Packs a client whose runtime folder holds a versioned shared library, a Mach-O and a PE by
/// content, and a text file and a Java class that are not modules.
fn pack(dir: &Path, signer: &SigningKey) -> PackedImage {
    let inputs = dir.join("inputs");
    write(&inputs.join("bin/game"), b"\x7fELF the client executable");
    write(
        &inputs.join("runtime/libfoo.so.1"),
        b"\x7fELF a versioned module",
    );
    write(
        &inputs.join("runtime/Engine"),
        b"\xcf\xfa\xed\xfe framework",
    );
    write(&inputs.join("runtime/plugin.bin"), b"MZ a windows module");
    write(&inputs.join("runtime/readme.txt"), b"not a module");
    write(
        &inputs.join("runtime/tool.class"),
        b"\xca\xfe\xba\xbe\0\0\0\x34",
    );
    let notices = Notices::new(
        "game",
        vec![CrateNotice {
            name: "game".into(),
            version: "1.0.0".into(),
            licence: "MIT OR Apache-2.0".into(),
            first_party: true,
            authors: Vec::new(),
            text: None,
        }],
        Vec::new(),
    )
    .unwrap();
    let request = PackRequest {
        product: "game".into(),
        version: "1.0.0".into(),
        target: PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload),
        profile: "release".into(),
        shipping: false,
        build_id: None,
        executable: inputs.join("bin/game"),
        runtime_dir: Some(inputs.join("runtime")),
        content_dir: None,
        pso_dir: None,
        notices,
        bundle_id: None,
        microphone_use: None,
        symbols: Default::default(),
    };
    Packager::new(&PackageSettings {
        jobs: 2,
        ..PackageSettings::default()
    })
    .unwrap()
    .pack(
        &request,
        &dir.join("image"),
        signer,
        &CodeSignConfig::default(),
    )
    .unwrap()
}

/// A static little-endian ELF64 x86-64 executable a scratch server image takes.
fn server_binary() -> Vec<u8> {
    let mut out = vec![0u8; 64];
    out[..4].copy_from_slice(b"\x7fELF");
    out[4] = 2;
    out[5] = 1;
    out[6] = 1;
    out[16..18].copy_from_slice(&2u16.to_le_bytes());
    out[18..20].copy_from_slice(&62u16.to_le_bytes());
    out[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
    out[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    out[0x38..0x3a].copy_from_slice(&1u16.to_le_bytes());
    let mut header = [0u8; 56];
    header[..4].copy_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(b"server code");
    out
}

fn server_image(
    accepted: &[BuildManifest],
    unsigned: bool,
    dev: bool,
) -> Result<euc_package::server_image::ServerImageLayout, PackageError> {
    build_server_image(&ServerImageInput {
        binary_name: "arena_server",
        binary: &server_binary(),
        notices: "NOTICES\n",
        build_id: BuildId(0x1234),
        arch: Arch::X86_64,
        health_port: 7777,
        crates: &[LinkedCrate {
            name: "euc_anticheat_server".into(),
            side: "server".into(),
        }],
        features: &[],
        base: None,
        accepted,
        accepted_unsigned: unsigned,
        accepted_dev: dev,
    })
}

/// The regular files of a ustar layer, by path.
fn untar(layer: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 512 <= layer.len() && layer[at] != 0 {
        let header = &layer[at..at + 512];
        let name_end = header[..100].iter().position(|b| *b == 0).unwrap_or(100);
        let name = String::from_utf8(header[..name_end].to_vec()).unwrap();
        let size_text = std::str::from_utf8(&header[124..135]).unwrap();
        let size = usize::from_str_radix(size_text, 8).unwrap();
        at += 512;
        if header[156] == b'0' {
            out.push((name, layer[at..at + size].to_vec()));
        }
        at += size.div_ceil(512) * 512;
    }
    out
}

fn judge(accepted: &AcceptedManifests, provider: &SignedBuild) -> IntegrityOutcome {
    let mut policy = IntegrityPolicy::default();
    policy.required = true;
    let mut monitor = IntegrityMonitor::new(policy, accepted.clone());
    let who = SubjectId::Connection(1);
    monitor.connect(who, 0);
    monitor
        .attest(who, &provider.attest(), 1, 0)
        .unwrap()
        .outcome
}

#[test]
fn modules_are_chosen_by_content_and_the_sidecar_ships_unlisted() {
    let dir = temp_dir("modules");
    let signer = key(KeyKind::Dev, "integrity");
    let packed = pack(&dir, &signer);
    let manifest = read_package_manifest(&packed.dir).unwrap();
    let names: Vec<&str> = manifest
        .modules
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        names,
        ["Engine", "libfoo.so.1", "plugin.bin"],
        "{manifest:?}"
    );
    assert_eq!(manifest.executable.0, "game");
    assert_eq!(manifest.build_id, packed.manifest.build_id.to_hex());
    assert_eq!(
        std::fs::read(packed.dir.join(INTEGRITY_FILE)).unwrap(),
        packed.integrity
    );
    assert!(packed.manifest.file(INTEGRITY_FILE).is_none());
    // A strict verify allows the sidecar; the archive carries it and unpacks it.
    let trusted = [signer.public_key()];
    verify_install(&packed.dir, &trusted, VerifyPolicy::DEV).unwrap();
    let zip = dir.join("game.zip");
    write_archive(&packed.dir, &packed.manifest, &zip).unwrap();
    let unpacked = dir.join("unpacked");
    extract_archive(&zip, &unpacked, &trusted, VerifyPolicy::DEV).unwrap();
    assert_eq!(
        std::fs::read(unpacked.join(INTEGRITY_FILE)).unwrap(),
        packed.integrity
    );
}

#[test]
fn a_packed_client_attests_ok_against_its_server_image_and_a_one_byte_change_does_not() {
    let dir = temp_dir("attest");
    let signer = key(KeyKind::Dev, "integrity");
    let trusted = [signer.public_key()];
    let packed = pack(&dir, &signer);
    let zip = dir.join("game.zip");
    write_archive(&packed.dir, &packed.manifest, &zip).unwrap();
    // The image takes the client from its signed archive, as the CLI's --accepted does.
    let client = accepted_from_package(&zip, &trusted, VerifyPolicy::DEV).unwrap();
    assert!(client.dev_key, "the test package is dev-signed");
    assert_eq!(
        accepted_from_package(&packed.dir, &trusted, VerifyPolicy::DEV).unwrap(),
        client
    );
    let accepted = client.manifest;
    let layout = server_image(std::slice::from_ref(&accepted), false, false).unwrap();

    // The image names the folder in its environment and carries the ids in its labels and in
    // server.json.
    let id = accepted.manifest_digest().to_hex();
    let config = layout.config().unwrap();
    assert_eq!(
        config["config"]["Env"][0],
        format!("{ACCEPTED_MANIFESTS_ENV}={ACCEPTED_MANIFESTS_DIR}")
    );
    let labels = &config["config"]["Labels"];
    assert_eq!(labels["org.eucalyptus.accepted-manifests"], id.as_str());
    assert_eq!(labels["org.eucalyptus.accepted-unsigned"], "false");
    assert_eq!(labels["org.eucalyptus.accepted-dev"], "false");
    let descriptor: ServerImage = serde_json::from_slice(&layout.files[DESCRIPTOR_FILE]).unwrap();
    assert_eq!(descriptor.accepted_manifests, std::slice::from_ref(&id));
    assert!(!descriptor.accepted_unsigned);

    // The server's launch reads the set from the image's folder: unpack the layer under a
    // root and read the folder the environment names, below that root.
    let root = dir.join("server-root");
    for (path, bytes) in untar(layout.layer().unwrap()) {
        write(&root.join(path), &bytes);
    }
    let env = config["config"]["Env"][0].as_str().unwrap();
    let folder = env.split_once('=').unwrap().1;
    assert!(root
        .join(folder.trim_start_matches('/'))
        .join(format!("{id}.ron"))
        .is_file());
    let set = euc_anticheat_server::read_accepted_dir(&root.join(folder.trim_start_matches('/')))
        .unwrap();
    assert_eq!(set.ids(), [accepted.manifest_digest()]);

    // The client reads its own sidecar and attests Ok.
    let image = &packed.dir;
    let own = read_package_manifest(image).unwrap();
    let provider = SignedBuild::from_files(&image.join("game"), image, &own).unwrap();
    assert_eq!(judge(&set, &provider), IntegrityOutcome::Ok);

    // One byte changed in the executable, then in a module: neither attests Ok.
    for target in ["game", "libfoo.so.1"] {
        let copy = dir.join(format!("changed-{}", target.replace('.', "-")));
        copy_dir(image, &copy);
        let path = copy.join(target);
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        let provider = SignedBuild::from_files(&copy.join("game"), &copy, &own).unwrap();
        assert_ne!(judge(&set, &provider), IntegrityOutcome::Ok, "{target}");
    }
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            write(&target, &std::fs::read(entry.path()).unwrap());
        }
    }
}

#[test]
fn a_tampered_sidecar_an_untrusted_package_or_a_loose_file_is_refused() {
    let dir = temp_dir("refuse");
    let signer = key(KeyKind::Dev, "integrity");
    let trusted = [signer.public_key()];
    let packed = pack(&dir, &signer);

    // The sidecar changed by hand: the cross-check against the signed manifest refuses it.
    let sidecar = packed.dir.join(INTEGRITY_FILE);
    let mut forged = read_package_manifest(&packed.dir).unwrap();
    forged.modules.clear();
    std::fs::write(&sidecar, forged.to_ron().unwrap()).unwrap();
    let err = accepted_from_package(&packed.dir, &trusted, VerifyPolicy::DEV).unwrap_err();
    assert!(err.to_string().contains(INTEGRITY_FILE), "{err}");
    std::fs::remove_file(&sidecar).unwrap();
    assert!(matches!(
        accepted_from_package(&packed.dir, &trusted, VerifyPolicy::DEV),
        Err(PackageError::MissingFile(_))
    ));
    std::fs::write(&sidecar, &packed.integrity).unwrap();

    // Signed by a key the image does not trust, or a dev key under the strict policy.
    let other = [key(KeyKind::Dev, "someone else").public_key()];
    assert!(accepted_from_package(&packed.dir, &other, VerifyPolicy::DEV).is_err());
    assert!(accepted_from_package(&packed.dir, &trusted, VerifyPolicy::STRICT).is_err());

    // A loose manifest is not a package; only the unsigned route reads it, and the image says
    // so.
    let loose = dir.join("loose.ron");
    std::fs::write(&loose, &packed.integrity).unwrap();
    assert!(accepted_from_package(&loose, &trusted, VerifyPolicy::DEV).is_err());
    let manifest = accepted_unsigned(&loose).unwrap();
    let layout = server_image(&[manifest], true, false).unwrap();
    let config = layout.config().unwrap();
    assert_eq!(
        config["config"]["Labels"]["org.eucalyptus.accepted-unsigned"],
        "true"
    );
    // A dev-signed package admitted with --dev is recorded the same way (review S3).
    let manifest = read_package_manifest(&packed.dir).unwrap();
    let layout = server_image(&[manifest], false, true).unwrap();
    let config = layout.config().unwrap();
    assert_eq!(
        config["config"]["Labels"]["org.eucalyptus.accepted-dev"],
        "true"
    );
    let descriptor: ServerImage = serde_json::from_slice(&layout.files[DESCRIPTOR_FILE]).unwrap();
    assert!(descriptor.accepted_dev);

    // The same build twice is refused; no accepted build leaves the folder and variable out.
    let manifest = read_package_manifest(&packed.dir).unwrap();
    assert!(server_image(&[manifest.clone(), manifest], false, false).is_err());
    let layout = server_image(&[], false, false).unwrap();
    let config = layout.config().unwrap();
    let env = config["config"]["Env"].as_array().unwrap();
    assert_eq!(env.len(), 1, "only the release id (TELE-26): {env:?}");
    assert!(env[0].as_str().unwrap().starts_with("EUC_RELEASE="));
    assert_eq!(
        config["config"]["Labels"]["org.eucalyptus.accepted-manifests"],
        ""
    );
    assert!(untar(layout.layer().unwrap())
        .iter()
        .all(|(path, _)| !path.contains("integrity")));
}

/// PR #706 review, S1: a game file at the package root named `integrity.ron` is refused at pack
/// time, not overwritten by the sidecar.
#[test]
fn a_game_file_named_like_the_sidecar_is_refused() {
    let dir = temp_dir("reserved");
    let signer = key(KeyKind::Dev, "integrity");
    write(&dir.join("inputs/runtime/integrity.ron"), b"a game file");
    let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pack(&dir, &signer)))
        .expect_err("the pack must fail");
    let text = err.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(text.contains("reserved"), "{text}");
}
